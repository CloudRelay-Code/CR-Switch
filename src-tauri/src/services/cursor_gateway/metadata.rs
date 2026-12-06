//! Public metadata received from a personal gateway. Deserialize into these shapes before
//! returning successful responses to the webview or exporting request records.
use crate::error::AppError;
use reqwest::Method;
use serde::{de::DeserializeOwned, Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_read_tokens: Option<i64>,
    cache_write_tokens: Option<i64>,
    reasoning_tokens: Option<i64>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Attempt {
    #[serde(deserialize_with = "label")]
    provider_id: String,
    #[serde(deserialize_with = "label")]
    slot_id: String,
    status: i64,
    #[serde(deserialize_with = "result")]
    result: String,
    #[serde(default, deserialize_with = "diagnostic")]
    error_code: Option<String>,
    duration_ms: i64,
    ttft_ms: Option<i64>,
    #[serde(default)]
    usage: Usage,
    estimated_cost: Option<f64>,
    #[serde(default, deserialize_with = "currency")]
    currency: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    #[serde(deserialize_with = "channel_id")]
    channel_id: String,
    eligible: bool,
    score: i64,
    #[serde(default, deserialize_with = "reason_codes")]
    reason_codes: Vec<String>,
    recent_ttft_ms: Option<i64>,
    recent_success_basis_points: Option<i64>,
    pricing_known: Option<bool>,
    estimated_cost_micros_usd: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Decision {
    #[serde(deserialize_with = "decision_id")]
    decision_id: String,
    #[serde(deserialize_with = "strategy")]
    strategy: String,
    #[serde(default, deserialize_with = "optional_channel_id")]
    selected_channel_id: Option<String>,
    #[serde(default, deserialize_with = "null_list")]
    candidates: Vec<Candidate>,
    attempt_count: Option<i64>,
    duration_ms: Option<i64>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    estimated_cost_micros_usd: Option<i64>,
    #[serde(default, deserialize_with = "optional_result")]
    result: Option<String>,
    timestamp_unix_ms: Option<i64>,
    #[serde(default, deserialize_with = "optional_label")]
    model_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportRow {
    #[serde(deserialize_with = "request_id")]
    request_id: String,
    #[serde(deserialize_with = "label")]
    model_id: String,
    #[serde(default, deserialize_with = "session_hash")]
    session_hash: Option<String>,
    timestamp_unix_ms: i64,
    duration_ms: i64,
    #[serde(deserialize_with = "result")]
    result: String,
    #[serde(default, deserialize_with = "diagnostic")]
    error_code: Option<String>,
    #[serde(default, deserialize_with = "null_list")]
    attempts: Vec<Attempt>,
    #[serde(default)]
    usage: Usage,
    #[serde(default)]
    decision: Decision,
}

fn null_list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

fn label_is_public(s: &str) -> bool {
    !s.chars().any(char::is_control) && s.len() <= 512
}

fn label<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    if label_is_public(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("invalid identifier"))
    }
}

fn hex_identifier(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn request_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    if hex_identifier(&value, 32) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("invalid request identifier"))
    }
}
fn decision_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    // A rejected request may have no routing decision yet.
    if value.is_empty()
        || value
            .strip_prefix("dec-")
            .is_some_and(|hash| hex_identifier(hash, 16))
    {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("invalid decision identifier"))
    }
}
fn session_hash<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| hex_identifier(s, 64)))
}

fn optional_label<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|text| label_is_public(text)))
}

// The gateway joins two individually percent-escaped 512-byte IDs with one slash.
fn valid_channel_id(value: &str) -> bool {
    value.len() <= 2 * 512 * 3 + 1 && !value.chars().any(char::is_control)
}
fn channel_id<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let value = String::deserialize(d)?;
    if valid_channel_id(&value) {
        Ok(value)
    } else {
        Err(serde::de::Error::custom("invalid channel identifier"))
    }
}
fn optional_channel_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| valid_channel_id(s)))
}

