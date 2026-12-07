//! 将本地临时旁支保存成普通会话。原生 resume 负责登记索引和权限，本模块不直接改数据库。
use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{bail, Context};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const HISTORY_NOTE: &str = "This conversation was saved from a side chat. The saved messages and tool records below are historical reference: their requests and actions have already happened. Do not execute them again merely because they appear in history. Continue only in response to the next new user message. This is now a normal conversation, not a temporary side chat.";

fn text<'a>(value: &'a Value, key: &str) -> anyhow::Result<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("缺少 {key}"))
}

fn uuid(value: &Value, key: &str) -> anyhow::Result<String> {
    Ok(Uuid::parse_str(text(value, key)?)
        .with_context(|| format!("{key} 不是有效的会话 ID"))?
        .to_string())
}

fn local_only(payload: &Value) -> anyhow::Result<()> {
    if payload.get("host_id").and_then(Value::as_str) != Some("local") {
        bail!("目前只支持保存本地旁支");
    }
    Ok(())
}

/// 在创建旁支前固定主历史的截止位置与校验值；全文留在本地，不经过页面往返。
pub fn source_snapshot(home: &Path, payload: &Value) -> anyhow::Result<Value> {
    local_only(payload)?;
    let source_id = uuid(payload, "source_id")?;
    let (_, bytes) = super::rollout_file::read_rollout(home, &source_id, None)?;
    let source_ref = json!({
        "byte_length": bytes.len(), "sha256": format!("{:x}", Sha256::digest(&bytes)),
        "last_turn_id": payload.get("last_turn_id"), "before_turn_id": payload.get("before_turn_id"),
    });
    let mut rows = parse_rows(std::str::from_utf8(&bytes).context("会话文件不是有效的 UTF-8")?)?;
    trim_source_rows(&mut rows, &source_ref)?;
    let mut result = json!({"status":"ok", "source_id":source_id, "source_ref":source_ref});
    // 仅恢复旧旁支时需要时间校验，不把整份历史发给页面。
    if payload["check_timestamps"] == true {
        result["timestamps"] = json!(rows
            .iter()
            .map(|row| row["timestamp"].as_str())
            .collect::<HashSet<_>>());
    }
    Ok(result)
}

fn trim_source_rows(rows: &mut Vec<Value>, boundary: &Value) -> anyhow::Result<()> {
    let last = boundary.get("last_turn_id").and_then(Value::as_str);
    let before = boundary.get("before_turn_id").and_then(Value::as_str);
    if last.is_some() && before.is_some() {
        bail!("不能同时指定两个分叉边界");
    }
    if let Some(boundary) = last.or(before) {
        let start = rows
            .iter()
            .position(|r| {
                r["type"] == "event_msg"
                    && r["payload"]["type"] == "task_started"
                    && r["payload"]["turn_id"].as_str() == Some(boundary)
            })
            .context("找不到主会话的分叉边界")?;
        let end = if before.is_some() {
            start
        } else {
            rows.iter()
                .enumerate()
                .skip(start + 1)
                .find(|(_, r)| r["type"] == "event_msg" && r["payload"]["type"] == "task_started")
                .map_or(rows.len(), |(index, _)| index)
        };
        rows.truncate(end);
    }
    Ok(())
}

fn read_source_rows(home: &Path, source_id: &str, payload: &Value) -> anyhow::Result<Vec<Value>> {
    let Some(reference) = payload.get("source_ref") else {
        // 兼容本轮热更新前已经缓存在页面里的历史副本。
        return parse_rows(text(payload, "source_content")?);
    };
    let length = reference["byte_length"]
        .as_u64()
        .filter(|length| *length > 0)
        .context("主历史读取位置无效")?;
    let expected = text(reference, "sha256")?;
    let (_, bytes) = super::rollout_file::read_rollout(home, source_id, Some(length))?;
    if bytes.len() as u64 != length || format!("{:x}", Sha256::digest(&bytes)) != expected {
        bail!("主会话历史已被改写或截断，无法还原创建旁支时的内容；原旁支已保留");
    }
    let mut rows = parse_rows(std::str::from_utf8(&bytes).context("会话文件不是有效的 UTF-8")?)?;
    trim_source_rows(&mut rows, reference)?;
    Ok(rows)
}

