use crate::settings::{BackendSettings, SettingsStore};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Clone, Serialize)]
pub struct CommandResult<T>
where
    T: Serialize,
{
    pub status: String,
    pub message: String,
    #[serde(flatten)]
    pub payload: T,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WeixinQrPayload {
    pub qr_status: String,
    pub qr_content: String,
    pub qr_svg: String,
    pub account_id: String,
    pub linked_user_id: String,
    pub has_token: bool,
}

#[derive(Clone)]
struct WeixinQrSession {
    generation: u64,
    base_url: String,
    route_tag: String,
    qr_code: String,
    qr_content: String,
    qr_svg: String,
}

struct WeixinRuntime {
    stop: Arc<AtomicBool>,
    codex_path: crate::connect::WeixinCodexPath,
    outbound: crate::connect::outbound::OutboundPolicy,
    finished: tokio::sync::watch::Receiver<bool>,
}
pub fn start_weixin_connect_from_saved_settings() {
    let settings = SettingsStore::default().load().unwrap_or_default();
    if settings.weixin_connect_enabled && !settings.weixin_connect_token.trim().is_empty() {
        let _ = spawn_weixin_connect(settings);
    }
}

pub async fn weixin_connect_qr_start(
    base_url: String,
    route_tag: String,
) -> CommandResult<WeixinQrPayload> {
    let generation = {
        let _control = weixin_control().lock().await;
        if CLOSING.load(Ordering::Acquire) {
            return failed("微信服务正在退出", empty_weixin_qr_payload("missing"));
        }
        *weixin_qr_session()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        QR_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
    };
    match crate::connect::weixin::WeixinClient::fetch_qr_code(&base_url, &route_tag).await {
        Ok(qr) => {
            let qr_svg = crate::connect::weixin::render_qr_svg(&qr.qr_content).unwrap_or_default();
            let _control = weixin_control().lock().await;
            if generation != QR_GENERATION.load(Ordering::Acquire)
                || CLOSING.load(Ordering::Acquire)
            {
                return failed(
                    "微信登录二维码已更新，请使用当前二维码。",
                    empty_weixin_qr_payload("missing"),
                );
            }
            let session = WeixinQrSession {
                generation,
                base_url: if base_url.trim().is_empty() {
                    crate::connect::DEFAULT_WEIXIN_BASE_URL.to_string()
                } else {
                    base_url.trim().trim_end_matches('/').to_string()
                },
                route_tag: route_tag.trim().to_string(),
                qr_code: qr.qr_code,
                qr_content: qr.qr_content.clone(),
                qr_svg: qr_svg.clone(),
            };
            if let Ok(mut current) = weixin_qr_session().lock() {
                *current = Some(session);
            }
            ok(
                "微信登录二维码已生成。",
                WeixinQrPayload {
                    qr_status: "wait".to_string(),
                    qr_content: qr.qr_content,
                    qr_svg,
                    account_id: String::new(),
                    linked_user_id: String::new(),
                    has_token: false,
                },
            )
        }
        Err(error) => failed(
            &format!("生成微信登录二维码失败：{error}"),
            empty_weixin_qr_payload("failed"),
        ),
    }
}

pub async fn weixin_connect_qr_status() -> CommandResult<WeixinQrPayload> {
    let session = weixin_qr_session()
        .lock()
        .ok()
        .and_then(|current| current.clone());
    let Some(session) = session else {
        return failed(
            "当前没有待确认的微信二维码。",
            empty_weixin_qr_payload("missing"),
        );
    };

    let result = crate::connect::weixin::WeixinClient::poll_qr_status(
        &session.base_url,
        &session.route_tag,
        &session.qr_code,
    )
    .await;
    let qr_status = match result {
        Ok(status) => status,
        Err(error) => {
            return failed(
                &format!("查询微信扫码状态失败：{error}"),
                WeixinQrPayload {
                    qr_status: "failed".to_string(),
                    qr_content: session.qr_content,
                    qr_svg: session.qr_svg,
                    account_id: String::new(),
                    linked_user_id: String::new(),
                    has_token: false,
                },
            );
        }
    };

    let _control = weixin_control().lock().await;
    if CLOSING.load(Ordering::Acquire)
        || session.generation != QR_GENERATION.load(Ordering::Acquire)
    {
        return failed(
            "微信登录二维码已更新，请使用当前二维码。",
            empty_weixin_qr_payload("missing"),
        );
    }
    if qr_status.status == "confirmed" {
        let still_current = weixin_qr_session()
            .lock()
            .map(|current| {
                current.as_ref().is_some_and(|current| {
                    current.generation == session.generation && current.qr_code == session.qr_code
                })
            })
            .unwrap_or(false);
        if !still_current {
            return failed(
                "微信登录二维码已更新，请使用当前二维码。",
                empty_weixin_qr_payload("missing"),
            );
        }
        if qr_status.bot_token.trim().is_empty()
            || qr_status.ilink_bot_id.trim().is_empty()
            || qr_status.ilink_user_id.trim().is_empty()
        {
            return failed(
                "微信已确认登录，但网关未返回完整凭据。",
                WeixinQrPayload {
                    qr_status: "failed".to_string(),
                    qr_content: session.qr_content,
                    qr_svg: session.qr_svg,
                    account_id: String::new(),
                    linked_user_id: String::new(),
                    has_token: false,
                },
            );
        }
        let store = SettingsStore::default();
        let settings = match store.load() {
            Ok(settings) => settings,
            Err(error) => {
                return failed(
                    &format!("微信登录成功，但读取连接设置失败：{error}"),
                    empty_weixin_qr_payload("failed"),
                );
            }
        };
        let base_url = if !qr_status.baseurl.trim().is_empty() {
            qr_status.baseurl.trim().trim_end_matches('/').to_string()
        } else {
            session.base_url.clone()
        };
        let mut patch = json!({
            "revision": settings.settings_revision,
            "weixinConnectEnabled": true,
            "weixinConnectToken": qr_status.bot_token,
            "weixinConnectAccountId": qr_status.ilink_bot_id,
            "weixinConnectBaseUrl": base_url,
            "weixinConnectRouteTag": session.route_tag,
        });
        let account_changed = settings.weixin_connect_account_id != qr_status.ilink_bot_id
            || settings.weixin_connect_linked_user_id != qr_status.ilink_user_id;
        if account_changed {
            patch["weixinConnectAllowOutboundAttachments"] = json!(false);
        }
        if (settings.weixin_connect_allow_from.trim().is_empty() || account_changed)
            && !qr_status.ilink_user_id.trim().is_empty()
        {
            patch["weixinConnectAllowFrom"] = json!(qr_status.ilink_user_id);
        }
        // 记下扫码的本人：只有本人能在微信里用加加、审批（白名单里可能还有别人）。
        if !qr_status.ilink_user_id.trim().is_empty() {
            patch["weixinConnectLinkedUserId"] = json!(qr_status.ilink_user_id);
        }
        let settings = match store.update(patch) {
            Ok(settings) => settings,
            Err(error) => {
                return failed(
                    &format!("微信登录成功，但保存连接凭据失败：{error}"),
                    WeixinQrPayload {
                        qr_status: "failed".to_string(),
                        qr_content: session.qr_content,
                        qr_svg: session.qr_svg,
                        account_id: qr_status.ilink_bot_id,
                        linked_user_id: qr_status.ilink_user_id,
                        has_token: false,
                    },
                );
            }
        };
        if let Ok(mut current) = weixin_qr_session().lock() {
            if current.as_ref().is_some_and(|current| {
                current.generation == session.generation && current.qr_code == session.qr_code
            }) {
                *current = None;
            }
        }
        let payload = WeixinQrPayload {
            qr_status: "confirmed".to_string(),
            qr_content: String::new(),
            qr_svg: String::new(),
            account_id: qr_status.ilink_bot_id,
            linked_user_id: qr_status.ilink_user_id,
            has_token: true,
        };
        let previous = match weixin_runtime().lock() {
            Ok(runtime) => runtime.as_ref().map(|runtime| {
                WEIXIN_GENERATION.fetch_add(1, Ordering::AcqRel);
                runtime.stop.store(true, Ordering::SeqCst);
                runtime.outbound.set(false, "", "");
                runtime.finished.clone()
            }),
            Err(_) => {
                return failed("微信登录成功，但连接运行锁已损坏。", payload);
            }
        };
        if let Some(mut finished) = previous {
            while !*finished.borrow_and_update() {
                if let Err(error) = finished.changed().await {
                    return failed(&format!("微信登录成功，但旧连接退出异常：{error}"), payload);
                }
            }
        }
        return match spawn_weixin_connect(settings) {
            Ok(_) => ok("微信扫码登录成功，正在启动连接。", payload),
            Err(error) => failed(&format!("微信登录成功，但启动连接失败：{error}"), payload),
        };
    }

    ok(
        "微信扫码状态已更新。",
        WeixinQrPayload {
            qr_status: qr_status.status,
            qr_content: session.qr_content,
            qr_svg: session.qr_svg,
            account_id: String::new(),
            linked_user_id: String::new(),
            has_token: false,
        },
    )
}

pub async fn weixin_connect_catalog() -> Value {
    crate::model_catalog::page_catalog().await
}

pub async fn weixin_connect_projects(
    codex_path: Option<String>,
    work_dir: Option<String>,
) -> Result<Value, String> {
    let settings = SettingsStore::default()
        .load()
        .map_err(|error| format!("读取微信连接设置失败：{error}"))?;
    let executable = codex_path.unwrap_or(settings.weixin_connect_codex_path);
    let work_dir = work_dir.unwrap_or(settings.weixin_connect_work_dir);
    let work_dir = if work_dir.trim().is_empty() {
        std::env::current_dir().map_err(|error| format!("无法读取当前工作目录：{error}"))?
    } else {
        PathBuf::from(work_dir.trim())
    };
    crate::connect::projects::list_projects(executable.trim().to_string(), work_dir)
        .await
        .map_err(|error| format!("读取微信连接项目失败：{error:#}"))
}

pub fn weixin_connect_status() -> CommandResult<crate::connect::WeixinConnectStatus> {
    let status = weixin_status()
        .lock()
        .map(|status| status.clone())
        .unwrap_or_default();
    ok("微信连接状态已读取。", status)
}

pub fn weixin_connect_reset_session(peer_id: String, account_id: String) -> Result<(), String> {
    let settings = SettingsStore::default()
        .load()
        .map_err(|error| error.to_string())?;
    if settings.weixin_connect_account_id.trim() != account_id.trim() {
        return Err("账号设置尚未保存，请保存后重试".to_string());
    }
    let peer = peer_id.trim();
    if peer.is_empty() {
        return Err("请填写需要重置的微信联系人 ID".to_string());
    }
    crate::connect::controls::SessionOptionsStore::for_peer(
        &settings.weixin_connect_account_id,
        peer,
    )
    .request_reset()
    .map_err(|error| format!("保存重置请求失败：{error}"))
}

pub async fn weixin_connect_start() -> CommandResult<crate::connect::WeixinConnectStatus> {
    let _control = weixin_control().lock().await;
    let store = SettingsStore::default();
    if CLOSING.load(Ordering::Acquire) {
        return failed("微信服务正在退出", current_weixin_status());
    }
    let mut settings = match store.load() {
        Ok(settings) => settings,
        Err(error) => return failed(&error.to_string(), current_weixin_status()),
    };
    if settings.weixin_connect_token.trim().is_empty() {
        return failed("请先扫码登录微信。", current_weixin_status());
    }
    settings.weixin_connect_enabled = true;
    if let Err(error) = store.save(&settings) {
        return failed(
            &format!("保存微信连接设置失败：{error}"),
            current_weixin_status(),
        );
    }
    match spawn_weixin_connect(settings) {
        Ok(status) => ok("微信连接正在启动。", status),
        Err(error) => failed(
            &format!("启动微信连接失败：{error}"),
            current_weixin_status(),
        ),
    }
}

pub async fn weixin_connect_stop() -> CommandResult<crate::connect::WeixinConnectStatus> {
    let _control = weixin_control().lock().await;
    let stopping = weixin_runtime()
        .lock()
        .ok()
        .and_then(|runtime| {
            runtime.as_ref().map(|runtime| {
                WEIXIN_GENERATION.fetch_add(1, Ordering::AcqRel);
                runtime.stop.store(true, Ordering::SeqCst);
                runtime.outbound.set(false, "", "");
                true
            })
        })
        .unwrap_or(false);
    if let Ok(mut status) = weixin_status().lock() {
        if stopping {
            status.state = "stopping".to_string();
            status.message = "正在停止微信连接。".to_string();
        } else {
            status.state = "stopped".to_string();
            status.message = "微信连接已停止。".to_string();
        }
    }
    if let Err(error) = SettingsStore::default().update(json!({"weixinConnectEnabled": false})) {
        let message =
            format!("已请求停止微信连接，但保存设置失败，下次启动时可能自动连接：{error}");
        let mut status = current_weixin_status();
        status.message = message.clone();
        return failed(&message, status);
    }
    ok(
        if stopping {
            "正在停止微信连接。"
        } else {
            "微信连接已停止。"
        },
        current_weixin_status(),
    )
}

fn spawn_weixin_connect(
    settings: BackendSettings,
) -> anyhow::Result<crate::connect::WeixinConnectStatus> {
    let config = crate::connect::WeixinConnectConfig {
        base_url: settings.weixin_connect_base_url,
        token: settings.weixin_connect_token,
        account_id: settings.weixin_connect_account_id,
        allow_from: settings.weixin_connect_allow_from,
        allow_outbound_attachments: settings.weixin_connect_allow_outbound_attachments,
        route_tag: settings.weixin_connect_route_tag,
        work_dir: settings.weixin_connect_work_dir,
        model: settings.weixin_connect_model,
        reasoning_effort: settings.weixin_connect_reasoning_effort,
        project_id: settings.weixin_connect_project_id,
        sandbox: settings.weixin_connect_sandbox,
        codex_path: settings.weixin_connect_codex_path,
        linked_user_id: settings.weixin_connect_linked_user_id,
        default_mode: settings.weixin_connect_default_mode,
        push_to_weixin: settings.weixin_connect_push_to_weixin,
    }
    .normalized();
    if config.token.is_empty() {
        anyhow::bail!("微信连接 token 为空");
    }
    let handle = weixin_handle()?;
    let stop = Arc::new(AtomicBool::new(false));
    let mut runtime = weixin_runtime()
        .lock()
        .map_err(|_| anyhow::anyhow!("微信连接运行锁已损坏"))?;
    if runtime.is_some() {
        anyhow::bail!("微信连接已在运行或正在停止");
    }
    WEIXIN_GENERATION.fetch_add(1, Ordering::AcqRel);
    let codex_path = crate::connect::WeixinCodexPath::new(&config.codex_path);
    let outbound = SettingsStore::default().weixin_outbound_policy(&config, Arc::clone(&stop))?;
    let (finished_tx, finished_rx) = tokio::sync::watch::channel(false);
    *runtime = Some(WeixinRuntime {
        stop: Arc::clone(&stop),
        codex_path: codex_path.clone(),
        outbound: outbound.clone(),
        finished: finished_rx,
    });
    drop(runtime);
    let status = weixin_status();
    if let Ok(mut current) = status.lock() {
        if !current.account_id.is_empty() && current.account_id != config.account_id {
            current.processed_messages = 0;
            current.failed_messages = 0;
            current.recent_failures.clear();
        }
        current.state = "starting".to_string();
        current.message = "正在启动微信连接...".to_string();
        current.account_id = config.account_id.clone();
        current.has_token = true;
    }
    let task_status = Arc::clone(&status);
    let task_stop = Arc::clone(&stop);
    handle.spawn(async move {
        if let Err(error) = crate::connect::run_weixin_connect_with_outbound(
            config,
            stop,
            Arc::clone(&task_status),
            codex_path,
            outbound,
        )
        .await
            && let Ok(mut current) = task_status.lock()
        {
            current.state = "error".to_string();
            current.message = format!("微信连接已停止：{error}");
        }
        if let Ok(mut runtime) = weixin_runtime().lock()
            && runtime
                .as_ref()
                .map(|runtime| Arc::ptr_eq(&runtime.stop, &task_stop))
                .unwrap_or(false)
        {
            *runtime = None;
        }
        finished_tx.send_replace(true);
    });
    Ok(current_weixin_status())
}

fn weixin_qr_session() -> &'static Mutex<Option<WeixinQrSession>> {
    static SESSION: OnceLock<Mutex<Option<WeixinQrSession>>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(None))
}

