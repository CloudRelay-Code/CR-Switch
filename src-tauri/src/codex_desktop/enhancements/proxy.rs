use axum::{
    body::Body,
    http::{header, HeaderMap, HeaderValue},
    response::Response,
};
use bytes::{Bytes, BytesMut};
use futures::StreamExt;
use serde_json::{json, Value};
/// 给第三方 Responses 上游缺失的助手消息 `phase` 补标记（issue #2659）。
///
/// Codex 桌面端只在本轮最后一条助手消息带 `phase: "final_answer"` 时，才把它之前的
/// 推理、命令和过程性消息收进可折叠的「已处理 X 分钟」；官方模型会逐条给出
/// `commentary` / `final_answer`，第三方模型通常不带这个字段，整轮过程就一直展开。
///
/// 一条消息是不是最终回答，要看同一个响应里它后面还有没有工具调用，所以缺 `phase`
/// 的消息 `output_item.done` 先暂存，等下一个输出项开始（判为 `commentary`）或
/// `response.completed`（本响应没有工具调用才判为 `final_answer`）时再补上并放行。
/// 上游已带 `phase` 的消息（官方模型）不暂存、不改写；失败/中断时原样放行。
#[derive(Default)]
struct MessagePhaseFill {
    /// 暂存的消息事件：原始 SSE 文本与解析后的 data JSON。
    pending: Option<(String, Value)>,
    /// 本响应里已经出现过需要客户端执行的工具调用（这一轮还会继续）。
    saw_client_tool_call: bool,
}

/// 需要 Codex 执行后再发起下一次请求的输出项类型。
fn is_client_tool_call_item_type(item_type: &str) -> bool {
    matches!(
        item_type,
        "function_call" | "custom_tool_call" | "local_shell_call" | "tool_search_call"
    )
}

/// Codex 桌面端的独立界面指令（目前只有浏览器任务结束标记）。
///
/// 桌面端只在 `phase == "commentary"` 的助手消息里识别它，并且整条消息只能是这一条指令；
/// 标成 `final_answer` 的话指令原文会当作最终回复显示在聊天里（issue #3244）。
fn is_standalone_ui_directive(text: &str) -> bool {
    let text = text.trim_end();
    text.starts_with("::browser-complete{") && text.ends_with('}') && !text.contains('\n')
}

/// 给缺 `phase` 的助手消息选阶段：后面还有工具调用，或整条消息只是一条界面指令时是
/// `commentary`，否则是本轮最终回答。
fn filled_message_phase(text: &str, followed_by_tool_call: bool) -> &'static str {
    if followed_by_tool_call || is_standalone_ui_directive(text) {
        "commentary"
    } else {
        "final_answer"
    }
}

/// Responses 消息项里的全部文字（各 `output_text` 段按顺序拼接）。
fn response_message_item_text(item: &Value) -> String {
    item.get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part.get("type").and_then(Value::as_str) == Some("output_text"))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect()
}

/// 缺 `phase` 的助手消息完成事件。
fn is_phaseless_assistant_message_done(event_type: &str, data: &Value) -> bool {
    if event_type != "response.output_item.done" {
        return false;
    }
    let Some(item) = data.get("item") else {
        return false;
    };
    item.get("type").and_then(Value::as_str) == Some("message")
        && item.get("role").and_then(Value::as_str) == Some("assistant")
        && item.get("phase").is_none_or(Value::is_null)
}

impl MessagePhaseFill {
    /// 观察一个事件；返回需要先于该事件写出的暂存消息字节，
    /// 以及当前事件本身是否被暂存（被暂存时调用方不应再写出它）。
    fn observe(&mut self, event_str: &str, event_type: &str, data: &Value) -> (Vec<u8>, bool) {
        let item_type = data
            .pointer("/item/type")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_item_event = matches!(
            event_type,
            "response.output_item.added" | "response.output_item.done"
        );
        if is_item_event && is_client_tool_call_item_type(item_type) {
            self.saw_client_tool_call = true;
        }
        if event_type == "response.created" {
            // 新响应：阶段判断只看本响应的输出项。
            self.saw_client_tool_call = false;
        }
        let mut out = Vec::new();
        if self.pending.is_some() {
            out = match event_type {
                // 后面还有输出项：这条消息不是本轮最后一条。
                "response.output_item.added" | "response.output_item.done" => {
                    self.release(Some("commentary"))
                }
                "response.completed" => {
                    let text = self
                        .pending
                        .as_ref()
                        .and_then(|(_, data)| data.get("item"))
                        .map(response_message_item_text)
                        .unwrap_or_default();
                    self.release(Some(filled_message_phase(&text, self.saw_client_tool_call)))
                }
                // 失败/中断：不猜阶段，原样放行。
                "response.failed" | "response.incomplete" | "error" => self.release(None),
                _ => Vec::new(),
            };
        }
        if is_phaseless_assistant_message_done(event_type, data) {
            out.extend(self.release(None));
            self.pending = Some((event_str.to_string(), data.clone()));
            return (out, true);
        }
        (out, false)
    }

