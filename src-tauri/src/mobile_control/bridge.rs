use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use axum::extract::{rejection::JsonRejection, DefaultBodyLimit, Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;
use tauri::{AppHandle, Emitter, Manager};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::{AppState, AppType, ProviderService};

#[derive(Clone)]
struct Bearer {
    token: String,
    enabled: Arc<AtomicBool>,
}

async fn authenticate(
    State(auth): State<Bearer>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let mut headers = request.headers().get_all(header::AUTHORIZATION).iter();
    let token = headers
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| token.as_bytes());
    if headers.next().is_some()
        || !auth.enabled.load(Ordering::Acquire)
        || !token.is_some_and(|token| bool::from(token.ct_eq(auth.token.as_bytes())))
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    // Axum's GET routing also serves HEAD. The mobile protocol has two exact operations.
    let expected = match request.uri().path() {
        "/cr-switch/status" => Method::GET,
        "/cr-switch/providers/activate" => Method::POST,
        _ => return Err(StatusCode::NOT_FOUND),
    };
    if request.method() != expected {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    request.extensions_mut().insert(auth.enabled);
    Ok(next.run(request).await)
}

#[derive(Serialize)]
struct ProviderSummary {
    id: String,
    name: String,
}

#[derive(Serialize)]
struct AppSummary {
    id: String,
    current_provider_id: Option<String>,
    providers: Vec<ProviderSummary>,
}

#[derive(Serialize)]
struct SwitchStatus {
    proxy_running: bool,
    apps: Vec<AppSummary>,
}

async fn snapshot(state: AppState) -> Result<Json<SwitchStatus>, StatusCode> {
    let proxy_running = state.proxy_service.is_running().await;
    let apps = tokio::task::spawn_blocking(move || {
        [AppType::Claude, AppType::Codex]
            .into_iter()
            .map(|app| {
                let providers = ProviderService::list(&state, app.clone())?
                    .into_values()
                    .map(|p| ProviderSummary {
                        id: p.id,
                        name: p.name,
                    })
                    .collect();
                let current = ProviderService::current(&state, app.clone())?;
                Ok(AppSummary {
                    id: app.as_str().to_owned(),
                    current_provider_id: (!current.is_empty()).then_some(current),
                    providers,
                })
            })
            .collect::<Result<Vec<_>, crate::AppError>>()
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(SwitchStatus {
        proxy_running,
        apps,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Activation {
    app: String,
    provider_id: String,
}

#[derive(Clone)]
pub(super) struct Desktop {
    state: AppState,
    handle: Option<AppHandle>,
}

impl Desktop {
    pub fn from_app(app: AppHandle) -> Self {
        Self {
            state: app.state::<AppState>().inner().clone(),
            handle: Some(app),
        }
    }

    #[cfg(test)]
    pub fn isolated(state: AppState) -> Self {
        Self {
            state,
            handle: None,
        }
    }
}

async fn status(State(desktop): State<Desktop>) -> Result<Json<SwitchStatus>, StatusCode> {
    snapshot(desktop.state).await
}

async fn activate(
    State(desktop): State<Desktop>,
    Extension(enabled): Extension<Arc<AtomicBool>>,
    body: Result<Json<Activation>, JsonRejection>,
) -> Result<Json<SwitchStatus>, StatusCode> {
    let Json(input) = body.map_err(|e| e.status())?;
    let app = match input.app.as_str() {
        "claude" => AppType::Claude,
        "codex" => AppType::Codex,
        _ => return Err(StatusCode::BAD_REQUEST),
    };
    if input.provider_id.trim().is_empty()
        || input.provider_id.len() > 512
        || input.provider_id.chars().any(char::is_control)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let state = desktop.state.clone();
    tokio::task::spawn_blocking(move || {
        let id = &input.provider_id;
        if !state
            .db
            .provider_exists(id, &app)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        {
            return Err(StatusCode::NOT_FOUND);
        }
        // The body may have been in flight when the gateway stopped.
        if !enabled.load(Ordering::Acquire) {
            return Err(StatusCode::UNAUTHORIZED);
        }
        ProviderService::switch(&state, app.clone(), id).map_err(|_| StatusCode::CONFLICT)?;
        if let Some(handle) = desktop.handle {
            crate::tray::emit_switched(&handle, &app, id);
            let _ = handle.emit("cloudrelay-status-changed", ());
            crate::tray::refresh_tray_menu(&handle);
        }
        Ok(())
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    snapshot(desktop.state).await
}

pub(super) struct Bridge {
    pub url: String,
    auth: Bearer,
    shutdown: Option<oneshot::Sender<()>>,
    server: JoinHandle<()>,
}

impl Bridge {
    pub async fn bind(desktop: Desktop) -> Result<Self, &'static str> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "无法启动手机操作桥")?;
        let addr = listener
            .local_addr()
            .map_err(|_| "无法读取手机操作桥端口")?;
        let auth = Bearer {
            token: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
            enabled: Arc::new(AtomicBool::new(true)),
        };
        let routes = Router::new()
            .route("/cr-switch/status", get(status))
            .route("/cr-switch/providers/activate", post(activate))
            .layer(DefaultBodyLimit::max(4096))
            .layer(middleware::from_fn_with_state(auth.clone(), authenticate))
            .with_state(desktop);
        let (shutdown, stop) = oneshot::channel();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, routes)
                .with_graceful_shutdown(async {
                    let _ = stop.await;
                })
                .await;
        });
        Ok(Self {
            url: format!("http://{addr}"),
            auth,
            shutdown: Some(shutdown),
            server,
        })
    }

    pub fn token(&self) -> &str {
        &self.auth.token
    }

    pub fn revoke(&mut self) {
        self.auth.enabled.store(false, Ordering::Release);
        self.shutdown.take();
    }

    pub async fn close(&mut self) {
        self.revoke();
        if tokio::time::timeout(std::time::Duration::from_secs(1), &mut self.server)
            .await
            .is_err()
        {
            self.server.abort();
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.revoke();
    }
}
