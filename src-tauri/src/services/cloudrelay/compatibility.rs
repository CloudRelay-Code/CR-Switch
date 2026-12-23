use crate::app_config::AppType;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Protocol {
    Messages,
    Responses,
    Chat,
    Gemini,
}

impl Protocol {
    pub(crate) fn api(self) -> &'static str {
        match self {
            Self::Messages => "anthropic-messages",
            Self::Responses => "openai-responses",
            Self::Chat => "openai-completions",
            Self::Gemini => "google-generative-ai",
        }
    }

    pub(crate) fn route_format(self) -> &'static str {
        match self {
            Self::Messages => "anthropic",
            Self::Responses => "openai_responses",
            Self::Chat => "openai_chat",
            Self::Gemini => "gemini_native",
        }
    }

    pub(crate) fn version(self) -> &'static str {
        match self {
            Self::Gemini => "/v1beta",
            _ => "/v1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Reason {
    Inactive,
    Expired,
    Ungrouped,
    UnknownPlatform,
    ClaudeCodeOnly,
    UnsupportedProtocol,
    ModelCatalogUnavailable,
    NoCompatibleModel,
    CredentialStoreUnavailable,
    RequiresRouting,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClientCompatibility {
    pub app_id: String,
    pub compatible: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<Reason>,
}

pub(crate) fn native_protocols(app: &AppType) -> &'static [Protocol] {
    use Protocol::*;
    match app {
        AppType::Claude | AppType::ClaudeDesktop => &[Messages],
        AppType::Codex | AppType::GrokBuild => &[Responses],
        AppType::Gemini => &[Gemini],
        AppType::Agy => &[Gemini, Chat],
        AppType::WorkBuddy | AppType::Codebuddy | AppType::Cursor => &[Chat],
        AppType::Hermes | AppType::Copilot | AppType::Dsh | AppType::Mcode | AppType::ZCode => {
            &[Chat, Responses, Messages]
        }
        AppType::OpenCode | AppType::OpenClaw | AppType::Pi | AppType::Omp | AppType::Kimi => {
            &[Chat, Responses, Messages, Gemini]
        }
    }
}

fn routing_protocols(app: &AppType) -> &'static [Protocol] {
    use Protocol::*;
    match app {
        AppType::Claude | AppType::ClaudeDesktop => &[Responses, Chat, Gemini],
        AppType::Codex | AppType::GrokBuild => &[Chat, Messages],
        _ => &[],
    }
}

fn group_protocols(platform: &str, allow_messages: bool) -> Option<&'static [Protocol]> {
    use Protocol::*;
    match platform {
        "openai" if allow_messages => Some(&[Responses, Chat, Messages]),
        "openai" => Some(&[Responses, Chat]),
        "anthropic" => Some(&[Messages, Responses, Chat]),
        "gemini" => Some(&[Gemini, Chat]),
        "antigravity" => Some(&[Gemini, Messages, Responses, Chat]),
        "grok" => Some(&[Responses, Chat, Messages]),
        "kimi" | "deepseek" | "opencode_go" | "cline" => Some(&[Chat, Responses, Messages]),
        "zhipu" | "command_code" => Some(&[Chat, Messages, Responses]),
        "minimax" => Some(&[Messages, Chat, Responses]),
        "composite" => Some(&[Chat, Responses, Messages, Gemini]),
        // System One uses its own protocol, which none of the desktop adapters implement.
        "typesafe" => Some(&[]),
        _ => None,
    }
}