    /// 放行暂存的消息；`phase` 为 `None` 时原样写出。
    fn release(&mut self, phase: Option<&str>) -> Vec<u8> {
        let Some((event_str, mut data)) = self.pending.take() else {
            return Vec::new();
        };
        let Some(phase) = phase else {
            return event_str.into_bytes();
        };
        if let Some(item) = data.get_mut("item").and_then(Value::as_object_mut) {
            item.insert("phase".to_string(), json!(phase));
        }
        match serde_json::to_string(&data) {
            Ok(new_data) => replace_sse_data_line(&event_str, &new_data).into_bytes(),
            Err(_) => event_str.into_bytes(),
        }
    }
}

fn replace_sse_data_line(event_str: &str, new_data_json: &str) -> String {
    let newline = if event_str.contains("\r\n") {
        "\r\n"
    } else if event_str.contains('\n') {
        "\n"
    } else {
        "\r"
    };
    let terminator = format!("{newline}{newline}");
    let lines = event_str.strip_suffix(&terminator).unwrap_or(event_str);
    let mut replaced = false;
    let mut output = Vec::new();
    for line in lines.split(newline) {
        if line.starts_with("data:") {
            if !replaced {
                output.push(format!("data: {new_data_json}"));
                replaced = true;
            }
        } else {
            output.push(line.to_owned());
        }
    }
    format!("{}{terminator}", output.join(newline))
}

pub(crate) fn is_codex_client(headers: &HeaderMap) -> bool {
    headers
        .get("originator")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            matches!(
                v,
                "Codex Desktop" | "codex_desktop" | "codex_cli_rs" | "codex_exec"
            )
        })
}

pub(crate) fn decorate(response: Response, codex_client: bool, third_party: bool) -> Response {
    decorate_with_settings(
        response,
        codex_client,
        third_party,
        &crate::settings::get_settings(),
    )
}

fn decorate_with_settings(
    mut response: Response,
    codex_client: bool,
    third_party: bool,
    settings: &crate::settings::AppSettings,
) -> Response {
    if !codex_client || !response.status().is_success() {
        return response;
    }
    if super::enabled(settings, "codexAppReportedUsageCompaction") {
        let h = response.headers_mut();
        if !h.contains_key("x-reasoning-included") {
            h.insert("x-reasoning-included", HeaderValue::from_static("true"));
            h.insert(
                "x-crs-compaction-usage",
                HeaderValue::from_static("reported"),
            );
        }
    }
    if !third_party
        || !super::enabled(settings, "codexAppThirdPartyReasoningCollapse")
        || response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|v| v != "identity")
    {
        return response;
    }
    let kind = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let sse = kind.contains("text/event-stream");
    if !(sse || kind.contains("application/json")) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::ETAG);
    let stream = async_stream::stream! {
        let mut source = body.into_data_stream();
        let mut pending = BytesMut::new();
        let mut fill = MessagePhaseFill::default();
        let mut passthrough = false;
        let mut search_from=0;
        while let Some(chunk) = source.next().await {
            let chunk = match chunk {
                Ok(chunk) => chunk,
                Err(err) => {
                    let held = fill.release(None);
                    if !held.is_empty() { yield Ok(Bytes::from(held)); }
                    if !pending.is_empty() { yield Ok(pending.split().freeze()); }
                    yield Err(err); return;
                }
            };
            if passthrough { yield Ok(chunk); continue; }
            pending.extend_from_slice(&chunk);
            if sse {
                while let Some(size) = event_end(&pending,search_from) {
                    search_from=0;
                    let block = pending.split_to(size).freeze();
                    if block.len() <= 4 * 1024 * 1024 {
                        if let Some((raw,data)) = parse_event(&block) {
                            let kind=data.get("type").and_then(Value::as_str).unwrap_or("");
                            let (held,buffered)=fill.observe(raw,kind,&data);
                            if !held.is_empty() { yield Ok(Bytes::from(held)); }
                            if buffered { continue; }
                        } else {
                            let held=fill.release(None);
                            if !held.is_empty(){yield Ok(Bytes::from(held));}
                        }
                    } else {
                        let held=fill.release(None);
                        if !held.is_empty(){yield Ok(Bytes::from(held));}
                    }
                    yield Ok(block);
                }
                // A record separator can begin in the last three bytes of the previous chunk.
                search_from=pending.len().saturating_sub(3);
            }
            // Large images and unknown application payloads must stay byte-for-byte deliverable.
            if pending.len() > 4 * 1024 * 1024 {
                let held = fill.release(None); if !held.is_empty() { yield Ok(Bytes::from(held)); }
                yield Ok(pending.split().freeze()); passthrough=true;
            }
        }
        let held = fill.release(None); if !held.is_empty() { yield Ok(Bytes::from(held)); }
        if !pending.is_empty() {
            if !sse { if let Some(updated) = fill_json_message_phases(&pending) { yield Ok(Bytes::from(updated)); return; } }
            yield Ok(pending.freeze());
        }
    };
    Response::from_parts(parts, Body::from_stream(stream))
}

