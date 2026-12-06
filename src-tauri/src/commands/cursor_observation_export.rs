use serde::{Deserialize, Serialize};
use tauri_plugin_dialog::DialogExt;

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
    provider_id: String,
    slot_id: String,
    status: i64,
    result: String,
    error_code: Option<String>,
    duration_ms: i64,
    ttft_ms: Option<i64>,
    #[serde(default)]
    usage: Usage,
    estimated_cost: Option<f64>,
    currency: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    channel_id: String,
    eligible: bool,
    score: i64,
    #[serde(default)]
    reason_codes: Vec<String>,
    recent_ttft_ms: Option<i64>,
    recent_success_basis_points: Option<i64>,
    pricing_known: Option<bool>,
    estimated_cost_micros_usd: Option<i64>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Decision {
    decision_id: String,
    strategy: String,
    selected_channel_id: Option<String>,
    #[serde(default)]
    candidates: Vec<Candidate>,
    attempt_count: Option<i64>,
    duration_ms: Option<i64>,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    estimated_cost_micros_usd: Option<i64>,
    result: Option<String>,
    timestamp_unix_ms: Option<i64>,
    model_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExportRow {
    request_id: String,
    model_id: String,
    session_hash: Option<String>,
    timestamp_unix_ms: i64,
    duration_ms: i64,
    result: String,
    error_code: Option<String>,
    #[serde(default)]
    attempts: Vec<Attempt>,
    #[serde(default)]
    usage: Usage,
    #[serde(default)]
    decision: Decision,
}

fn write_rows(path: &std::path::Path, rows: &[ExportRow]) -> Result<(), String> {
    let mut output = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut output, row)
            .map_err(|_| "cursorExportInvalidMetadata".to_owned())?;
        output.push(b'\n');
    }
    let text =
        std::str::from_utf8(&output).map_err(|_| "cursorExportInvalidMetadata".to_owned())?;
    crate::config::write_text_file_private(path, text)
        .map_err(|_| "cursorExportWriteFailed".to_owned())
}

/// Only a path picked in the native save dialog can receive the typed request metadata.
#[tauri::command]
pub(crate) async fn cursor_gateway_save_export<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    rows: Vec<ExportRow>,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let file = app
            .dialog()
            .file()
            .add_filter("JSON Lines", &["jsonl"])
            .set_file_name("cursor-gateway-requests.jsonl")
            .blocking_save_file();
        let Some(file) = file else { return Ok(None) };
        let path = file
            .into_path()
            .map_err(|_| "cursorExportInvalidPath".to_owned())?;
        write_rows(&path, &rows)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    })
    .await
    .map_err(|_| "cursorExportWriteFailed".to_owned())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    #[test]
    fn cursor_gateway_export_writes_only_metadata_and_preserves_unknown_and_zero() {
        let marker = "TEST_ONLY_PRIVATE_CONTENT";
        let row = json!({
            "requestId":"id","modelId":"m","timestampUnixMs":1,"durationMs":5,"result":"succeeded","prompt":marker,"authorization":marker,
            "usage":{"outputTokens":0,"raw":marker},
            "attempts":[{"providerId":"p","slotId":"primary","result":"succeeded","status":200,"durationMs":1,"estimatedCost":0.0,"currency":"USD","rawError":marker}],
            "decision":{"decisionId":"d","strategy":"manual","candidates":[{"channelId":"p","eligible":true,"score":0,"reasonCodes":["manual_order"],"body":marker}]}
        });
        let rows = serde_json::from_value::<Vec<ExportRow>>(json!([row, row])).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("metadata.jsonl");
        write_rows(&path, &rows).unwrap();
        let data = std::fs::read_to_string(path).unwrap();
        assert!(!data.contains(marker));
        let lines = data
            .lines()
            .map(serde_json::from_str::<Value>)
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["usage"]["outputTokens"], 0);
        assert!(lines[0]["usage"]["inputTokens"].is_null());
        assert_eq!(lines[0]["attempts"][0]["estimatedCost"], 0.0);
    }
}