pub(crate) fn candidates(
    app: &AppType,
    active: bool,
    platform: Option<&str>,
    claude_code_only: bool,
    has_fallback: bool,
    allow_messages: bool,
    routing: bool,
) -> Result<Vec<Protocol>, Reason> {
    if !active {
        return Err(Reason::Inactive);
    }
    let platform = platform.ok_or(Reason::Ungrouped)?;
    if claude_code_only && !has_fallback && app != &AppType::Claude {
        return Err(Reason::ClaudeCodeOnly);
    }
    let offered = group_protocols(platform, allow_messages).ok_or(Reason::UnknownPlatform)?;
    let pick = |protocols: &[Protocol]| -> Vec<Protocol> {
        offered
            .iter()
            .copied()
            .filter(|protocol| protocols.contains(protocol))
            .collect()
    };
    let mut compatible = pick(native_protocols(app));
    // Cursor sends Chat to a custom endpoint. A personal HTTPS gateway can
    // translate that request to Responses without enabling the CRS local proxy.
    if app == &AppType::Cursor && offered.contains(&Protocol::Responses) {
        compatible.push(Protocol::Responses);
    }
    let conversion = pick(routing_protocols(app));
    if routing {
        compatible.extend(conversion.iter().copied());
    }
    if !compatible.is_empty() {
        Ok(compatible)
    } else if !conversion.is_empty() {
        Err(Reason::RequiresRouting)
    } else {
        Err(Reason::UnsupportedProtocol)
    }
}

pub(crate) fn endpoint_base(base_url: &str, platform: &str, protocol: Protocol) -> String {
    let base_url = base_url.trim_end_matches('/');
    if platform == "antigravity" && matches!(protocol, Protocol::Messages | Protocol::Gemini) {
        format!("{base_url}/antigravity")
    } else {
        base_url.to_string()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Model {
    pub(crate) id: String,
    pub(crate) label: String,
    // Only missing or null metadata allows the platform fallback.
    advertised_protocols: Option<Vec<Protocol>>,
}

fn advertised_protocol(delimiter: &str) -> Option<Protocol> {
    match delimiter {
        "anthropic" | "anthropic-messages" | "messages" => Some(Protocol::Messages),
        "openai-responses" | "responses" => Some(Protocol::Responses),
        "openai" | "openai-chat" | "chat_completions" | "openai-completions" => {
            Some(Protocol::Chat)
        }
        "gemini" | "google-generative-ai" => Some(Protocol::Gemini),
        _ => None,
    }
}

#[derive(Clone, Copy)]
enum CatalogSource {
    Site,
    Saved,
}

fn dedicated_media_id(lower_id: &str) -> bool {
    static BANANA: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"^(?:gemini[-_ ]+)?nano[-_ ]?banana",
            r"(?:[-_ ]?(?:pro|[0-9]+(?:\.[0-9]+)?))?(?:[-_ ]+[0-9]+k)?$"
        ))
        .expect("valid Nano Banana alias pattern")
    });
    let name = lower_id.rsplit('/').next().unwrap_or(lower_id);
    let family = |base: &str| {
        name == base
            || name
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with('-'))
    };
    let segment = |part: &str| name.split('-').any(|item| item == part);
    [
        "gpt-image",
        "dall-e",
        "dalle",
        "imagen",
        "veo",
        "sora",
        "grok-imagine",
        "grok-video",
        "imagine",
    ]
    .into_iter()
    .any(family)
        || (name.starts_with("gemini-") && segment("image"))
        || (name.starts_with("grok-") && (segment("image") || segment("video")))
        || segment("seedance")
        || BANANA.is_match(name)
}

fn site_media_signal(entry: &Value, endpoints: &[Value]) -> bool {
    let media_output = entry
        .get("output_modalities")
        .and_then(Value::as_array)
        .is_some_and(|values| {
            values.iter().filter_map(Value::as_str).any(|value| {
                value.eq_ignore_ascii_case("image") || value.eq_ignore_ascii_case("video")
            })
        });
    media_output
        || endpoints.iter().filter_map(Value::as_str).any(|name| {
            name.eq_ignore_ascii_case("image-generation")
                || name.eq_ignore_ascii_case("openai-video")
        })
}

pub(crate) fn parse_models(body: &Value) -> Vec<Model> {
    parse_catalog(body, CatalogSource::Site)
}