fn weixin_runtime() -> &'static Mutex<Option<WeixinRuntime>> {
    static RUNTIME: OnceLock<Mutex<Option<WeixinRuntime>>> = OnceLock::new();
    RUNTIME.get_or_init(|| Mutex::new(None))
}

fn weixin_control() -> &'static tokio::sync::Mutex<()> {
    static CONTROL: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    CONTROL.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn weixin_status() -> crate::connect::SharedWeixinConnectStatus {
    static STATUS: OnceLock<crate::connect::SharedWeixinConnectStatus> = OnceLock::new();
    Arc::clone(STATUS.get_or_init(|| Arc::new(Mutex::new(Default::default()))))
}

fn current_weixin_status() -> crate::connect::WeixinConnectStatus {
    weixin_status()
        .lock()
        .map(|status| status.clone())
        .unwrap_or_default()
}

fn empty_weixin_qr_payload(status: &str) -> WeixinQrPayload {
    WeixinQrPayload {
        qr_status: status.to_string(),
        qr_content: String::new(),
        qr_svg: String::new(),
        account_id: String::new(),
        linked_user_id: String::new(),
        has_token: false,
    }
}

pub(crate) fn ok<T: Serialize>(message: &str, payload: T) -> CommandResult<T> {
    CommandResult {
        status: "ok".to_string(),
        message: message.to_string(),
        payload,
    }
}

