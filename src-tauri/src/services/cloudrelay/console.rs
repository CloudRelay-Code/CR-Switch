//! Fixed list of user-facing operations shared by password and desktop OAuth sessions.
//! The webview never supplies a host, auth header, or API secret.
use reqwest::Method;
use serde_json::Value;

use super::{CloudRelayError as Error, CloudRelayService, LoginKind};

fn positive_id(id: &str) -> bool {
    id.parse::<i64>()
        .is_ok_and(|n| n > 0 && n.to_string() == id)
}

fn operation(method: &str, path: &str) -> Result<Method, Error> {
    let parts = path.split('/').collect::<Vec<_>>();
    match (method, path) {
        (
            "GET",
            "/user/profile"
            | "/user/aff"
            | "/groups/available"
            | "/groups/rates"
            | "/channels/available"
            | "/channel-monitors/group-availability"
            | "/channel-monitors/group-status"
            | "/model-radar"
            | "/usage"
            | "/usage/errors"
            | "/usage/dashboard/stats"
            | "/usage/dashboard/trend"
            | "/usage/dashboard/models"
            | "/announcements"
            | "/redeem/history"
            | "/payment/checkout-info"
            | "/payment/orders/my"
            | "/support/summary"
            | "/support/tickets",
        ) => Ok(Method::GET),
        (
            "POST",
            "/keys"
            | "/usage/dashboard/api-keys-usage"
            | "/redeem"
            | "/payment/orders"
            | "/payment/orders/verify"
            | "/support/tickets"
            | "/user/aff/transfer",
        ) => Ok(Method::POST),
        _ => match (method, parts.as_slice()) {
            (
                "GET",
                ["", "keys", id]
                | ["", "usage", "errors", id]
                | ["", "support", "tickets", id]
                | ["", "payment", "orders", id],
            ) if positive_id(id) => Ok(Method::GET),
            ("PUT", ["", "keys", id]) if positive_id(id) => Ok(Method::PUT),
            (
                "POST",
                ["", "announcements", id, "read"]
                | ["", "support", "tickets", id, "messages" | "close"],
            ) if positive_id(id) => Ok(Method::POST),
            _ => Err(Error::UntrustedEndpoint),
        },
    }
}

fn strip_credentials(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|field, _| {
                !matches!(
                    field.as_str(),
                    "key"
                        | "api_keys"
                        | "access_token"
                        | "refresh_token"
                        | "password"
                        | "temp_token"
                )
            });
            if map.get("api_key").is_some_and(Value::is_string) {
                map.remove("api_key");
            }
            map.values_mut().for_each(strip_credentials);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_credentials),
        _ => (),
    }
}

impl CloudRelayService {
    pub(crate) async fn console_request(
        &self,
        generation: u64,
        account_id: &str,
        method: &str,
        path: &str,
        data: &Value,
    ) -> Result<Value, Error> {
        let verb = operation(method, path)?;
        if !data.is_object() {
            return Err(Error::InvalidResponse);
        }
        let (revision, kind, endpoint) = {
            let state = self.state();
            let session = state.session.as_ref().ok_or(Error::StaleSession)?;
            if state.generation != generation || session.account.id != account_id {
                return Err(Error::StaleSession);
            }
            // The detailed 24h snapshot belongs to the user API only.
            // Desktop OAuth grants cover the compact availability endpoint.
            if path == "/channel-monitors/group-status" {
                if session.kind != LoginKind::Password {
                    return Err(Error::PermissionDenied);
                }
                if data != &serde_json::json!({"range": "24h"}) {
                    return Err(Error::InvalidResponse);
                }
            }
            let endpoint = match session.kind {
                LoginKind::Password if session.can_use_console => format!("/api/v1{path}"),
                LoginKind::Browser if session.can_use_console => {
                    format!("/api/v1/desktop/console{path}")
                }
                // Existing group editors can only request this one group-scoped,
                // read-only snapshot. Never send their grants to console endpoints.
                LoginKind::Browser
                    if session.can_change_group
                        && verb == Method::GET
                        && path == "/channel-monitors/group-availability"
                        && data.as_object().is_some_and(|params| params.is_empty()) =>
                {
                    super::api::DESKTOP_AVAILABILITY.to_owned()
                }
                _ => return Err(Error::PermissionDenied),
            };
            (state.revision, session.kind, endpoint)
        };
        let mut response = self
            .authorized(revision, kind, |access| {
                let verb = verb.clone();
                let endpoint = &endpoint;
                async move {
                    self.api
                        .console_call(endpoint, verb, data, Some(&access))
                        .await
                }
            })
            .await?;
        if self.state().revision != revision {
            return Err(Error::StaleSession);
        }
        strip_credentials(&mut response);
        Ok(response)
    }

    pub(crate) async fn public_request(
        &self,
        method: &str,
        path: &str,
        data: &Value,
    ) -> Result<Value, Error> {
        let verb = match (method, path) {
            ("GET", "/settings/public") => Method::GET,
            ("POST", "/auth/send-verify-code") => Method::POST,
            _ => return Err(Error::UntrustedEndpoint),
        };
        self.api
            .console_call(&format!("/api/v1{path}"), verb, data, None)
            .await
    }

    pub(super) async fn register(&self, data: &Value) -> Result<u64, Error> {
        self.restore().await;
        if !self.state().capabilities.password {
            return Err(Error::PasswordUnavailable);
        }
        let revision = self.begin_login()?;
        let reply = self
            .api
            .register(data)
            .await
            .map_err(|e| self.login_failed(revision, e))?;
        self.finish_password_response(revision, reply).await?;
        // Bind post-registration work to this exact login, even if the account changes.
        Ok(revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_explicit_console_operations_are_accepted() {
        assert_eq!(operation("GET", "/payment/orders/20"), Ok(Method::GET));
        assert_eq!(
            operation("POST", "/support/tickets/5/messages"),
            Ok(Method::POST)
        );
        assert_eq!(operation("PUT", "/keys/9"), Ok(Method::PUT));
        assert_eq!(
            operation("GET", "/channel-monitors/group-status"),
            Ok(Method::GET)
        );
        assert!(operation("POST", "/channel-monitors/group-status").is_err());
        for path in [
            "/keys/0",
            "/keys/1?x=y",
            "/keys/+2",
            "/keys/../auth",
            "/admin/users",
            "//example.org",
            "/user/password",
        ] {
            assert!(operation("GET", path).is_err());
        }
        assert!(operation("POST", "/payment/orders/20").is_err());
        assert!(operation("DELETE", "/keys/9").is_err());
    }

    #[test]
    fn account_records_never_expose_api_credentials() {
        let mut rows = json!({"items":[{"api_key":{"key":"secret","id":42}}, {"key":"secret"}, {"api_key":"secret"}]});
        strip_credentials(&mut rows);
        assert_eq!(rows, json!({"items":[{"api_key":{"id":42}}, {}, {}]}));
    }
}