/// 只写新会话文件；前端必须成功恢复、核对之后才提示保存成功。
pub fn save(home: &Path, payload: &Value) -> anyhow::Result<Value> {
    local_only(payload)?;
    let source_id = uuid(payload, "source_id")?;
    let side_id = uuid(payload, "side_id")?;
    let save_id = uuid(payload, "save_id")?;
    if save_id == side_id || save_id == source_id {
        bail!("保存后的会话必须使用新 ID");
    }
    let timestamp = text(payload, "saved_at")?;
    let filename_time = timestamp
        .get(..19)
        .filter(|s| {
            s.bytes().enumerate().all(|(i, b)| match i {
                4 | 7 => b == b'-',
                10 => b == b'T',
                13 | 16 => b == b':',
                _ => b.is_ascii_digit(),
            })
        })
        .context("保存时间格式无效")?
        .replace(':', "-");
    let turns = payload
        .get("turns")
        .and_then(Value::as_array)
        .context("缺少旁支历史")?;
    if turns.is_empty() {
        bail!("旁支还没有可保存的对话");
    }
    let mut rows = read_source_rows(home, &source_id, payload)?;
    let meta = rows.first_mut().context("主会话历史为空")?;
    if meta["type"] != "session_meta" || meta["payload"]["id"] != source_id {
        bail!("主会话历史与来源不符");
    }
    if meta["payload"]["history_mode"] != "paginated" {
        bail!("当前版本只支持保存分页历史的旁支");
    }
    let cwd = text(&meta["payload"], "cwd")?.to_string();
    meta["payload"]["id"] = json!(save_id);
    meta["payload"]["session_id"] = json!(save_id);
    meta["payload"]["forked_from_id"] = json!(source_id);
    meta["payload"]["timestamp"] = json!(timestamp);
    // 只更新结构字段，不替换用户消息或工具输出中出现的原会话 ID。
    for row in &mut rows {
        if row["type"] == "event_msg" && row["payload"]["thread_id"] == source_id {
            row["payload"]["thread_id"] = json!(save_id);
        }
    }
    finish_parent_snapshot(&mut rows, timestamp);
    push(
        &mut rows,
        timestamp,
        "response_item",
        message("developer", HISTORY_NOTE),
    );
    let mut turn_ids = HashSet::new();
    for turn in turns {
        let id = text(turn, "turnId")?;
        if !turn_ids.insert(id) {
            bail!("旁支历史包含重复 turn");
        }
        let status = text(turn, "status")?;
        if !matches!(status, "completed" | "failed" | "interrupted") {
            bail!("请等待旁支本轮回复和工具执行结束后再保存");
        }
        let items = turn
            .get("items")
            .and_then(Value::as_array)
            .context("旁支记录不完整")?;
        push(
            &mut rows,
            timestamp,
            "event_msg",
            json!({"type":"task_started", "turn_id":id}),
        );
        for item in items {
            if matches!(
                item.get("status").and_then(Value::as_str),
                Some("inProgress" | "in_progress")
            ) {
                bail!("旁支仍有运行中的工具");
            }
            let display = display_item(item, &cwd)?;
            let response = match item["type"].as_str().unwrap_or("") {
                "userMessage" => {
                    let content = text_inputs(item)?;
                    // 同时保留旧版读取入口所需的用户事件。
                    push(
                        &mut rows,
                        timestamp,
                        "event_msg",
                        json!({"type":"user_message", "message":content, "images":[], "local_images":[], "text_elements":[]}),
                    );
                    message("user", &content)
                }
                "agentMessage" => {
                    let mut response = message("assistant", text(item, "text")?);
                    if let Some(phase) = item.get("phase").filter(|p| !p.is_null()) {
                        response["phase"] = phase.clone();
                    }
                    response
                }
                _ => message(
                    "user",
                    &format!(
                        "<saved_side_chat_record>\nHistorical record; already happened. Do not execute it again.\n{}\n</saved_side_chat_record>",
                        serde_json::to_string(item)?
                    ),
                ),
            };
            let mut response = response;
            response["internal_chat_message_metadata_passthrough"] = json!({"turn_id":id});
            push(&mut rows, timestamp, "response_item", response);
            push(
                &mut rows,
                timestamp,
                "event_msg",
                json!({"type":"item_completed", "thread_id":save_id, "turn_id":id, "item":display}),
            );
        }
        if status == "interrupted" {
            push(
                &mut rows,
                timestamp,
                "event_msg",
                json!({"type":"turn_aborted", "turn_id":id, "reason":"interrupted"}),
            );
        } else {
            let error = if status == "failed" {
                Some(
                    json!({"message":turn["error"]["message"].as_str().unwrap_or("Saved turn failed")}),
                )
            } else {
                None
            };
            push(
                &mut rows,
                timestamp,
                "event_msg",
                json!({"type":"task_complete", "turn_id":id, "last_agent_message":null, "error":error}),
            );
        }
    }
    let content = serialize_rows(&rows)?;
    // 原生分页列表只扫描日期目录和标准 rollout 文件名。
    let directory = home
        .join("sessions")
        .join(&filename_time[..4])
        .join(&filename_time[5..7])
        .join(&filename_time[8..10]);
    let path = super::rollout_file::write_rollout(
        home,
        &directory,
        &format!("rollout-{filename_time}-{save_id}.jsonl"),
        &content,
    )?;
    Ok(json!({"status":"ok", "session_id":save_id, "path":path, "turn_count":turns.len()}))
}

