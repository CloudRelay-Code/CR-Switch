//! Local sign-in responses must work after the one-shot listener shuts down.
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};

pub(crate) enum LoginProvider {
    CloudRelay,
    Codex,
}

pub(crate) enum CallbackPage {
    Received,
    Cancelled,
    Invalid,
    Ended,
    Duplicate,
}

impl CallbackPage {
    pub(crate) fn response(self, provider: LoginProvider) -> Response {
        let (brand, app) = match provider {
            LoginProvider::CloudRelay => ("CloudRelay", "CR-Switch"),
            LoginProvider::Codex => ("CR-Switch", "Codex"),
        };
        // The app still needs to exchange the code. Only acknowledge receipt here.
        let (status, label, title, hint, title_en, hint_en) = match self {
            Self::Received => (
                StatusCode::OK,
                "OK",
                "已收到授权",
                "可以关闭此页，返回 CR-Switch 完成登录。",
                "Authorization received",
                "You can close this tab and return to CR-Switch to finish signing in.",
            ),
            Self::Cancelled => (
                StatusCode::OK,
                "CANCEL",
                "授权已取消",
                "如需登录，请返回 CR-Switch 重新授权。",
                "Authorization cancelled",
                "To sign in, return to CR-Switch and try again.",
            ),
            Self::Invalid => (
                StatusCode::BAD_REQUEST,
                "400",
                "登录链接无效",
                "请返回 CR-Switch 重新登录。",
                "Invalid sign-in link",
                "Return to CR-Switch and start a new sign-in.",
            ),
            Self::Ended => (
                StatusCode::GONE,
                "410",
                "本次登录已结束",
                "请返回 CR-Switch 查看登录状态。如未登录，请重试。",
                "Sign-in session ended",
                "Return to CR-Switch and try again if you’re still signed out.",
            ),
            Self::Duplicate => (
                StatusCode::CONFLICT,
                "409",
                "已收到授权结果",
                "无需重复授权，请返回 CR-Switch 查看登录状态。",
                "Response already received",
                "Return to CR-Switch to check your sign-in status.",
            ),
        };
        // Use a fresh CSP nonce, unrelated to the login state. Never echo the query.
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        let policy = format!(
            "default-src 'none'; img-src data:; style-src 'nonce-{nonce}'; \
             script-src 'nonce-{nonce}'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
        );
        let html = include_str!("browser_callback.html")
            .replace("{{nonce}}", &nonce)
            .replace("{{brand}}", brand)
            .replace("{{app}}", app)
            .replace("{{label}}", label)
            .replace("{{title}}", title)
            .replace("{{hint}}", hint)
            .replace("{{title_en}}", title_en)
            .replace("{{hint_en}}", hint_en);
        (
            status,
            [
                (header::CACHE_CONTROL, "no-store"),
                (header::REFERRER_POLICY, "no-referrer"),
                (header::CONTENT_SECURITY_POLICY, policy.as_str()),
            ],
            Html(html),
        )
            .into_response()
    }
}