pub(crate) fn failed<T: Serialize>(message: &str, payload: T) -> CommandResult<T> {
    CommandResult {
        status: "failed".to_string(),
        message: message.to_string(),
        payload,
    }
}

static WEIXIN_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub(crate) fn weixin_generation() -> u64 {
    WEIXIN_GENERATION.load(Ordering::Acquire)
}

static CLOSING: AtomicBool = AtomicBool::new(false);
static QR_GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static WEIXIN_EXECUTOR: Mutex<Option<tokio::runtime::Runtime>> = Mutex::new(None);

fn weixin_handle() -> anyhow::Result<tokio::runtime::Handle> {
    let mut slot = WEIXIN_EXECUTOR
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    anyhow::ensure!(!CLOSING.load(Ordering::Acquire), "微信和远控服务正在退出");
    if slot.is_none() {
        *slot = Some(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .thread_name("crs-weixin")
                .enable_all()
                .build()?,
        );
    }
    Ok(slot.as_ref().expect("initialized runtime").handle().clone())
}

pub(crate) fn restore_connections() {
    let Ok(handle) = weixin_handle() else {
        return;
    };
    handle.spawn(async {
        let _control = weixin_control().lock().await;
        if CLOSING.load(Ordering::Acquire) {
            return;
        }
        start_weixin_connect_from_saved_settings();
        let _ = tokio::task::spawn_blocking(crate::remote_control::start_from_saved_state).await;
    });
}