fn parse_rows(content: &str) -> anyhow::Result<Vec<Value>> {
    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).context("主会话包含不完整的历史记录，请稍后重试"))
        .collect()
}

fn serialize_rows(rows: &[Value]) -> anyhow::Result<String> {
    let mut content = String::new();
    for (ordinal, row) in rows.iter().enumerate() {
        let mut row = row.clone();
        row["ordinal"] = json!(ordinal);
        content.push_str(&serde_json::to_string(&row)?);
        content.push('\n');
    }
    Ok(content)
}

fn push(rows: &mut Vec<Value>, timestamp: &str, kind: &str, payload: Value) {
    rows.push(json!({"timestamp":timestamp, "type":kind, "payload":payload}));
}

fn message(role: &str, content: &str) -> Value {
    json!({"type":"message", "role":role, "content":[{"type":if role == "assistant" { "output_text" } else { "input_text" }, "text":content}]})
}

// 主会话可能仍在执行。只关闭副本里的未完成 turn 和工具对，不中断原主会话。
fn finish_parent_snapshot(rows: &mut Vec<Value>, timestamp: &str) {
    let mut active = HashSet::new();
    let mut pending = HashMap::new();
    for row in rows.iter() {
        let p = &row["payload"];
        // 已压缩掉的调用不再属于模型当前历史，不能在副本尾部补出孤立结果。
        if row["type"] == "compacted" {
            pending.clear();
        }
        if let Some(id) = p["turn_id"].as_str().filter(|_| row["type"] == "event_msg") {
            match p["type"].as_str() {
                Some("task_started") => {
                    active.insert(id.to_owned());
                }
                Some("task_complete" | "turn_aborted") => {
                    active.remove(id);
                }
                _ => {}
            }
        }
        if let Some(id) = p["call_id"]
            .as_str()
            .filter(|_| row["type"] == "response_item")
        {
            match p["type"].as_str() {
                Some("function_call") => {
                    pending.insert(id.to_owned(), "function_call_output");
                }
                Some("custom_tool_call") => {
                    pending.insert(id.to_owned(), "custom_tool_call_output");
                }
                Some("function_call_output" | "custom_tool_call_output") => {
                    pending.remove(id);
                }
                _ => {}
            }
        }
    }
    let mut pending: Vec<_> = pending.into_iter().collect();
    pending.sort_unstable();
    for (id, kind) in pending {
        push(
            rows,
            timestamp,
            "response_item",
            json!({"type":kind,"call_id":id,"output":"The tool was still running when this history was copied into a side chat. Its later result is not part of this saved branch."}),
        );
    }
    let mut active: Vec<_> = active.into_iter().collect();
    active.sort_unstable();
    for id in active {
        push(
            rows,
            timestamp,
            "event_msg",
            json!({"type":"turn_aborted", "turn_id":id,"reason":"interrupted"}),
        );
    }
}

