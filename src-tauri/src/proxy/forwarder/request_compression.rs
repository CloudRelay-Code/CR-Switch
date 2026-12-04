use crate::{provider::Provider, proxy::ProxyError};
use http::{header, HeaderMap, HeaderValue};
use std::io::{self, Write};
use tokio::sync::Semaphore;
use url::Url;

// sub2api's httputil/body.go caps the zstd window at 8 MiB and decoded data at 64 MiB.
const WINDOW_LOG: u32 = 23;
const MAX_DECODED_BYTES: usize = 64 << 20;
// Level 22 has a large encoder working set. Keep it off the async runtime and
// bound the number of encoders even when many clients upload concurrently.
static ENCODERS: Semaphore = Semaphore::const_new(2);

fn is_sub2api(provider: &Provider, url: &str, is_cloudrelay: bool) -> bool {
    if is_cloudrelay {
        return true;
    }
    let Ok(target) = Url::parse(url) else {
        return false;
    };
    // CloudRelay gateway addresses and Sub2API hosts in the built-in presets.
    if matches!(
        target.host_str(),
        Some(
            "vpsairobot.com"
                | "fast.vpsairobot.com"
                | "enterprise.vpsairobot.com"
                | "cloudrelay.cn"
                | "cn.cloudrelay.cn"
                | "alltokens.cc"
                | "www.fastaitoken.com"
        )
    ) {
        return true;
    }
    // A self-hosted provider can identify its gateway with the Sub2API usage
    // template. A separate billing origin says nothing about the model endpoint.
    let Some(script) = provider.meta.as_ref().and_then(|m| m.usage_script.as_ref()) else {
        return false;
    };
    script.template_type.as_deref() == Some("sub2api")
        && script
            .base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .is_none_or(|base| Url::parse(base).is_ok_and(|u| u.origin() == target.origin()))
}

fn encode(body: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = zstd::stream::Encoder::new(Vec::new(), zstd::zstd_safe::max_c_level())?;
    encoder.window_log(WINDOW_LOG)?;
    encoder.set_pledged_src_size(Some(body.len() as u64))?;
    encoder.write_all(body)?;
    encoder.finish()
}

pub(super) async fn prepare(
    body: Vec<u8>,
    headers: &mut HeaderMap,
    provider: &Provider,
    url: &str,
    is_cloudrelay: bool,
    enabled: bool,
) -> Result<Vec<u8>, ProxyError> {
    if !enabled
        || body.is_empty()
        || body.len() > MAX_DECODED_BYTES
        || !is_sub2api(provider, url, is_cloudrelay)
    {
        return Ok(body);
    }

    let permit = ENCODERS
        .acquire()
        .await
        .expect("compression semaphore stays open");
    let raw_len = body.len();
    let wire = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        match encode(&body) {
            Ok(encoded) if encoded.len() < body.len() => encoded,
            Ok(_) => body,
            Err(err) => {
                log::warn!("Sub2API request compression failed, sending uncompressed: {err}");
                body
            }
        }
    })
    .await
    .map_err(|e| ProxyError::Internal(format!("Request compression worker failed: {e}")))?;

    if wire.len() < raw_len {
        headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static("zstd"));
        log::debug!(
            "Sub2API request compressed: {raw_len} -> {} bytes",
            wire.len()
        );
    }
    Ok(wire)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Read;

    fn provider() -> Provider {
        Provider::with_id("test".into(), "test".into(), json!({}), None)
    }

    #[test]
    fn sub2api_detection_uses_the_actual_upstream_or_matching_usage_origin() {
        let mut p = provider();
        assert!(is_sub2api(&p, "https://fast.vpsairobot.com/v1", false));
        assert!(!is_sub2api(&p, "https://vpsairobot.com.example/v1", false));
        assert!(!is_sub2api(&p, "https://api.openai.com/v1", false));
        assert!(is_sub2api(&p, "https://managed.example/v1", true));
        p.meta = Some(
            serde_json::from_value(json!({"usage_script": {
                "templateType": "sub2api", "enabled": false, "language": "javascript", "code": "",
                "baseUrl": "https://private.example:8443/v1"
            }}))
            .unwrap(),
        );
        assert!(is_sub2api(
            &p,
            "https://private.example:8443/v1/responses",
            false
        ));
        assert!(!is_sub2api(
            &p,
            "https://private.example/v1/responses",
            false
        ));
    }

    #[tokio::test]
    async fn sub2api_request_compression_respects_gateway_boundaries() {
        let p = provider();
        let url = "https://cloudrelay.cn/v1/messages";
        let mut headers = HeaderMap::new();
        let encoded = prepare(
            vec![b'a'; MAX_DECODED_BYTES],
            &mut headers,
            &p,
            url,
            false,
            true,
        )
        .await
        .unwrap();
        assert_eq!(headers[header::CONTENT_ENCODING], "zstd");
        let mut decoder = zstd::stream::Decoder::new(encoded.as_slice()).unwrap();
        decoder.window_log_max(WINDOW_LOG).unwrap();
        let mut buf = [0; 32 * 1024];
        let mut count = 0;
        loop {
            let n = decoder.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            assert!(buf[..n].iter().all(|&b| b == b'a'));
            count += n;
        }
        assert_eq!(count, MAX_DECODED_BYTES);

        for (len, enabled) in [
            (MAX_DECODED_BYTES + 1, true),
            (0, true),
            (1, true),
            (1024, false),
        ] {
            let original = vec![b'a'; len];
            let ptr = original.as_ptr();
            let mut headers = HeaderMap::new();
            let wire = prepare(original, &mut headers, &p, url, false, enabled)
                .await
                .unwrap();
            assert_eq!(wire.as_ptr(), ptr);
            assert_eq!(wire.len(), len);
            assert!(!headers.contains_key(header::CONTENT_ENCODING));
        }
    }
}
