use std::time::Duration;

use reqwest::{Client, RequestBuilder, StatusCode};
use serde::{de::DeserializeOwned, Deserialize};
use url::Url;

use super::catalog::{CloudRelayAccount, KeyPage, WireAvailableGroup};
use super::{CloudRelayError, LoginKind};

pub(super) const SITE: &str = "https://vpsairobot.com";
pub(super) const CLIENT_ID: &str = "cr-switch-desktop";
pub(super) const SCOPE: &str = "keys:export";
const GROUP_SCOPE: &str = "keys:export keys:group";
const CONSOLE_SCOPE: &str = "keys:export keys:group console:manage";
pub(super) const CALLBACK_PATH: &str = "/oauth/cloudrelay/callback";
const RESOURCE_PATH: &str = "/api/v1/desktop/keys";
pub(super) const DESKTOP_AVAILABILITY: &str = "/api/v1/desktop/groups/availability";
const TOKEN_PATH: &str = "/api/v1/desktop/oauth/token";
const REVOKE_PATH: &str = "/api/v1/desktop/oauth/revoke";
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

pub(super) struct CloudRelayApi {
    client: Client,
    origin: Url,
}

#[derive(Clone)]
pub(super) struct PublicCapabilities {
    pub(super) password: bool,
    pub(super) browser: bool,
    pub(super) browser_group_edit: bool,
    pub(super) browser_console: bool,
    pub(super) model_base_url: Option<String>,
}