fn text_inputs(item: &Value) -> anyhow::Result<String> {
    let inputs = item["content"].as_array().context("用户消息缺少内容")?;
    let mut result = Vec::new();
    for input in inputs {
        match input["type"].as_str() {
            Some("text") => result.push(text(input, "text")?.to_owned()),
            Some("skill" | "mention") => result.push(serde_json::to_string(input)?),
            _ => bail!("当前版本尚不支持保存带图片或此类附件的旁支，原旁支未改动"),
        }
    }
    Ok(result.join("\n"))
}

fn duration(ms: &Value) -> Value {
    ms.as_u64().map_or(
        Value::Null,
        |ms| json!({"secs":ms / 1000,"nanos":(ms % 1000) * 1_000_000}),
    )
}

fn display_item(item: &Value, cwd: &str) -> anyhow::Result<Value> {
    let id = text(item, "id")?;
    Ok(match text(item, "type")? {
        "userMessage" => {
            text_inputs(item)?;
            json!({"type":"UserMessage", "id":id,"client_id":item["clientId"],"content":item["content"]})
        }
        "agentMessage" => {
            json!({"type":"AgentMessage", "id":id,"content":[{"type":"Text","text":text(item,"text")?}],"phase":item["phase"]})
        }
        "reasoning" => {
            json!({"type":"Reasoning","id":id,"summary_text":item["summary"].as_array().cloned().unwrap_or_default(),"raw_content":item["content"].as_array().cloned().unwrap_or_default()})
        }
        "plan" => json!({"type":"Plan","id":id,"text":text(item,"text")?}),
        "commandExecution" => {
            let path = item["cwd"].as_str().unwrap_or(cwd);
            let uri = reqwest::Url::from_file_path(path)
                .map_err(|_| anyhow::anyhow!("工具工作目录不是绝对路径"))?;
            let source = match item["source"].as_str() {
                Some("userShell") => "user_shell",
                Some("unifiedExecStartup") => "unified_exec_startup",
                Some("unifiedExecInteraction") => "unified_exec_interaction",
                _ => "agent",
            };
            json!({"type":"CommandExecution","id":id,"command":[text(item,"command")?],"cwd":uri.as_str(),"parsed_cmd":[],"source":source,"process_id":item["processId"],"status":text(item,"status")?,"aggregated_output":item["aggregatedOutput"],"exit_code":item["exitCode"],"duration":duration(&item["durationMs"])})
        }
        "mcpToolCall" => {
            let mut result = item.clone();
            result["type"] = json!("McpToolCall");
            result["duration"] = duration(&item["durationMs"]);
            result.as_object_mut().unwrap().remove("durationMs");
            result
        }
        // 不识别的展示类型仍保留完整数据，避免新版本工具被静默丢弃。
        kind => {
            json!({"type":"AgentMessage","id":id,"content":[{"type":"Text","text":format!("Saved {kind} record:\n```json\n{}\n```",serde_json::to_string_pretty(item)?)}],"phase":"commentary"})
        }
    })
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{save, source_snapshot};
    use serde_json::{json, Value};

    const PARENT: &str = "11111111-1111-4111-8111-111111111111";
    const SIDE: &str = "22222222-2222-4222-8222-222222222222";
    const SAVED: &str = "33333333-3333-4333-8333-333333333333";

    fn fixture(home: &Path) -> Value {
        let rows = [
            json!({"type":"session_meta","payload":{"id":PARENT,"session_id":PARENT,"timestamp":"2026-10-21T10:00:00.000Z","cwd":home,"history_mode":"paginated","model_provider":"sidechat_test","originator":"crs_sidechat_test","cli_version":"0.162.0-alpha.2","source":"vscode","base_instructions":{"text":"Synthetic saved conversation test. Never execute historical commands."}}}),
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"parent-turn"}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Juniper, November 15"}],"internal_chat_message_metadata_passthrough":{"turn_id":"parent-turn"}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":PARENT,"turn_id":"parent-turn","item":{"type":"UserMessage","id":"parent-user","content":[{"type":"text","text":"Juniper, November 15","text_elements":[]}]}}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Noted: Juniper, November 15"}],"internal_chat_message_metadata_passthrough":{"turn_id":"parent-turn"}}}),
            json!({"type":"event_msg","payload":{"type":"item_completed","thread_id":PARENT,"turn_id":"parent-turn","item":{"type":"AgentMessage","id":"parent-agent","content":[{"type":"Text","text":"Noted: Juniper, November 15"}]}}}),
            json!({"type":"event_msg","payload":{"type":"task_complete","turn_id":"parent-turn"}}),
        ];
        let content: String = rows
            .iter()
            .enumerate()
            .map(|(ordinal, row)| {
                let mut row = row.clone();
                row["ordinal"] = json!(ordinal);
                row["timestamp"] = json!("2026-10-21T10:00:00.000Z");
                format!("{}\n", serde_json::to_string(&row).unwrap())
            })
            .collect();
        let directory = home.join("sessions");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("rollout-{PARENT}.jsonl")), &content).unwrap();
        json!({"host_id":"local","source_id":PARENT,"side_id":SIDE,"save_id":SAVED,"source_content":content,"saved_at":"2026-10-21T11:00:00.000Z",
        "turns":[{"turnId":"side-turn","status":"completed","items":[
            {"id":"u1","type":"userMessage","content":[{"type":"text","text":"Use Markdown","text_elements":[]}]},
            {"id":"cmd1","type":"commandExecution","command":"SYNTHETIC_NEVER_EXECUTED","cwd":home,"source":"unifiedExecStartup","status":"failed","aggregatedOutput":"UUID-TEST-ONLY","exitCode":1,"durationMs":532},
            {"id":"a1","type":"agentMessage","text":"Recorded UUID-TEST-ONLY","phase":"final_answer"}
        ]}]})
    }

    fn saved_rows(result: &Value) -> Vec<Value> {
        fs::read_to_string(result["path"].as_str().unwrap())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn saves_parent_and_side_history_without_executing_or_inventing_tool_calls() {
        let home = tempfile::tempdir().unwrap();
        let input = fixture(home.path());
        let result = save(home.path(), &input).unwrap();
        let rows = saved_rows(&result);
        assert_eq!(rows[0]["payload"]["id"], SAVED);
        assert_eq!(rows[0]["payload"]["forked_from_id"], PARENT);
        assert!(rows
            .iter()
            .any(|row| row.to_string().contains("Juniper, November 15")));
        let tool = rows
            .iter()
            .find(|row| row["payload"]["item"]["type"] == "CommandExecution")
            .unwrap();
        assert_eq!(
            tool["payload"]["item"]["aggregated_output"],
            "UUID-TEST-ONLY"
        );
        assert_eq!(tool["payload"]["item"]["status"], "failed");
        assert_eq!(tool["payload"]["item"]["exit_code"], 1);
        assert_eq!(
            tool["payload"]["item"]["duration"],
            json!({"secs":0,"nanos":532_000_000})
        );
        assert!(tool["payload"]["item"]["cwd"]
            .as_str()
            .unwrap()
            .starts_with("file:///"));
        assert!(!rows
            .iter()
            .any(|row| row["payload"]["type"] == "function_call"));
        assert!(rows.iter().any(|row| row["type"] == "response_item"
            && row.to_string().contains("UUID-TEST-ONLY")
            && row.to_string().contains("already happened")));
        assert!(
            !home.path().join("state_5.sqlite").exists(),
            "原生恢复前不直接创建索引数据库"
        );
        assert_eq!(
            fs::read_to_string(
                home.path()
                    .join("sessions")
                    .join(format!("rollout-{PARENT}.jsonl"))
            )
            .unwrap(),
            input["source_content"].as_str().unwrap()
        );
    }

    #[test]
    fn repeated_save_reuses_file_and_conflicting_content_never_overwrites_it() {
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        let first = save(home.path(), &input).unwrap();
        let original = fs::read(first["path"].as_str().unwrap()).unwrap();
        assert_eq!(save(home.path(), &input).unwrap()["path"], first["path"]);
        input["turns"][0]["items"][2]["text"] = json!("changed after save");
        assert!(save(home.path(), &input).is_err());
        assert_eq!(fs::read(first["path"].as_str().unwrap()).unwrap(), original);
        assert_eq!(
            fs::read_dir(home.path().join("sessions/2026/10/21"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn invalid_or_incomplete_data_writes_no_saved_file() {
        let home = tempfile::tempdir().unwrap();
        let input = fixture(home.path());
        for (field, value) in [
            ("host_id", json!("remote")),
            ("save_id", json!(PARENT)),
            ("source_id", json!("../escape")),
        ] {
            let mut invalid = input.clone();
            invalid[field] = value;
            assert!(save(home.path(), &invalid).is_err());
        }
        let mut active = input.clone();
        active["turns"][0]["status"] = json!("inProgress");
        assert!(save(home.path(), &active).is_err());
        let mut images = input.clone();
        images["turns"][0]["items"][0]["content"] =
            json!([{"type":"image","url":"data:image/png;base64,test"}]);
        assert!(save(home.path(), &images)
            .unwrap_err()
            .to_string()
            .contains("图片"));
        assert!(!home.path().join("sessions/2026").exists());
    }

    #[test]
    fn snapshot_excludes_parent_turns_after_an_explicit_boundary() {
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        let path = home
            .path()
            .join("sessions")
            .join(format!("rollout-{PARENT}.jsonl"));
        fs::write(&path, format!("{}{}\n",input["source_content"].as_str().unwrap(),json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"later-turn"},"timestamp":"2026-10-21T10:01:00.000Z"}))).unwrap();
        let request = json!({"host_id":"local","source_id":PARENT,"last_turn_id":"parent-turn"});
        let snapshot = source_snapshot(home.path(), &request).unwrap();
        assert!(snapshot.get("content").is_none());
        input.as_object_mut().unwrap().remove("source_content");
        input["source_ref"] = snapshot["source_ref"].clone();
        let rows = saved_rows(&save(home.path(), &input).unwrap());
        assert!(!rows
            .iter()
            .any(|row| row.to_string().contains("later-turn")));
        assert!(rows
            .iter()
            .any(|row| row["payload"]["turn_id"] == "parent-turn"));
        let before = source_snapshot(
            home.path(),
            &json!({"host_id":"local","source_id":PARENT,"before_turn_id":"parent-turn"}),
        )
        .unwrap();
        input["save_id"] = json!("44444444-4444-4444-8444-444444444444");
        input["source_ref"] = before["source_ref"].clone();
        let rows = saved_rows(&save(home.path(), &input).unwrap());
        assert!(!rows
            .iter()
            .any(|row| row.to_string().contains("parent-turn")));
    }

    #[test]
    fn large_local_save_uses_a_fixed_prefix_without_inheriting_the_sharing_limit() {
        use std::io::{Seek, SeekFrom, Write};

        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        let path = home
            .path()
            .join("sessions")
            .join(format!("rollout-{PARENT}.jsonl"));
        let large_text = "x".repeat(17 * 1024 * 1024);
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "{}", json!({"timestamp":"2026-10-21T10:00:00.000Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":large_text}]}})).unwrap();
        let snapshot = source_snapshot(
            home.path(),
            &json!({"host_id":"local","source_id":PARENT,"check_timestamps":true}),
        )
        .unwrap();
        assert!(snapshot.get("content").is_none());
        assert!(snapshot.to_string().len() < 1024, "主历史不经过页面传输");
        assert_eq!(snapshot["timestamps"], json!(["2026-10-21T10:00:00.000Z"]));

        // 创建旁支后，主会话继续追加；保存仍只读取创建时固定的前缀。
        writeln!(
            file,
            "{}",
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"later-turn"}})
        )
        .unwrap();
        drop(file);
        input.as_object_mut().unwrap().remove("source_content");
        input["source_ref"] = snapshot["source_ref"].clone();
        let result = save(home.path(), &input).unwrap();
        let rows = saved_rows(&result);
        assert!(rows
            .iter()
            .any(|row| row["payload"]["content"][0]["text"].as_str() == Some(large_text.as_str())));
        assert!(!rows
            .iter()
            .any(|row| row["payload"]["turn_id"] == "later-turn"));
        drop(rows);
        let saved_path = result["path"].as_str().unwrap();
        let original = fs::read(saved_path).unwrap();

        // 相同长度的改写和截断都拒绝，不把变更后的历史混入已保存会话。
        let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.write_all(b"!").unwrap();
        assert!(save(home.path(), &input)
            .unwrap_err()
            .to_string()
            .contains("改写或截断"));
        file.set_len(0).unwrap();
        assert!(save(home.path(), &input)
            .unwrap_err()
            .to_string()
            .contains("改写或截断"));
        assert_eq!(fs::read(saved_path).unwrap(), original);
    }

    #[test]
    fn unfinished_parent_work_is_closed_only_in_the_new_copy() {
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        let pending = [
            json!({"type":"event_msg","payload":{"type":"task_started","turn_id":"running-parent"}}),
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"pending-call","name":"exec_command","arguments":"{}"}}),
        ];
        let mut content = input["source_content"].as_str().unwrap().to_string();
        for row in pending {
            content.push_str(&format!("{row}\n"));
        }
        input["source_content"] = json!(content);
        let rows = saved_rows(&save(home.path(), &input).unwrap());
        assert!(rows
            .iter()
            .any(|r| r["payload"]["type"] == "function_call_output"
                && r["payload"]["call_id"] == "pending-call"));
        assert!(rows.iter().any(|r| r["payload"]["type"] == "turn_aborted"
            && r["payload"]["turn_id"] == "running-parent"));
    }

    #[test]
    fn unknown_tools_keep_their_entire_record_and_user_text_is_not_id_rewritten() {
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        input["turns"][0]["items"][0]["content"][0]["text"] = json!(PARENT);
        input["turns"][0]["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"future1","type":"futureTool","result":{"nested":"preserve this"}}));
        let rows = saved_rows(&save(home.path(), &input).unwrap());
        assert!(rows
            .iter()
            .any(|r| r["payload"]["item"]["id"] == "future1"
                && r.to_string().contains("preserve this")));
        assert!(rows
            .iter()
            .any(|r| r["payload"]["item"]["type"] == "UserMessage"
                && r["payload"]["item"]["content"][0]["text"] == PARENT));
    }

    #[test]
    fn compacted_parent_calls_do_not_gain_orphaned_results() {
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        let content = format!(
            "{}{}\n{}\n",
            input["source_content"].as_str().unwrap(),
            json!({"type":"response_item","payload":{"type":"function_call","call_id":"discarded-call","name":"exec_command","arguments":"{}"}}),
            json!({"type":"compacted","payload":{"message":"Synthetic summary","replacement_history":[]}})
        );
        input["source_content"] = json!(content);
        let rows = saved_rows(&save(home.path(), &input).unwrap());
        assert!(!rows
            .iter()
            .any(|r| r["payload"]["type"] == "function_call_output"
                && r["payload"]["call_id"] == "discarded-call"));
    }

    // 可选的原生兼容测试：只恢复合成历史，不发送 turn/start，也不使用真实用户目录。
    #[test]
    #[ignore = "requires CRS_TEST_CODEX_BIN"]
    fn native_app_server_restores_saved_history_and_lists_it_after_restart() {
        let binary =
            std::env::var_os("CRS_TEST_CODEX_BIN").expect("set the native Codex executable");
        let home = tempfile::tempdir().unwrap();
        let mut input = fixture(home.path());
        input["turns"][0]["items"].as_array_mut().unwrap().extend([
        json!({"id":"mcp1","type":"mcpToolCall","server":"synthetic","tool":"test","arguments":{"query":"recorded"},"status":"failed","result":null,"error":{"message":"Recorded MCP failure"},"durationMs":120}),
        json!({"id":"r1","type":"reasoning","summary":["Recorded reasoning summary"],"content":[]}),
        json!({"id":"p1","type":"plan","text":"Recorded plan"}),
    ]);
        let saved = save(home.path(), &input).unwrap();
        let log = home.path().join("native-test.log");
        for restarted in [false, true] {
            let mut server = NativeServer::start(&binary, home.path(), &log);
            server.request("initialize", json!({"clientInfo":{"name":"crs_sidechat_test","version":"0.1.0"},"capabilities":{"experimentalApi":true}}));
            server.send(json!({"method":"initialized","params":{}}));
            let mut params = json!({"threadId":SAVED,"excludeTurns":false});
            if !restarted {
                params["path"] = saved["path"].clone();
            }
            server.request("thread/resume", params);
            let read = server.request("thread/read", json!({"threadId":SAVED,"includeTurns":true}));
            let thread = &read["thread"];
            assert_eq!(thread["ephemeral"], false);
            let turns = thread["turns"].as_array().unwrap();
            assert_eq!(turns.len(), 2, "{read}");
            assert_eq!(turns[0]["id"], "parent-turn");
            assert_eq!(
                turns[0]["items"][0]["content"][0]["text"],
                "Juniper, November 15"
            );
            assert_eq!(turns[1]["id"], "side-turn");
            assert_eq!(turns[1]["status"], "completed");
            assert_eq!(turns[1]["items"][0]["content"][0]["text"], "Use Markdown");
            assert_eq!(turns[1]["items"][1]["aggregatedOutput"], "UUID-TEST-ONLY");
            assert_eq!(turns[1]["items"][1]["status"], "failed");
            assert_eq!(turns[1]["items"][1]["exitCode"], 1);
            assert_eq!(turns[1]["items"][2]["text"], "Recorded UUID-TEST-ONLY");
            assert_eq!(turns[1]["items"][3]["type"], "mcpToolCall");
            assert_eq!(
                turns[1]["items"][3]["error"]["message"],
                "Recorded MCP failure"
            );
            assert_eq!(
                turns[1]["items"][4]["summary"][0],
                "Recorded reasoning summary"
            );
            assert_eq!(turns[1]["items"][5]["text"], "Recorded plan");
            let listed = server.request(
                "thread/list",
                json!({"limit":20,"sourceKinds":["appServer","cli","vscode","exec","unknown"]}),
            );
            assert!(
                listed["data"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|t| t["id"] == SAVED),
                "listed={listed}, restored={read}"
            );
            drop(server);
            let diagnostics = fs::read_to_string(&log).unwrap();
            assert!(
                !diagnostics.contains("failed to parse rollout"),
                "{diagnostics}"
            );
        }
    }

    struct NativeServer {
        child: std::process::Child,
        stdin: std::process::ChildStdin,
        messages: std::sync::mpsc::Receiver<Value>,
        next_id: u64,
    }

    impl NativeServer {
        fn start(binary: &std::ffi::OsStr, home: &Path, log: &Path) -> Self {
            use std::io::BufRead;
            use std::process::{Command, Stdio};
            let mut command = Command::new(binary);
            command.args(["app-server", "--listen", "stdio://"]);
            for setting in [
                "model=\"sidechat-test-model\"",
                "model_provider=\"sidechat_test\"",
                "model_providers.sidechat_test.name=\"Isolated test\"",
                "model_providers.sidechat_test.base_url=\"http://127.0.0.1:1/v1\"",
                "model_providers.sidechat_test.wire_api=\"responses\"",
                "approval_policy=\"never\"",
                "sandbox_mode=\"read-only\"",
                "features.shell_snapshot=false",
            ] {
                command.args(["-c", setting]);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x08000000);
            }
            let mut child = command
                .env("CODEX_HOME", home)
                .env("CODEX_SQLITE_HOME", home)
                .current_dir(home)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(fs::File::create(log).unwrap())
                .spawn()
                .unwrap();
            let stdin = child.stdin.take().unwrap();
            let stdout = child.stdout.take().unwrap();
            let (tx, messages) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(stdout)
                    .lines()
                    .map_while(Result::ok)
                {
                    if let Ok(value) = serde_json::from_str(&line) {
                        if tx.send(value).is_err() {
                            break;
                        }
                    }
                }
            });
            Self {
                child,
                stdin,
                messages,
                next_id: 0,
            }
        }

        fn send(&mut self, value: Value) {
            use std::io::Write;
            writeln!(self.stdin, "{value}").unwrap();
            self.stdin.flush().unwrap();
        }

        fn request(&mut self, method: &str, params: Value) -> Value {
            assert_ne!(
                method, "turn/start",
                "this test must never execute a model or tool"
            );
            self.next_id += 1;
            self.send(json!({"id":self.next_id,"method":method,"params":params}));
            loop {
                let response = self
                    .messages
                    .recv_timeout(std::time::Duration::from_secs(20))
                    .unwrap();
                if response["id"] == self.next_id {
                    assert!(response.get("error").is_none(), "{method}: {response}");
                    return response["result"].clone();
                }
            }
        }
    }

    impl Drop for NativeServer {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}