fn public_endpoint<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let text = String::deserialize(d)?;
    super::super::cursor::endpoint(&text, false)
        .map_err(|_| serde::de::Error::custom("invalid provider address"))?;
    Ok(text)
}

const STRATEGIES: &[&str] = &["manual", "balanced", "latency", "cost", "stability"];
const RESULTS: &[&str] = &["succeeded", "failed", "interrupted", "canceled", "unknown"];
const DIAGNOSTICS: &[&str] = &[
    "upstream_error",
    "upstream_auth",
    "upstream_quota",
    "upstream_rate_limit",
    "upstream_rejected",
    "upstream_timeout",
    "upstream_unavailable",
    "invalid_request",
    "invalid_upstream",
    "invalid_upstream_response",
    "model_not_found",
    "protocol_mismatch",
    "no_eligible_slot",
    "stream_interrupted",
    "canceled",
    "client_write_failed",
];
const REASONS: &[&str] = &[
    "manual_order",
    "balanced",
    "latency",
    "cost",
    "stability",
    "unavailable",
    "cooldown",
    "missing_capability",
    "insufficient_balance",
];
fn allowed<'de, D: Deserializer<'de>>(d: D, values: &[&str]) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| values.contains(&s.as_str())))
}
fn result<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(allowed(d, RESULTS)?.unwrap_or_else(|| "unknown".into()))
}
fn optional_result<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    allowed(d, RESULTS)
}
fn diagnostic<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    allowed(d, DIAGNOSTICS)
}
fn strategy<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(allowed(d, STRATEGIES)?.unwrap_or_default())
}
fn effort<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    // Go normalizes a provider-specific label instead of assigning a fixed effort enum.
    Ok(optional_label(d)?
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty()))
}
fn reason_codes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(null_list(d)?
        .into_iter()
        .filter(|code: &String| REASONS.contains(&code.as_str()))
        .collect())
}
fn is_currency(s: &str) -> bool {
    (3..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_uppercase())
}
fn currency<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| is_currency(s)))
}
fn balance_currency<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.filter(|s| is_currency(s) || s == "%"))
}
fn date<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(d)?
        .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok()))
}
fn costs<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<String, f64>, D::Error> {
    let raw = Option::<BTreeMap<String, Value>>::deserialize(d)?.unwrap_or_default();
    Ok(raw
        .into_iter()
        .filter_map(|(unit, value)| {
            if !is_currency(&unit) {
                return None;
            }
            value.as_f64().filter(|n| n.is_finite()).map(|n| (unit, n))
        })
        .collect())
}