impl Default for PublicCapabilities {
    fn default() -> Self {
        Self {
            password: true,
            browser: false,
            browser_group_edit: false,
            browser_console: false,
            model_base_url: None,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PublicSettings {
    api_base_url: String,
    desktop_keys_export_enabled: bool,
    desktop_key_group_edit_enabled: bool,
    desktop_console_enabled: bool,
    turnstile_enabled: bool,
    tencent_captcha_enabled: bool,
    aliyun_captcha_enabled: bool,
}

#[derive(Deserialize)]
struct Envelope<T> {
    code: i32,
    data: Option<T>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct PasswordResponse {
    pub(super) requires_2fa: bool,
    pub(super) temp_token: String,
    pub(super) user: Option<CloudRelayAccount>,
    #[serde(flatten)]
    pub(super) tokens: Tokens,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Tokens {
    pub(super) access_token: String,
    pub(super) refresh_token: Option<String>,
    pub(super) expires_in: Option<u64>,
    scope: Option<String>,
    token_type: Option<String>,
}

impl Tokens {
    pub(super) fn can_change_group(&self, kind: LoginKind) -> bool {
        self.can_use_console(kind) || self.scope.as_deref() == Some(GROUP_SCOPE)
    }

    pub(super) fn can_use_console(&self, kind: LoginKind) -> bool {
        kind == LoginKind::Password || self.scope.as_deref() == Some(CONSOLE_SCOPE)
    }

    fn validate(mut self, kind: LoginKind, rotating: bool) -> Result<Self, CloudRelayError> {
        if self.access_token.is_empty() {
            return Err(CloudRelayError::InvalidResponse);
        }
        self.refresh_token = self.refresh_token.filter(|value| !value.is_empty());
        if (rotating || kind == LoginKind::Browser) && self.refresh_token.is_none() {
            return Err(CloudRelayError::InvalidResponse);
        }
        if kind == LoginKind::Browser
            && (!matches!(
                self.scope.as_deref(),
                Some(SCOPE | GROUP_SCOPE | CONSOLE_SCOPE)
            ) || self
                .expires_in
                .is_none_or(|seconds| seconds == 0 || seconds > 600)
                || self
                    .token_type
                    .as_deref()
                    .is_none_or(|kind| !kind.eq_ignore_ascii_case("bearer")))
        {
            return Err(CloudRelayError::InvalidResponse);
        }
        Ok(self)
    }

    pub(super) fn validate_password(self) -> Result<Self, CloudRelayError> {
        self.validate(LoginKind::Password, false)
    }
}

#[derive(Clone, Copy)]
enum RequestKind {
    General,
    Login,
    Totp,
    Refresh,
    Authorized,
}

impl CloudRelayApi {
    pub(super) fn production() -> Self {
        #[cfg(all(feature = "test-hooks", debug_assertions))]
        if let Some(origin) = option_env!("CR_SWITCH_CLOUDRELAY_TEST_ORIGIN") {
            return Self::new(origin, false).expect("invalid CloudRelay testing site");
        }
        Self::new(SITE, false).expect("the CloudRelay account site is valid")
    }

    pub(super) fn new(origin: &str, test_loopback: bool) -> Result<Self, CloudRelayError> {
        let origin = Url::parse(origin).map_err(|_| CloudRelayError::UntrustedEndpoint)?;
        let allowed_scheme = origin.scheme() == "https"
            || (test_loopback
                && origin.scheme() == "http"
                && origin.host_str() == Some("127.0.0.1"));
        if !allowed_scheme
            || origin.host_str().is_none()
            || origin.path() != "/"
            || has_sensitive_components(&origin)
        {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| CloudRelayError::Network)?;
        Ok(Self { client, origin })
    }

    pub(super) fn origin(&self) -> &str {
        self.origin.as_str().trim_end_matches('/')
    }

    fn endpoint(&self, path: &str) -> Url {
        self.origin
            .join(path)
            .expect("constant CloudRelay API path")
    }

    pub(super) fn resource(&self) -> Url {
        self.endpoint(RESOURCE_PATH)
    }

    pub(super) fn browser_url(
        &self,
        redirect_uri: &str,
        state: &str,
        challenge: &str,
        capabilities: &PublicCapabilities,
    ) -> Url {
        let mut url = self.endpoint("/oauth/desktop/authorize");
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", CLIENT_ID)
            .append_pair(
                "scope",
                if capabilities.browser_console {
                    CONSOLE_SCOPE
                } else if capabilities.browser_group_edit {
                    GROUP_SCOPE
                } else {
                    SCOPE
                },
            )
            .append_pair("resource", self.resource().as_str())
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256");
        url
    }

    pub(super) fn model_base_url(&self, value: &str) -> Result<String, CloudRelayError> {
        if value.trim().is_empty() {
            return Ok(self.origin().to_owned());
        }
        let url = Url::parse(value).map_err(|_| CloudRelayError::UntrustedEndpoint)?;
        if url.origin() != self.origin.origin() || has_sensitive_components(&url) {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        Ok(url.as_str().trim_end_matches('/').to_owned())
    }

    pub(super) async fn fetch_model_catalog(
        &self,
        base: &str,
        path: &str,
        key: &str,
    ) -> Result<serde_json::Value, CloudRelayError> {
        if !matches!(
            path,
            "/v1/models"
                | "/v1beta/models"
                | "/antigravity/v1/models"
                | "/antigravity/v1beta/models"
        ) || base.is_empty()
            || self.model_base_url(base)?.as_str() != base
        {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        let url =
            Url::parse(&format!("{base}{path}")).map_err(|_| CloudRelayError::UntrustedEndpoint)?;
        let request = if path.ends_with("/v1beta/models") {
            self.client.get(url).header("x-goog-api-key", key)
        } else {
            self.client.get(url).bearer_auth(key)
        };
        self.json(
            request.header("X-CR-Switch-Catalog", "1"),
            RequestKind::Authorized,
        )
        .await
    }

    pub(super) async fn capabilities(&self) -> Result<PublicCapabilities, CloudRelayError> {
        let settings: PublicSettings = self
            .rest(
                self.client.get(self.endpoint("/api/v1/settings/public")),
                RequestKind::General,
            )
            .await?;
        Ok(PublicCapabilities {
            password: !settings.turnstile_enabled
                && !settings.tencent_captcha_enabled
                && !settings.aliyun_captcha_enabled,
            browser: settings.desktop_keys_export_enabled,
            browser_group_edit: settings.desktop_key_group_edit_enabled,
            browser_console: settings.desktop_console_enabled
                && settings.desktop_key_group_edit_enabled
                && settings.desktop_keys_export_enabled,
            model_base_url: self.model_base_url(&settings.api_base_url).ok(),
        })
    }

    pub(super) async fn login(
        &self,
        email: &str,
        password: &str,
    ) -> Result<PasswordResponse, CloudRelayError> {
        self.rest(
            self.client
                .post(self.endpoint("/api/v1/auth/login"))
                .json(&serde_json::json!({"email": email, "password": password})),
            RequestKind::Login,
        )
        .await
    }

    pub(super) async fn totp(
        &self,
        temp_token: &str,
        totp_code: &str,
    ) -> Result<PasswordResponse, CloudRelayError> {
        self.rest(
            self.client
                .post(self.endpoint("/api/v1/auth/login/2fa"))
                .json(&serde_json::json!({"temp_token": temp_token, "totp_code": totp_code})),
            RequestKind::Totp,
        )
        .await
    }

    pub(super) async fn profile(&self, access: &str) -> Result<CloudRelayAccount, CloudRelayError> {
        self.rest(
            self.client
                .get(self.endpoint("/api/v1/auth/me"))
                .bearer_auth(access),
            RequestKind::Authorized,
        )
        .await
    }

    pub(super) async fn exchange(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<Tokens, CloudRelayError> {
        let resource = self.resource();
        let tokens: Tokens = self
            .json(
                self.client.post(self.endpoint(TOKEN_PATH)).form(&[
                    ("grant_type", "authorization_code"),
                    ("client_id", CLIENT_ID),
                    ("code", code),
                    ("code_verifier", verifier),
                    ("redirect_uri", redirect_uri),
                    ("resource", resource.as_str()),
                ]),
                RequestKind::General,
            )
            .await?;
        tokens.validate(LoginKind::Browser, false)
    }

    pub(super) async fn refresh(
        &self,
        kind: LoginKind,
        refresh_token: &str,
    ) -> Result<Tokens, CloudRelayError> {
        let tokens: Tokens = match kind {
            LoginKind::Password => {
                self.rest(
                    self.client
                        .post(self.endpoint("/api/v1/auth/refresh"))
                        .json(&serde_json::json!({"refresh_token": refresh_token})),
                    RequestKind::Refresh,
                )
                .await?
            }
            LoginKind::Browser => {
                self.json(
                    self.client.post(self.endpoint(TOKEN_PATH)).form(&[
                        ("grant_type", "refresh_token"),
                        ("client_id", CLIENT_ID),
                        ("refresh_token", refresh_token),
                        ("resource", self.resource().as_str()),
                    ]),
                    RequestKind::Refresh,
                )
                .await?
            }
        };
        tokens
            .validate(kind, true)
            .map_err(|_| CloudRelayError::RefreshUncertain)
    }

    pub(super) async fn revoke(
        &self,
        kind: LoginKind,
        refresh_token: &str,
    ) -> Result<(), CloudRelayError> {
        let request = match kind {
            LoginKind::Password => self
                .client
                .post(self.endpoint("/api/v1/auth/logout"))
                .json(&serde_json::json!({"refresh_token": refresh_token})),
            LoginKind::Browser => self.client.post(self.endpoint(REVOKE_PATH)).form(&[
                ("client_id", CLIENT_ID),
                ("token", refresh_token),
                ("resource", self.resource().as_str()),
            ]),
        };
        self.send(request, RequestKind::General).await?;
        Ok(())
    }

    pub(super) async fn list(
        &self,
        kind: LoginKind,
        access: &str,
        page: usize,
    ) -> Result<KeyPage, CloudRelayError> {
        let endpoint = match kind {
            LoginKind::Password => self.endpoint("/api/v1/keys"),
            LoginKind::Browser => self.resource(),
        };
        self.rest(
            self.client.get(endpoint).bearer_auth(access).query(&[
                ("page", page.to_string()),
                ("page_size", "100".into()),
                ("sort_by", "id".into()),
                ("sort_order", "asc".into()),
            ]),
            RequestKind::Authorized,
        )
        .await
    }

    pub(super) async fn list_groups(
        &self,
        kind: LoginKind,
        access: &str,
    ) -> Result<Vec<WireAvailableGroup>, CloudRelayError> {
        let path = match kind {
            LoginKind::Password => "/api/v1/groups/available",
            LoginKind::Browser => "/api/v1/desktop/groups/available",
        };
        self.rest(
            self.client.get(self.endpoint(path)).bearer_auth(access),
            RequestKind::Authorized,
        )
        .await
    }

    pub(super) async fn set_group(
        &self,
        kind: LoginKind,
        access: &str,
        key_id: i64,
        group_id: i64,
    ) -> Result<(), CloudRelayError> {
        let path = match kind {
            LoginKind::Password => format!("/api/v1/keys/{key_id}"),
            LoginKind::Browser => format!("/api/v1/desktop/keys/{key_id}/group"),
        };
        let _: serde::de::IgnoredAny = self
            .rest(
                self.client
                    .put(self.endpoint(&path))
                    .bearer_auth(access)
                    .json(&serde_json::json!({"group_id": group_id})),
                RequestKind::Authorized,
            )
            .await?;
        Ok(())
    }

    pub(super) async fn console_call(
        &self,
        path: &str,
        method: reqwest::Method,
        data: &serde_json::Value,
        access: Option<&str>,
    ) -> Result<serde_json::Value, CloudRelayError> {
        let url = self.endpoint(path);
        let mut request = if method == reqwest::Method::GET {
            self.client.get(url).query(data)
        } else {
            self.client.request(method, url).json(data)
        };
        let kind = if let Some(token) = access {
            request = request.bearer_auth(token);
            RequestKind::Authorized
        } else {
            RequestKind::General
        };
        // Some write endpoints intentionally return null data.
        #[derive(Deserialize)]
        struct Outcome {
            code: i64,
            #[serde(default)]
            data: serde_json::Value,
        }
        let result: Outcome = self.json(request, kind).await?;
        if result.code != 0 {
            return Err(CloudRelayError::InvalidResponse);
        }
        Ok(result.data)
    }

    pub(super) async fn register(
        &self,
        data: &serde_json::Value,
    ) -> Result<PasswordResponse, CloudRelayError> {
        self.rest(
            self.client
                .post(self.endpoint("/api/v1/auth/register"))
                .json(data),
            RequestKind::General,
        )
        .await
    }

    async fn send(
        &self,
        request: RequestBuilder,
        kind: RequestKind,
    ) -> Result<reqwest::Response, CloudRelayError> {
        let response = request.send().await.map_err(|error| {
            if matches!(kind, RequestKind::Refresh) && !error.is_connect() {
                CloudRelayError::RefreshUncertain
            } else {
                CloudRelayError::Network
            }
        })?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            return Err(CloudRelayError::RateLimited);
        }
        let error = match (kind, status) {
            (RequestKind::Login, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) => {
                CloudRelayError::InvalidCredentials
            }
            (RequestKind::Totp, StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED) => {
                CloudRelayError::InvalidTotp
            }
            (
                RequestKind::Refresh,
                StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN,
            ) => CloudRelayError::SessionExpired,
            (RequestKind::Authorized, StatusCode::NOT_FOUND)
                if response.url().path() == DESKTOP_AVAILABILITY =>
            {
                CloudRelayError::GroupAvailabilityUnavailable
            }
            (RequestKind::Authorized, StatusCode::UNAUTHORIZED) => CloudRelayError::SessionExpired,
            (RequestKind::Authorized, StatusCode::FORBIDDEN) => CloudRelayError::PermissionDenied,
            (RequestKind::Refresh, _) => CloudRelayError::RefreshUncertain,
            (_, status) if status.is_server_error() => CloudRelayError::Network,
            _ => CloudRelayError::InvalidResponse,
        };
        Err(error)
    }

    async fn json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        kind: RequestKind,
    ) -> Result<T, CloudRelayError> {
        let mut response = self.send(request, kind).await?;
        let invalid = if matches!(kind, RequestKind::Refresh) {
            CloudRelayError::RefreshUncertain
        } else {
            CloudRelayError::InvalidResponse
        };
        if response
            .content_length()
            .is_some_and(|size| size > MAX_BODY_BYTES as u64)
        {
            return Err(invalid);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            if matches!(kind, RequestKind::Refresh) {
                CloudRelayError::RefreshUncertain
            } else {
                CloudRelayError::Network
            }
        })? {
            if chunk.len() > MAX_BODY_BYTES - bytes.len() {
                return Err(invalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| invalid)
    }

    async fn rest<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        kind: RequestKind,
    ) -> Result<T, CloudRelayError> {
        let envelope: Envelope<T> = self.json(request, kind).await?;
        match (envelope.code, envelope.data) {
            (0, Some(value)) => Ok(value),
            (_, _) => Err(match kind {
                RequestKind::Refresh => CloudRelayError::RefreshUncertain,
                RequestKind::Login => CloudRelayError::InvalidCredentials,
                RequestKind::Totp => CloudRelayError::InvalidTotp,
                _ => CloudRelayError::InvalidResponse,
            }),
        }
    }
}

fn has_sensitive_components(url: &Url) -> bool {
    !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
}