pub(super) fn parse_saved_models(body: &Value) -> Vec<Model> {
    parse_catalog(body, CatalogSource::Saved)
}

fn parse_catalog(body: &Value, source: CatalogSource) -> Vec<Model> {
    let Some(entries) = body
        .get("data")
        .or_else(|| body.get("models"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut seen = HashSet::new();
    entries
        .iter()
        .filter_map(|entry| {
            let id = entry
                .get("id")
                .or_else(|| entry.get("slug"))
                .or_else(|| entry.get("name"))?
                .as_str()?;
            let id = id.strip_prefix("models/").unwrap_or(id);
            if id.is_empty()
                || id.len() > 256
                || id.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                return None;
            }

            let lower = id.to_ascii_lowercase();
            let endpoint_types = entry
                .get("supported_endpoint_types")
                .filter(|v| !v.is_null());
            let capabilities = endpoint_types
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let excluded_by_site_rules = matches!(source, CatalogSource::Site)
                && (id.contains('*')
                    || dedicated_media_id(&lower)
                    || site_media_signal(entry, capabilities));
            if excluded_by_site_rules
                || ["embed", "rerank", "whisper", "-tts", "-transcribe"]
                    .iter()
                    .any(|marker| lower.contains(marker))
                || matches!(
                    entry.get("visibility").and_then(Value::as_str),
                    Some("hide" | "hidden")
                )
                || entry.get("supported_in_api").and_then(Value::as_bool) == Some(false)
                || entry
                    .get("output_modalities")
                    .and_then(Value::as_array)
                    .is_some_and(|v| !v.iter().any(|m| m.as_str() == Some("text")))
                || entry
                    .get("supportedGenerationMethods")
                    .and_then(Value::as_array)
                    .is_some_and(|v| !v.iter().any(|m| m.as_str() == Some("generateContent")))
                || matches!(
                    capabilities.first().and_then(Value::as_str),
                    Some("embeddings" | "jina-rerank")
                )
            {
                return None;
            }
            if !seen.insert(id) {
                return None;
            }
            let label = entry
                .get("displayName")
                .or_else(|| entry.get("display_name"))
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or(id);
            Some(Model {
                id: id.to_string(),
                label: label.to_string(),
                advertised_protocols: endpoint_types.map(|_| {
                    capabilities
                        .iter()
                        .filter_map(Value::as_str)
                        .filter_map(advertised_protocol)
                        .collect()
                }),
            })
        })
        .collect()
}

pub(crate) fn match_model(
    app: &AppType,
    platform: &str,
    protocol: Protocol,
    model: &Model,
) -> bool {
    use Protocol::*;
    if app == &AppType::ClaudeDesktop
        && protocol == Messages
        && !crate::claude_desktop_config::is_claude_safe_model_id(&model.id)
    {
        return false;
    }
    if let Some(protocols) = &model.advertised_protocols {
        return protocols.contains(&protocol);
    }
    if platform != "composite" {
        return true;
    }

    // The Composite gateway's model catalog has no protocol metadata for some
    // entries; only well-known detected families can be projected in that case.
    let id = model.id.to_ascii_lowercase();
    let family = id.rsplit('/').next().unwrap_or(&id);
    if family.starts_with("gemini-") {
        return matches!(protocol, Gemini | Chat | Responses);
    }
    if family.starts_with("claude-") {
        return matches!(protocol, Messages | Chat | Responses);
    }
    if family.starts_with("grok-") || family.starts_with("deepseek-") || family.starts_with("kimi-")
    {
        return matches!(protocol, Messages | Chat | Responses);
    }
    (family.starts_with("gpt-")
        || family.starts_with("o1")
        || family.starts_with("o3")
        || family.starts_with("o4"))
        && matches!(protocol, Chat | Responses)
}

#[cfg(test)]
#[path = "compatibility_tests.rs"]
mod tests;
