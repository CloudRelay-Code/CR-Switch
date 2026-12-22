use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::Deserialize;

use super::compatibility::Protocol;

// Model IDs and capability defaults come from 模型参数汇总_2026-12-02.md.
// SHA-256: 3d267c53612f2a5ed924a80b7e5618a57e3301f8131e319898d4dfa9e68f0b4b
const SOURCE: &str = include_str!("model_parameters_2026_12_02.json");

#[derive(Debug, Deserialize)]
#[cfg_attr(test, derive(PartialEq))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ModelParameters {
    pub(super) context_window: u64,
    pub(super) max_output_tokens: Option<u64>,
    configured_output_tokens: Option<u64>,
    pub(super) input_modalities: Option<Vec<String>>,
    pub(super) reasoning: Option<bool>,
    #[serde(default)]
    pub(super) reasoning_efforts: Vec<String>,
    #[serde(default)]
    effort_protocols: Vec<Protocol>,
    pub(super) default_reasoning_effort: Option<String>,
    pub(super) can_disable_thinking: Option<bool>,
    pub(super) adaptive_thinking: Option<bool>,
    pub(super) always_thinking: Option<bool>,
    pub(super) tool_call: Option<bool>,
    pub(super) fast: Option<bool>,
    pub(super) lite: Option<bool>,
}

impl ModelParameters {
    pub(super) fn output_limit(&self) -> Option<u64> {
        self.configured_output_tokens.or(self.max_output_tokens)
    }

    pub(super) fn efforts(&self, protocol: Protocol) -> &[String] {
        if self.effort_protocols.contains(&protocol) {
            &self.reasoning_efforts
        } else {
            &[]
        }
    }

    pub(super) fn image_input(&self) -> Option<bool> {
        self.input_modalities
            .as_ref()
            .map(|input| input.iter().any(|v| v == "image"))
    }
}

pub(super) fn lookup(model_id: &str) -> Option<&'static ModelParameters> {
    static ROWS: OnceLock<BTreeMap<String, ModelParameters>> = OnceLock::new();
    let rows = ROWS.get_or_init(|| {
        serde_json::from_str(SOURCE).unwrap_or_else(|error| {
            log::error!("Invalid bundled CloudRelay model parameters: {error}");
            BTreeMap::new()
        })
    });
    rows.get(model_id).or_else(|| {
        let previous = match model_id {
            "gpt-6.3-astra" => "gpt-6.2-astra",
            "claude-opus-5-6" => "claude-opus-5-5",
            "claude-sonnet-5-6" => "claude-sonnet-5-5",
            _ => return None,
        };
        rows.get(previous)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloudrelay_parameter_rows_have_valid_configured_limits() {
        let rows: BTreeMap<String, ModelParameters> = serde_json::from_str(SOURCE).unwrap();
        assert_eq!(rows.len(), 57);
        assert_eq!(
            rows.values()
                .filter(|row| row.context_window == 500_000)
                .count(),
            46
        );
        assert_eq!(
            rows.values()
                .filter(|row| row.context_window == 272_000)
                .count(),
            11
        );
        assert_eq!(
            rows.values()
                .filter(|row| row.output_limit().is_none())
                .count(),
            11
        );
        assert!(rows.values().all(|row| {
            row.output_limit()
                .is_none_or(|output| output > 0 && output < row.context_window)
                && row
                    .default_reasoning_effort
                    .as_deref()
                    .is_none_or(|effort| row.reasoning_efforts.iter().any(|level| level == effort))
        }));
        assert_eq!(lookup("claude-sonnet-4-5").unwrap().context_window, 272_000);
        assert_eq!(
            lookup("deepseek-v4-pro").unwrap().output_limit(),
            Some(393_216)
        );
        assert_eq!(
            lookup("kimi-k3.1-pro-highspeed").unwrap().output_limit(),
            Some(131_072)
        );
        assert_eq!(lookup("glm-5.3-prime").unwrap().output_limit(), None);
        assert!(lookup("gpt-5.4-2026-03-05").is_none());
        assert!(lookup("GPT-5.4").is_none());
    }
}