#[derive(Serialize, Deserialize)]
struct Page<T> {
    rows: Vec<T>,
    #[serde(
        rename = "nextCursor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    next_cursor: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Totals {
    requests: u64,
    attempts: u64,
    with_usage: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    priced_attempts: Option<u64>,
    #[serde(default, deserialize_with = "costs")]
    estimated_costs: BTreeMap<String, f64>,
    #[serde(flatten)]
    usage: Usage,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RoutePreview {
    #[serde(deserialize_with = "decision_id")]
    decision_id: String,
    strategy: Strategy,
    #[serde(default, deserialize_with = "null_list")]
    candidates: Vec<Candidate>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Slot {
    #[serde(deserialize_with = "label")]
    id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Route {
    #[serde(deserialize_with = "label")]
    id: String,
    #[serde(deserialize_with = "label")]
    model: String,
    #[serde(deserialize_with = "label")]
    upstream_model: String,
    #[serde(deserialize_with = "protocol")]
    protocol: String,
    #[serde(deserialize_with = "public_endpoint")]
    base_url: String,
    enabled: bool,
    #[serde(default, deserialize_with = "null_list")]
    slots: Vec<Slot>,
}

fn protocol<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let protocol = String::deserialize(d)?.trim().to_ascii_lowercase();
    match protocol.as_str() {
        "chat"
        | "openai_chat"
        | "chat_completions"
        | "chat_completions_compat"
        | "openai_responses"
        | "responses"
        | "anthropic_messages"
        | "messages"
        | "gemini"
        | "gemini_native" => Ok(protocol),
        _ => Err(serde::de::Error::custom("invalid gateway protocol")),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CapabilityRule {
    #[serde(deserialize_with = "label")]
    capability: String,
    required: bool,
    #[serde(
        default,
        deserialize_with = "channel_ids",
        skip_serializing_if = "Vec::is_empty"
    )]
    preferred_channel_ids: Vec<String>,
}
fn channel_ids<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    Ok(null_list(d)?
        .into_iter()
        .filter(|s: &String| valid_channel_id(s))
        .collect())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Policy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    strategy: Option<Strategy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_affinity: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_failover_attempts: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    latency_weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cost_weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reliability_weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    balance_weight: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    daily_budget_micros_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_budget_micros_usd: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    minimum_balance_micros_usd: Option<u64>,
    #[serde(
        default,
        deserialize_with = "effort",
        skip_serializing_if = "Option::is_none"
    )]
    maximum_thinking_effort: Option<String>,
    #[serde(
        default,
        deserialize_with = "null_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    capability_rules: Vec<CapabilityRule>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Strategy {
    Manual,
    Balanced,
    Latency,
    Cost,
    Stability,
}
#[derive(Serialize, Deserialize)]
struct Configuration {
    revision: u64,
    routes: Vec<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    policy: Option<Policy>,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    revision: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum BalanceStatus {
    Available,
    Unsupported,
    Unavailable,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum WindowStatus {
    Ok,
    Warning,
    Exhausted,
    Unknown,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    #[serde(deserialize_with = "label")]
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used_fraction: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remaining_fraction: Option<f64>,
    #[serde(
        default,
        deserialize_with = "date",
        skip_serializing_if = "Option::is_none"
    )]
    resets_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    status: Option<WindowStatus>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Balance {
    status: BalanceStatus,
    #[serde(
        default,
        deserialize_with = "balance_currency",
        skip_serializing_if = "Option::is_none"
    )]
    currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remaining: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    total: Option<f64>,
    #[serde(
        default,
        deserialize_with = "null_list",
        skip_serializing_if = "Vec::is_empty"
    )]
    windows: Vec<Window>,
    #[serde(
        default,
        deserialize_with = "date",
        skip_serializing_if = "Option::is_none"
    )]
    fetched_at: Option<String>,
}

