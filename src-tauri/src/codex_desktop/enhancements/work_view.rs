use anyhow::Context;
use std::path::Path;
/// Codex 桌面端 `[desktop]` 里的详情模式键。
const DETAIL_MODE_KEY: &str = "conversationDetailMode";
/// 官方取值：Codex（命令式）视图。
const CODEX_DETAIL_MODE: &str = "STEPS_COMMANDS";

/// 只改 `[desktop] conversationDetailMode`，保留文件其余内容与注释。
pub fn force_codex_detail_mode(home: &Path) -> anyhow::Result<Option<String>> {
    let path = home.join("config.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // 新装环境还没有 config.toml 时不主动创建：没有 desktop 段就没有 Work 视图。
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("读取 {} 失败", path.display())),
    };
    let mut doc: toml_edit::DocumentMut = text
        .parse()
        .with_context(|| format!("解析 {} 失败", path.display()))?;
    let current = doc
        .get("desktop")
        .and_then(|desktop| desktop.get(DETAIL_MODE_KEY))
        .and_then(|value| value.as_str())
        .map(str::to_owned);
    if current.as_deref() == Some(CODEX_DETAIL_MODE) {
        return Ok(None);
    }
    if doc.get("desktop").is_none() {
        doc["desktop"] = toml_edit::table();
    }
    let desktop = doc["desktop"]
        .as_table_mut()
        .context("config.toml 的 [desktop] 不是表，跳过详情模式改写")?;
    desktop[DETAIL_MODE_KEY] = toml_edit::value(CODEX_DETAIL_MODE);
    super::atomic_write(&path, doc.to_string().as_bytes())
        .with_context(|| format!("写入 {} 失败", path.display()))?;
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_config(home: &Path, desktop: &str) {
        std::fs::write(
            home.join("config.toml"),
            format!("model = \"gpt-5\"\n\n[desktop]\n{desktop}"),
        )
        .unwrap();
    }

    #[test]
    fn forces_codex_detail_mode_when_work_view_is_open() {
        let temp = tempfile::tempdir().unwrap();
        write_config(
            temp.path(),
            "conversationDetailMode = \"STEPS_PROSE\"\nshow-context-window-usage = true\n",
        );
        let replaced = force_codex_detail_mode(temp.path()).unwrap();
        assert_eq!(replaced.as_deref(), Some("STEPS_PROSE"));
        let config = std::fs::read_to_string(temp.path().join("config.toml")).unwrap();
        assert!(config.contains("conversationDetailMode = \"STEPS_COMMANDS\""));
        assert!(config.contains("show-context-window-usage = true"));
        assert!(config.contains("model = \"gpt-5\""));
    }

    #[test]
    fn second_run_is_a_no_op() {
        let temp = tempfile::tempdir().unwrap();
        write_config(temp.path(), "conversationDetailMode = \"STEPS_COMMANDS\"\n");
        assert_eq!(force_codex_detail_mode(temp.path()).unwrap(), None);
    }

    #[test]
    fn creates_desktop_section_when_missing() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::write(temp.path().join("config.toml"), "model = \"gpt-5\"\n").unwrap();
        assert_eq!(force_codex_detail_mode(temp.path()).unwrap(), None);
        let config = std::fs::read_to_string(temp.path().join("config.toml")).unwrap();
        assert!(config.contains("[desktop]"));
        assert!(config.contains("conversationDetailMode = \"STEPS_COMMANDS\""));
    }

    #[test]
    fn missing_config_is_left_alone() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(force_codex_detail_mode(temp.path()).unwrap(), None);
        assert!(!temp.path().join("config.toml").exists());
    }
}