async fn stop_active() {
    WEIXIN_GENERATION.fetch_add(1, Ordering::AcqRel);
    let previous = weixin_runtime()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map(|runtime| {
            runtime.stop.store(true, Ordering::SeqCst);
            runtime.outbound.set(false, "", "");
            runtime.finished.clone()
        });
    if let Some(mut finished) = previous {
        let _ = finished.wait_for(|done| *done).await;
    }
}

pub(crate) async fn shutdown_connections() {
    CLOSING.store(true, Ordering::Release);
    let _control = weixin_control().lock().await;
    QR_GENERATION.fetch_add(1, Ordering::AcqRel);
    *weixin_qr_session()
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
    stop_active().await;
    let _ = tokio::task::spawn_blocking(|| {
        crate::remote_control::shutdown();
        let runtime = WEIXIN_EXECUTOR
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
        drop(runtime);
        let _ = crate::diagnostic_log::flush_diagnostic_log();
    })
    .await;
}

pub(crate) async fn save_connection_settings(patch: &Value, advanced: bool) -> anyhow::Result<()> {
    use anyhow::Context;
    let _control = weixin_control().lock().await;
    anyhow::ensure!(!CLOSING.load(Ordering::Acquire), "微信服务正在退出");
    let store = SettingsStore::default();
    let previous = store.load()?;
    let mut settings = previous.clone();
    if advanced {
        for (key, value) in patch.as_object().context("微信高级设置必须是对象")? {
            let text = value
                .as_str()
                .context("微信高级设置必须是文本")?
                .trim()
                .to_string();
            match key.as_str() {
                "weixinConnectToken" => settings.weixin_connect_token = text,
                "weixinConnectAccountId" => settings.weixin_connect_account_id = text,
                "weixinConnectBaseUrl" => {
                    let url = if text.is_empty() {
                        crate::connect::DEFAULT_WEIXIN_BASE_URL
                    } else {
                        text.trim_end_matches('/')
                    };
                    let parsed = reqwest::Url::parse(url)?;
                    let local = parsed
                        .host_str()
                        .is_some_and(|host| matches!(host, "127.0.0.1" | "[::1]" | "localhost"));
                    anyhow::ensure!(
                        parsed.scheme() == "https" || (local && parsed.scheme() == "http"),
                        "请输入 HTTPS 服务地址"
                    );
                    anyhow::ensure!(
                        parsed.username().is_empty()
                            && parsed.password().is_none()
                            && parsed.query().is_none()
                            && parsed.fragment().is_none(),
                        "服务地址不能包含登录信息、查询或片段"
                    );
                    settings.weixin_connect_base_url = url.to_string();
                }
                "weixinConnectRouteTag" => settings.weixin_connect_route_tag = text,
                "weixinConnectCodexPath" => {
                    if !text.is_empty() {
                        let path = std::path::Path::new(&text);
                        anyhow::ensure!(
                            path.is_absolute()
                                && path.is_file()
                                && path.file_name().and_then(|s| s.to_str()).is_some_and(
                                    |s| matches!(
                                        s.to_ascii_lowercase().as_str(),
                                        "codex" | "codex.exe"
                                    )
                                ),
                            "请选择 Codex CLI 的可执行文件"
                        );
                    }
                    settings.weixin_connect_codex_path = text;
                }
                other => anyhow::bail!("未知微信高级设置：{other}"),
            }
        }
        if settings.weixin_connect_base_url != previous.weixin_connect_base_url
            && patch.get("weixinConnectToken").is_none()
        {
            settings.weixin_connect_token.clear();
        }
    } else {
        crate::connect::page::apply_page_settings(&mut settings, patch)?;
    }
    let account_changed = settings.weixin_connect_token != previous.weixin_connect_token
        || settings.weixin_connect_account_id != previous.weixin_connect_account_id
        || settings.weixin_connect_base_url != previous.weixin_connect_base_url;
    if account_changed {
        settings.weixin_connect_linked_user_id.clear();
        settings.weixin_connect_enabled = false;
        settings.weixin_connect_allow_outbound_attachments = false;
    }
    crate::connect::outbound::validate_settings_change(&previous, &settings)?;
    store.save(&settings)?;
    let restart = account_changed
        || settings.weixin_connect_route_tag != previous.weixin_connect_route_tag
        || settings.weixin_connect_allow_from != previous.weixin_connect_allow_from;
    if restart {
        QR_GENERATION.fetch_add(1, Ordering::AcqRel);
        *weixin_qr_session()
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let active = weixin_runtime()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        stop_active().await;
        if active && settings.weixin_connect_enabled {
            spawn_weixin_connect(settings)?;
        }
    } else if let Ok(runtime) = weixin_runtime().lock()
        && let Some(runtime) = runtime.as_ref()
    {
        runtime.codex_path.set(&settings.weixin_connect_codex_path);
        runtime
            .codex_path
            .set_defaults(crate::connect::SessionDefaults {
                model: settings.weixin_connect_model,
                reasoning_effort: settings.weixin_connect_reasoning_effort,
                project_id: settings.weixin_connect_project_id,
                work_dir: settings.weixin_connect_work_dir,
                sandbox: settings.weixin_connect_sandbox,
                default_mode: settings.weixin_connect_default_mode,
                push_to_weixin: settings.weixin_connect_push_to_weixin,
            });
    }
    Ok(())
}