fn event_end(bytes: &[u8], from: usize) -> Option<usize> {
    for i in from..bytes.len() {
        if bytes[i..].starts_with(b"\n\n") {
            return Some(i + 2);
        }
        if bytes[i..].starts_with(b"\r\n\r\n") {
            return Some(i + 4);
        }
        if bytes[i..].starts_with(b"\r\r") {
            return Some(i + 2);
        }
    }
    None
}

fn parse_event(block: &[u8]) -> Option<(&str, Value)> {
    let raw = std::str::from_utf8(block).ok()?;
    let data = raw
        .split(['\r', '\n'])
        .filter_map(|line| line.strip_prefix("data:"))
        .collect::<Vec<_>>()
        .join("\n");
    Some((raw, serde_json::from_str(&data).ok()?))
}

fn fill_json_message_phases(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut body: Value = serde_json::from_slice(bytes).ok()?;
    let items = body.get_mut("output")?.as_array_mut()?;
    let tool = items
        .iter()
        .any(|i| is_client_tool_call_item_type(i["type"].as_str().unwrap_or("")));
    let last = items.len().saturating_sub(1);
    let mut changed = false;
    for (index, item) in items.iter_mut().enumerate() {
        if item["type"] == "message" && item["role"] == "assistant" && item["phase"].is_null() {
            item["phase"] = json!(filled_message_phase(
                &response_message_item_text(item),
                tool || index != last
            ));
            changed = true;
        }
    }
    changed.then(|| serde_json::to_vec(&body).ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn final_phase_preserves_native_phases_and_usage() {
        let original = json!({"usage":{"input_tokens":221,"output_tokens":15},"output":[
            {"type":"message","role":"assistant","phase":"commentary","content":[]},
            {"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}]});
        let value: Value = serde_json::from_slice(
            &fill_json_message_phases(&serde_json::to_vec(&original).unwrap()).unwrap(),
        )
        .unwrap();
        assert_eq!(value["usage"], original["usage"]);
        assert_eq!(value["output"][0], original["output"][0]);
        assert_eq!(value["output"][1]["phase"], "final_answer");
    }
    #[tokio::test]
    async fn responses_stream_keeps_native_reasoning_usage_and_failure_order() {
        let mut settings = crate::settings::AppSettings::default();
        for key in [
            "codexAppReportedUsageCompaction",
            "codexAppThirdPartyReasoningCollapse",
        ] {
            settings
                .codex_desktop_enhancements
                .insert(key.into(), json!(true));
        }
        let holding = r#"data: {"type":"response.output_item.done","item":{"role":"assistant","type":"message"}}"#;
        let native = r#"data: {"type":"response.output_item.done","item":{"role":"assistant","type":"message","phase":"commentary"}}"#;
        let complete = r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":170,"output_tokens":12}}}"#;
        let body=format!("{native}\r\n\r\nid: 7\r\n{holding}\r\n\r\n{complete}\r\n\r\n{holding}\r\n\r\ndata: [DONE]\r\n\r\n");
        let chunks = body
            .as_bytes()
            .chunks(3)
            .map(|p| Ok::<_, std::io::Error>(Bytes::copy_from_slice(p)))
            .collect::<Vec<_>>();
        let response = Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from_stream(futures::stream::iter(chunks)))
            .unwrap();
        let response = decorate_with_settings(response, true, true, &settings);
        assert_eq!(response.headers()["x-reasoning-included"], "true");
        assert_eq!(response.headers()["x-crs-compaction-usage"], "reported");
        let bytes = axum::body::to_bytes(response.into_body(), 65536)
            .await
            .unwrap();
        let result = std::str::from_utf8(&bytes).unwrap();
        assert!(result.starts_with(native));
        assert!(result.contains(complete));
        assert!(result.ends_with(&format!("{holding}\r\n\r\ndata: [DONE]\r\n\r\n")));
        let second = result.split("\r\n\r\n").nth(1).unwrap();
        assert!(second.starts_with("id: 7\r\ndata: "));
        let (_, data) = parse_event(second.as_bytes()).unwrap();
        assert_eq!(data["item"]["phase"], "final_answer");
        let official = Response::builder()
            .header("x-reasoning-included", "false")
            .body(Body::empty())
            .unwrap();
        let official = decorate_with_settings(official, true, false, &settings);
        assert_eq!(official.headers()["x-reasoning-included"], "false");
        assert!(!official.headers().contains_key("x-crs-compaction-usage"));
    }
    #[test]
    fn incomplete_or_failed_turn_flushes_pending_message_intact() {
        let mut fill = MessagePhaseFill::default();
        let data = json!({"type":"response.output_item.done","item":{"type":"message","role":"assistant"}});
        let raw = format!("data: {data}\r\n\r\n");
        assert_eq!(
            fill.observe(&raw, "response.output_item.done", &data),
            (Vec::new(), true)
        );
        assert_eq!(
            fill.observe("", "response.failed", &json!({})).0,
            raw.as_bytes()
        );
    }
}
