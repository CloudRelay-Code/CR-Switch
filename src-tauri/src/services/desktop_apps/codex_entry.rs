#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Entry {
    pub root: String,
    pub relative: String,
    pub app_id: String,
    hidden: bool,
}

pub(super) fn select(raw: &str) -> Result<Entry, String> {
    let entries: Vec<Entry> = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let mut eligible = entries.into_iter().filter(|e| {
        let mut parts = e.relative.rsplit(['/', '\\']);
        !e.hidden
            && !e.app_id.eq_ignore_ascii_case("Skydive")
            && matches!(parts.next(), Some("ChatGPT.exe" | "Codex.exe"))
            && !parts.any(|part| part.eq_ignore_ascii_case("resources"))
    });
    let error = "Cannot identify a unique registered Codex desktop application";
    let selected = eligible.next().ok_or(error)?;
    if eligible.next().is_some() {
        return Err(error.into());
    }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn visible_entry_keeps_its_own_id_and_path_in_either_order() {
        let main = json!({"root":"base","appId":"App","relative":"app/ChatGPT.exe","hidden":false});
        let hidden = json!({"appId":"Skydive","hidden":true,
            "root":"base","relative":"app/ChatGPT.exe"});
        let mut apps = vec![
            main,
            hidden,
            json!({"root":"base","appId":"Helper","relative":"app/resources/Codex.exe","hidden":false}),
            json!({"root":"base","appId":"Hidden","relative":"app/Codex.exe","hidden":true}),
        ];
        for _ in 0..2 {
            let picked = select(&json!(apps).to_string()).unwrap();
            assert_eq!(
                (
                    picked.root.as_str(),
                    picked.app_id.as_str(),
                    picked.relative.as_str()
                ),
                ("base", "App", "app/ChatGPT.exe")
            );
            apps.reverse();
        }
    }

    #[test]
    fn ambiguous_hidden_or_missing_entries_are_not_launched() {
        let mut item =
            json!({"root":"base","appId":"App","relative":"app\\Codex.exe","hidden":false});
        assert!(select("[]").is_err());
        assert!(select(&json!([item]).to_string()).is_ok());
        let mut other = item.clone();
        other["appId"] = json!("Second");
        assert!(select(&json!([item, other]).to_string()).is_err());
        item["appId"] = json!("Skydive");
        assert!(select(&json!([item]).to_string()).is_err());
    }
}
