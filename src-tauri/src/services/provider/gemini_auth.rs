//! Gemini authentication type detection
//!
//! Detects whether a Gemini provider uses PackyCode API Key, Google OAuth, or generic API Key.

use crate::provider::Provider;

/// Gemini authentication type enumeration
///
/// Used to optimize performance by avoiding repeated provider type detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GeminiAuthType {
    /// PackyCode provider (uses API Key)
    Packycode,
    /// Google Official (uses OAuth)
    GoogleOfficial,
    /// Generic Gemini provider (uses API Key)
    Generic,
}

// PackyCode keyword constants
const PACKYCODE_KEYWORDS: [&str; 3] = ["packycode", "packyapi", "packy"];

/// Detect Gemini provider authentication type
///
/// One-time detection to avoid repeated calls to `is_packycode_gemini` and `is_google_official_gemini`.
///
/// # Returns
///
/// - `GeminiAuthType::GoogleOfficial`: Google official, uses OAuth
/// - `GeminiAuthType::Packycode`: PackyCode provider, uses API Key
/// - `GeminiAuthType::Generic`: Other generic providers, uses API Key
pub(crate) fn detect_gemini_auth_type(provider: &Provider) -> GeminiAuthType {
    match provider.auth_kind() {
        Some("google_official") => return GeminiAuthType::GoogleOfficial,
        Some("packycode") => return GeminiAuthType::Packycode,
        _ if provider.has_official_category() => return GeminiAuthType::GoogleOfficial,
        _ => {}
    }

    // Priority 2: Check Google Official (name matching)
    let name_lower = provider.name.to_ascii_lowercase();
    if name_lower == "google" || name_lower.starts_with("google ") {
        return GeminiAuthType::GoogleOfficial;
    }

    // Priority 3: Check PackyCode keywords
    if contains_packycode_keyword(&provider.name) {
        return GeminiAuthType::Packycode;
    }

    if let Some(site) = provider.website_url.as_deref() {
        if contains_packycode_keyword(site) {
            return GeminiAuthType::Packycode;
        }
    }

    if let Some(base_url) = provider
        .settings_config
        .pointer("/env/GOOGLE_GEMINI_BASE_URL")
        .and_then(|v| v.as_str())
    {
        if contains_packycode_keyword(base_url) {
            return GeminiAuthType::Packycode;
        }
    }

    GeminiAuthType::Generic
}

/// Check if string contains PackyCode related keywords (case-insensitive)
///
/// Keyword list: ["packycode", "packyapi", "packy"]
fn contains_packycode_keyword(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    PACKYCODE_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
}

/// Detect if provider is Google Official Gemini (uses OAuth authentication)
///
/// Google Official Gemini uses OAuth personal authentication, no API Key needed.
///
/// This is a convenience wrapper around `detect_gemini_auth_type`.
pub(crate) fn is_google_official_gemini(provider: &Provider) -> bool {
    detect_gemini_auth_type(provider) == GeminiAuthType::GoogleOfficial
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gemini_auth_kind_wins_over_name_and_legacy_metadata() {
        let mut row = Provider::with_id("relay".into(), "Google alias".into(), json!({}), None);
        row.meta = Some(
            serde_json::from_value(json!({
                "authKind":"packycode", "partnerPromotionKey":"google-official"
            }))
            .unwrap(),
        );
        row.category = Some("official".into());
        assert_eq!(detect_gemini_auth_type(&row), GeminiAuthType::Packycode);
        assert!(!super::super::gemini_direct::is_official(&row));
        row.category = None;
        row.name = "Renamed".into();
        row.meta = Some(serde_json::from_value(json!({"authKind":"google_official"})).unwrap());
        assert_eq!(
            detect_gemini_auth_type(&row),
            GeminiAuthType::GoogleOfficial
        );
        row.meta = None;
        assert_eq!(detect_gemini_auth_type(&row), GeminiAuthType::Generic);
        row.id = "gemini-official".into();
        row.category = Some("official".into());
        assert_eq!(
            detect_gemini_auth_type(&row),
            GeminiAuthType::GoogleOfficial
        );
    }
}
