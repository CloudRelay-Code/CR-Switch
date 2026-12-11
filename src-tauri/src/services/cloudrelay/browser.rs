use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{OriginalUri, State as AxumState};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use url::Url;

use crate::sync_utils::MutexExt;

use super::api::CALLBACK_PATH;
use super::{CloudRelayError, CloudRelayPhase, CloudRelayService, LoginKind};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);
type CallbackResult = Result<String, CloudRelayError>;

pub(crate) struct BrowserFlow {
    pub(crate) url: Url,
    pub(crate) revision: u64,
    redirect_uri: String,
    verifier: String,
    cancel: watch::Receiver<bool>,
    result: oneshot::Receiver<CallbackResult>,
    listener: CallbackListener,
}

// Closing the last owner also closes a listener whose caller failed to open
// the browser (or whose task was cancelled).
struct CallbackListener {
    shutdown: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for CallbackListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl CallbackListener {
    async fn finish(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), &mut self.task).await;
    }
}

#[derive(Clone)]
struct CallbackState {
    host: String,
    nonce: String,
    result: Arc<Mutex<Option<oneshot::Sender<CallbackResult>>>>,
}

fn random_string() -> Result<String, CloudRelayError> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| CloudRelayError::BrowserUnavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(random))
}

fn callback_result(query: &str, nonce: &str) -> Option<CallbackResult> {
    if query.len() > 2048 {
        return None;
    }
    let mut state = None;
    let mut code = None;
    let mut denied = false;
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "state" if state.is_none() => state = Some(value),
            "code"
                if code.is_none()
                    && !denied
                    && (1..=256).contains(&value.len())
                    && value
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte)) =>
            {
                code = Some(value)
            }
            "error" if code.is_none() && !denied && value == "access_denied" => denied = true,
            _ => return None,
        }
    }
    if state.as_deref() != Some(nonce) {
        return None;
    }
    if denied {
        Some(Err(CloudRelayError::BrowserDenied))
    } else {
        code.map(|value| Ok(value.into_owned()))
    }
}

async fn callback(
    AxumState(state): AxumState<CallbackState>,
    method: Method,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok());
    let result =
        (method == Method::GET && uri.path() == CALLBACK_PATH && host == Some(state.host.as_str()))
            .then(|| callback_result(uri.query()?, &state.nonce))
            .flatten();
    let (status, message) = match result {
        None => (
            StatusCode::BAD_REQUEST,
            "This CloudRelay sign-in callback is invalid.",
        ),
        Some(result) => {
            let mut sender = state.result.lock_recover();
            if let Some(sender) = sender.take() {
                let message = if result.is_ok() {
                    "Authorization received. Return to CR-Switch to finish signing in."
                } else {
                    "Authorization cancelled. Return to CR-Switch."
                };
                let _ = sender.send(result);
                (StatusCode::OK, message)
            } else {
                (
                    StatusCode::GONE,
                    "This CloudRelay sign-in attempt has already ended.",
                )
            }
        }
    };
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        message,
    )
        .into_response()
}

impl CloudRelayService {
    pub(crate) async fn prepare_browser(&self) -> Result<BrowserFlow, CloudRelayError> {
        self.restore().await;
        let revision = self.begin_login()?;
        if !self.state().capabilities.browser {
            let caps = self
                .api
                .capabilities()
                .await
                .map_err(|error| self.login_failed(revision, error))?;
            let mut state = self.state();
            if state.revision != revision {
                return Err(CloudRelayError::StaleSession);
            }
            state.capabilities = caps;
            state.capabilities_known = true;
            if !state.capabilities.browser {
                return Err(CloudRelayError::BrowserUnavailable);
            }
        }
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| CloudRelayError::BrowserUnavailable)?;
        let host = listener
            .local_addr()
            .map_err(|_| CloudRelayError::BrowserUnavailable)?
            .to_string();
        let redirect_uri = format!("http://{host}{CALLBACK_PATH}");
        let nonce = random_string()?;
        let verifier = random_string()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let url = self.api.browser_url(
            &redirect_uri,
            &nonce,
            &challenge,
            self.state().capabilities.browser_group_edit,
        );
        let (sender, result) = oneshot::channel();
        let (cancel_sender, cancel) = watch::channel(false);
        {
            let mut state = self.state();
            if state.revision != revision {
                return Err(CloudRelayError::StaleSession);
            }
            state.browser_cancel = Some(cancel_sender);
            state.phase = CloudRelayPhase::BrowserPending;
        }
        let router = Router::new()
            .route(CALLBACK_PATH, get(callback))
            .with_state(CallbackState {
                host,
                nonce,
                result: Arc::new(Mutex::new(Some(sender))),
            });
        let (shutdown, stopping) = oneshot::channel();
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    let _ = stopping.await;
                })
                .await;
        });
        Ok(BrowserFlow {
            url,
            revision,
            redirect_uri,
            verifier,
            cancel,
            result,
            listener: CallbackListener {
                shutdown: Some(shutdown),
                task,
            },
        })
    }

    pub(crate) async fn complete_browser(
        &self,
        mut flow: BrowserFlow,
    ) -> Result<(), CloudRelayError> {
        let callback = tokio::select! {
            biased;
            _ = flow.cancel.changed() => Err(CloudRelayError::StaleSession),
            result = tokio::time::timeout(CALLBACK_TIMEOUT, &mut flow.result) => {
                match result {
                    Ok(Ok(value)) => value,
                    Ok(Err(_)) => Err(CloudRelayError::BrowserUnavailable),
                    Err(_) => Err(CloudRelayError::BrowserTimedOut),
                }
            },
        };
        flow.listener.finish().await;
        let code = callback.map_err(|error| self.login_failed(flow.revision, error))?;
        let tokens = self
            .api
            .exchange(&code, &flow.verifier, &flow.redirect_uri)
            .await
            .map_err(|error| self.login_failed(flow.revision, error))?;
        let account = match self
            .api
            .list(LoginKind::Browser, &tokens.access_token, 1)
            .await
            .and_then(|page| page.account.ok_or(CloudRelayError::InvalidResponse))
        {
            Ok(account) => account,
            Err(error) => {
                self.revoke_tokens(LoginKind::Browser, &tokens).await;
                return Err(self.login_failed(flow.revision, error));
            }
        };
        self.finish_login(flow.revision, LoginKind::Browser, account, tokens)
            .await
    }

    pub(crate) fn browser_open_failed(&self, revision: u64) {
        self.login_failed(revision, CloudRelayError::BrowserUnavailable);
    }
}