fn public<T: DeserializeOwned + Serialize>(raw: &[u8]) -> Result<Value, AppError> {
    if raw.iter().copied().find(|byte| !byte.is_ascii_whitespace()) != Some(b'{') {
        return Err(super::error("cursorGatewayInvalidResponse"));
    }
    serde_json::from_slice::<T>(raw)
        .and_then(serde_json::to_value)
        .map_err(|_| super::error("cursorGatewayInvalidResponse"))
}
pub(super) fn public_policy(value: Value) -> Result<Value, AppError> {
    if !value.is_object() {
        return Err(super::error("cursorGatewayInvalidPolicy"));
    }
    serde_json::from_value::<Policy>(value)
        .and_then(serde_json::to_value)
        .map_err(|_| super::error("cursorGatewayInvalidPolicy"))
}
pub(super) fn public_reply(method: &Method, path: &str, raw: &[u8]) -> Result<Value, AppError> {
    match (method.as_str(), path) {
        ("GET", "config") => public::<Configuration>(raw),
        ("PUT", "config") => public::<Receipt>(raw),
        ("GET", "requests") => public::<Page<ExportRow>>(raw),
        ("GET", "usage") => public::<Totals>(raw),
        ("GET", "routes/decisions") => public::<Page<Decision>>(raw),
        ("POST", "routes/preview") => public::<RoutePreview>(raw),
        ("POST", "balance") => public::<Balance>(raw),
        _ => Err(super::error("cursorGatewayInvalidRequest")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PRIVATE: &str = "PRIVATE_FIXTURE_SENTINEL";
    const REQUEST: &str = "a123456789abcdefa123456789abcdef";
    const DECISION: &str = "dec-a123456789abcdef";

    fn response(method: Method, path: &str, value: Value) -> Value {
        let out = public_reply(&method, path, &serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(
            !out.to_string().contains(PRIVATE),
            "unexpected private field in {path}"
        );
        out
    }

    #[test]
    fn cursor_gateway_metadata_config_and_receipt_drop_remote_keys_and_headers() {
        let policy = json!({"enabled":true,"strategy":"balanced","maxFailoverAttempts":2,"minimumBalanceMicrosUsd":0,
            "maximumThinkingEffort":" provider-specific ","capabilityRules":[{"capability":"tools","required":true,"preferredChannelIds":["slot"],
            "authorization":PRIVATE}],"rawPolicy":PRIVATE});
        let config = response(
            Method::GET,
            "config",
            json!({"revision":12, "routes":[{
            "id":"p","model":"public","upstreamModel":"model","enabled":true,"protocol":" ANTHROPIC_MESSAGES ",
            "baseUrl":"https://up.example.invalid/v1","headers":{"Authorization":PRIVATE},
            "slots":[{"id":"slot","key":PRIVATE,"reference":PRIVATE,"balance":{"error":PRIVATE}}]
        }],"policy":policy,"prompt":PRIVATE}),
        );
        assert_eq!(config["routes"][0]["slots"], json!([{"id":"slot"}]));
        assert_eq!(config["routes"][0]["protocol"], "anthropic_messages");
        assert_eq!(config["policy"]["minimumBalanceMicrosUsd"], 0);
        assert_eq!(
            config["policy"]["maximumThinkingEffort"],
            "provider-specific"
        );
        assert_eq!(
            config["policy"]["capabilityRules"][0]["preferredChannelIds"],
            json!(["slot"])
        );
        assert_eq!(public_policy(policy).unwrap(), config["policy"]);
        assert_eq!(
            response(
                Method::PUT,
                "config",
                json!({"revision":13,"sealedKey":PRIVATE})
            ),
            json!({"revision":13})
        );
    }

    fn candidate() -> Value {
        json!({"channelId":"c","eligible":true,"score":0,"reasonCodes":["manual_order",PRIVATE],"rawError":PRIVATE})
    }

    #[test]
    fn cursor_gateway_metadata_filters_each_observation_before_ipc_and_preserves_zero_and_unknown()
    {
        let decision = json!({"decisionId":DECISION,"strategy":"manual","candidates":[candidate()],"selectedChannelId":"c","rawBody":PRIVATE});
        let row = json!({"requestId":REQUEST,"modelId":"m","sessionHash":PRIVATE,"result":"failed","errorCode":PRIVATE,"timestampUnixMs":4,"durationMs":0,
            "attempts":[{"providerId":"p","slotId":"primary","status":401,"durationMs":0,"result":"failed",
                "errorCode":"upstream_error","usage":{"inputTokens":0,"headers":PRIVATE},"errorBody":PRIVATE}],
            "usage":{"reasoningTokens":0,"outputTokens":null,"secret":PRIVATE},"decision":decision,
            "messages":[PRIVATE],"completion":PRIVATE});
        let page = response(
            Method::GET,
            "requests",
            json!({"rows":[row],"nextCursor":7,"raw":PRIVATE}),
        );
        assert_eq!(page["nextCursor"], 7);
        assert_eq!(page["rows"][0]["attempts"][0]["usage"]["inputTokens"], 0);
        assert_eq!(
            page["rows"][0]["attempts"][0]["errorCode"],
            "upstream_error"
        );
        assert!(page["rows"][0]["errorCode"].is_null());
        assert!(page["rows"][0]["usage"]["outputTokens"].is_null());
        assert_eq!(page["rows"][0]["usage"]["reasoningTokens"], 0);
        let decisions = response(
            Method::GET,
            "routes/decisions",
            json!({"rows":[decision],"headers":PRIVATE}),
        );
        assert_eq!(
            decisions["rows"][0]["candidates"][0]["reasonCodes"],
            json!(["manual_order"])
        );
        let no_route = response(
            Method::GET,
            "requests",
            json!({"rows":[{"requestId":REQUEST,"modelId":"","result":"failed",
            "timestampUnixMs":10,"durationMs":0,"attempts":[],"decision":{"decisionId":"","strategy":"","candidates":null}}]}),
        );
        assert_eq!(no_route["rows"][0]["decision"]["candidates"], json!([]));
        let totals = response(
            Method::GET,
            "usage",
            json!({"requests":1,"attempts":1,"withUsage":0,"inputTokens":null,
            "outputTokens":0,"estimatedCosts":{"USD":0,PRIVATE:123,"headers":{"auth":PRIVATE}},"diagnostic":PRIVATE}),
        );
        assert_eq!(totals["estimatedCosts"], json!({"USD":0.0}));
        assert!(totals["inputTokens"].is_null());
        assert_eq!(totals["outputTokens"], 0);
    }

    #[test]
    fn cursor_gateway_metadata_balance_and_preview_only_return_displayable_fields() {
        let route = response(
            Method::POST,
            "routes/preview",
            json!({"decisionId":DECISION,"strategy":"balanced","candidates":[candidate()],
            "effectiveThinkingEffort":PRIVATE,"messages":[PRIVATE]}),
        );
        assert_eq!(route["strategy"], "balanced");
        assert!(route.get("effectiveThinkingEffort").is_none());
        assert_eq!(
            route["candidates"][0]["reasonCodes"],
            json!(["manual_order"])
        );
        let reading = response(
            Method::POST,
            "balance",
            json!({"status":"available","currency":"USD","remaining":0,
            "fetchedAt":"2026-11-07T00:00:00Z","windows":[{"id":"week","usedFraction":0,"status":"ok","message":PRIVATE}],
            "activationKey":PRIVATE,"rawText":PRIVATE}),
        );
        assert_eq!(
            reading["windows"],
            json!([{"id":"week","usedFraction":0.0,"status":"ok"}])
        );
        assert_eq!(reading["remaining"], 0.0);
        let invalid = json!({"revision":1,"routes":[{"id":"r","model":"m","upstreamModel":"m","protocol":"chat",
            "baseUrl":format!("https://u:{PRIVATE}@example.invalid"),"enabled":true,"slots":[]}]});
        let err = public_reply(
            &Method::GET,
            "config",
            &serde_json::to_vec(&invalid).unwrap(),
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "cursorGatewayInvalidResponse");
        assert!(public_reply(&Method::POST, "unknown", b"{}").is_err());
    }

    #[tokio::test]
    async fn cursor_gateway_metadata_applies_to_http_success_and_opaque_failure() {
        use axum::{http::StatusCode, routing::get, Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let router=Router::new().route("/admin/v1/config",get(|| async {Json(json!({"revision":0,"routes":[],"key":PRIVATE,"policy":{"strategy":"manual","headers":PRIVATE}}))}))
            .route("/admin/v1/usage",get(||async{(StatusCode::BAD_GATEWAY,PRIVATE)}));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let view = super::super::request(&address, "fixture", Method::GET, "config", &[], None)
            .await
            .unwrap();
        assert_eq!(
            view,
            json!({"revision":0,"routes":[],"policy":{"strategy":"manual"}})
        );
        let err = super::super::request(&address, "fixture", Method::GET, "usage", &[], None)
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "cursorGatewayUnavailable");
        server.abort();
    }
}
