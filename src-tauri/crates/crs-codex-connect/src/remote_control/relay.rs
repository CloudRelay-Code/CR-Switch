//! CloudRelay 公网访问的隧道客户端。
//!
//! 桌面主动向 relay 服务拨一条出站 WSS，relay 把 `<id>.remote.cloudrelay.cn` 上的请求
//! 沿着这条连接送回来；本机据此从 NAT 后也能被访问，不需要任何入站端口。
//!
//! 一条 WSS 上跑多路复用：
//! - 文本帧是 JSON 控制帧：`hello`（服务→桌面，分配域名）、`req`（服务→桌面，新请求开始）、
//!   `end`（服务→桌面，请求体结束）、`pause` / `resume`（服务→桌面，收着点，等我们写完）、
//!   `close`（任一方，收掉一路）；
//! - 二进制帧 `[u32 大端 connId][payload]` 承载请求体与响应体。
//!
//! 每一路都转给内部回环监听（`Scope::Relay`）：桌面端补上 `Host`（分配到的域名）与
//! `X-Forwarded-For`（relay 报上来的真实来源），现有路由、鉴权、Host/Origin 校验全部照旧。
//! 对方要升级 WebSocket 时（页面靠它实时刷新会话），101 之后这一路改成裸字节双向转发。

use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

/// relay 服务地址；环境变量 `CRS_RELAY_URL` 可覆盖（staging 与自测）。
pub const DEFAULT_TUNNEL_URL: &str = "wss://remote.cloudrelay.cn/tunnel";
const HEARTBEAT: Duration = Duration::from_secs(20);
/// 这么久没收到任何帧（连服务端心跳都没有）就判定隧道已死。
const IDLE_TIMEOUT: Duration = Duration::from_secs(75);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const BACKOFF_MIN: Duration = Duration::from_secs(1);
const BACKOFF_MAX: Duration = Duration::from_secs(60);
/// 一条隧道维持到这个时长，才认为退避可以清零。比 CONNECT_TIMEOUT 长，
/// 保证“连上又被立刻关掉”不会被误判成健康连接。
const STABLE_AFTER: Duration = Duration::from_secs(60);
/// 单路响应在内存里最多攒这么多帧再断（一帧 64 KiB，128 帧约 8 MiB）。
const QUEUE_FRAMES: usize = 128;
const CHUNK: usize = 64 * 1024;
/// 请求体上限，与 `server::MAX_UPLOAD_BYTES` 对齐；超过就回 413，不把内存吃穿。
const MAX_REQUEST_BODY: usize = 32 * 1024 * 1024;
/// 一条隧道上同时存在的请求上限。正常使用远到不了这个数；这里只是兜底，
/// 免得一个出毛病的 relay（或公网上的洪泛）把桌面的任务、内存和回环连接吃满。
const MAX_CONNECTIONS: usize = 64;
/// 等本机服务给出响应头的上限，与 relay 的 headTimeout 一致。超时就收掉这一路，
/// 免得本机 handler 永不响应时任务和 loopback 连接一直挂着。
const HEAD_TIMEOUT: Duration = Duration::from_secs(120);
/// `req` 之后等请求体收完（`end`）的上限。relay 每读一次公网请求体最多等 30 秒，
/// 有进展的上传不会贴近这个值；它兜底的是一个停摆的 relay，免得每一路都白占着
/// 任务、连接名额和内存无限等下去。
const BODY_TIMEOUT: Duration = Duration::from_secs(60);
/// 协议异常写诊断日志的最小间隔。坏掉（或恶意）的 relay 不能把日志和磁盘刷爆。
const NOTE_INTERVAL: Duration = Duration::from_secs(30);

/// 隧道的登录凭据。宿主（CR-Switch）注入：用 CloudRelay 账号的 access token 换隧道。
#[async_trait::async_trait]
pub trait RelayCredentials: Send + Sync {
    /// 当前账号的 access token；没登录时返回 Err（消息直接显示在公网访问状态里）。
    async fn access_token(&self) -> anyhow::Result<String>;
    /// token 被 relay 拒绝（401）时调用；返回 Ok 表示已经换到新 token，可以立刻重连。
    async fn refresh(&self) -> anyhow::Result<()>;
}

static CREDENTIALS: RwLock<Option<Arc<dyn RelayCredentials>>> = RwLock::new(None);

/// 宿主启动时注入凭据来源；这台进程没有 CloudRelay 账号可借时传 None。
pub fn configure_relay_credentials(credentials: Option<Arc<dyn RelayCredentials>>) {
    *CREDENTIALS.write().unwrap_or_else(|error| error.into_inner()) = credentials;
}

fn credentials() -> Option<Arc<dyn RelayCredentials>> {
    CREDENTIALS.read().unwrap_or_else(|error| error.into_inner()).clone()
}

/// 隧道地址：默认官方 relay，`CRS_RELAY_URL` 可覆盖。
pub fn tunnel_url() -> String {
    let configured = std::env::var("CRS_RELAY_URL").unwrap_or_default();
    let url = configured.trim();
    if url.is_empty() { DEFAULT_TUNNEL_URL.to_string() } else { url.to_string() }
}

/// 隧道当前状态，给 `status()` 用。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TunnelStatus {
    pub connected: bool,
    pub error: Option<String>,
}

fn status_slot() -> &'static RwLock<TunnelStatus> {
    static SLOT: std::sync::OnceLock<RwLock<TunnelStatus>> = std::sync::OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(TunnelStatus::default()))
}

/// 停机时用：标记未连接并清掉错误。
pub fn set_tunnel_status(connected: bool, error: Option<String>) {
    *status_slot().write().unwrap_or_else(|error| error.into_inner()) = TunnelStatus { connected, error };
}

/// 读隧道状态（连同分配到的域名，由调用方从服务层读）。
pub fn tunnel_status() -> TunnelStatus {
    status_slot().read().unwrap_or_else(|error| error.into_inner()).clone()
}

/// 从隧道后台常驻：只要服务在听就保持连接，断了按指数退避重连。
///
/// 由服务线程在启动公网入口后 `tokio::spawn`，运行在同一运行时里。
/// 返回的句柄一 abort，重连循环立刻结束（服务重启 / 关闭公网访问时用）。
pub fn spawn_supervisor(relay_port: u16, assigned: Arc<RwLock<String>>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut backoff = BACKOFF_MIN;
        // 宿主机注入凭据和启动公网入口是两条并发路径。取不到凭据不代表这台机器
        // 永远没有账号，只代表注入还没完成（或宿主正在重启服务），所以这里退避
        // 重试，而不是直接结束循环——之前 return 掉会让公网访问在本进程里再也起不来。
        let mut missing = 0u32;
        loop {
            let Some(credentials) = credentials() else {
                missing += 1;
                set_tunnel_status(false, Some("正在等待 CloudRelay 登录…".into()));
                if missing == 1 {
                    // 只在第一次说清楚，后面静默退避，别把状态栏刷成日志。
                    tokio::time::sleep(BACKOFF_MIN).await;
                } else {
                    tokio::time::sleep(BACKOFF_MAX).await;
                }
                continue;
            };
            missing = 0;
            let token = {
                match credentials.access_token().await {
                    Ok(token) => token,
                    Err(error) => {
                        set_tunnel_status(false, Some(format!("{error:#}")));
                        tokio::time::sleep(backoff).await;
                        backoff = (backoff * 2).min(BACKOFF_MAX);
                        continue;
                    }
                }
            };
            let url = tunnel_url();
            set_tunnel_status(false, Some("正在连接 CloudRelay…".into()));
            let started = std::time::Instant::now();
            match run_tunnel(&url, &token, relay_port, &assigned).await {
                Ok(()) => {
                    // 正常断开也要退避：既不给 relay 造成重连风暴，也保证旧页面在这段时间里确实失效。
                    end_session(&assigned, Some("与 CloudRelay 的连接断开了，正在重连…".into()));
                    // 只有维持够久才算“这条链路是健康的”，才值得把退避清零。刚连上
                    // 就被关掉（relay 侧换主、令牌配额不足等）继续从 1 秒重试，等于把
                    // 一次持续故障变成每分钟一次的重连。
                    backoff = if started.elapsed() >= STABLE_AFTER { BACKOFF_MIN } else { (backoff * 2).min(BACKOFF_MAX) };
                    tokio::time::sleep(backoff).await;
                }
                Err(rejection) if rejection.rejected => {
                    // 令牌被拒：让宿主机尝试刷新一次，但**无论如何都要退避**。
                    // 宿主机拿到的往往就是同一枚令牌（浏览器登录态还要等用户重登），
                    // 刷新“成功”不代表令牌换了；之前在这里直接 continue 会变成
                    // 每秒一次的重连风暴，把 relay 的握手限流打满后只剩 429。
                    let _ = credentials.refresh().await;
                    end_session(&assigned, Some(rejection.message.clone()));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
                Err(failure) => {
                    end_session(&assigned, Some(failure.message));
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(BACKOFF_MAX);
                }
            }
        }
    })
}

/// 一段隧道结束：域名清空（旧页面立刻失效），状态标记为未连接。
fn end_session(assigned: &Arc<RwLock<String>>, error: Option<String>) {
    *assigned.write().unwrap_or_else(|e| e.into_inner()) = String::new();
    set_tunnel_status(false, error);
}

struct TunnelFailure {
    message: String,
    /// relay 明确拒绝了这次隧道（401 / 403），刷新凭据后可以立刻重试。
    rejected: bool,
}

impl From<anyhow::Error> for TunnelFailure {
    fn from(error: anyhow::Error) -> Self {
        Self { message: format!("{error:#}"), rejected: false }
    }
}

fn tunnel_config() -> WebSocketConfig {
    // 一帧 = 一段 64 KiB 的响应体，4 MiB 的上限留足余量也不让 relay 攒太多。
    WebSocketConfig::default().max_message_size(Some(4 * 1024 * 1024)).max_frame_size(Some(4 * 1024 * 1024))
}

/// 一路请求在桌面侧的状态：请求体先攒齐，交给本机服务，再把响应搬回去。
enum Event {
    Body(Vec<u8>),
    End,
    Pause,
    Resume,
    Close,
}

struct Connection {
    events: mpsc::Sender<Event>,
}

async fn run_tunnel(
    url: &str,
    token: &str,
    relay_port: u16,
    assigned: &Arc<RwLock<String>>,
) -> Result<(), TunnelFailure> {
    let mut request = match url.into_client_request() {
        Ok(request) => request,
        Err(error) => return Err(TunnelFailure { message: format!("隧道地址无效：{error}"), rejected: false }),
    };
    let headers = request.headers_mut();
    let authorization = match format!("Bearer {token}").parse() {
        Ok(value) => value,
        Err(_) => return Err(TunnelFailure { message: "登录凭证格式不对".into(), rejected: false }),
    };
    headers.insert("authorization", authorization);
    headers.insert("x-crs-relay-protocol", "1".parse().expect("常量请求头"));
    let connected = match tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_tls_with_config(request, Some(tunnel_config()), false, None),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => return Err(TunnelFailure { message: "连接 CloudRelay 超时".into(), rejected: false }),
    };
    let (socket, _response) = match connected {
        Ok(pair) => pair,
        Err(tokio_tungstenite::tungstenite::Error::Http(response)) => {
            let status = response.status().as_u16();
            return Err(TunnelFailure {
                message: match status {
                    401 => "CloudRelay 拒绝了这次连接，登录可能已过期".to_string(),
                    // 403 是 server 侧的拒绝（公网入口未开通、账号被限），重新登录不会好，
                    // 提示去登录只会把人引到错的方向。
                    403 => "CloudRelay 不允许这台电脑建立隧道，请在 CloudRelay 后台检查账号状态".to_string(),
                    429 => "CloudRelay 限流了，稍后自动重试".to_string(),
                    _ => format!("CloudRelay 暂时不可用（HTTP {status}）"),
                },
                rejected: matches!(status, 401 | 403),
            });
        }
        Err(error) => return Err(TunnelFailure { message: format!("连接 CloudRelay 失败：{error}"), rejected: false }),
    };
    let result = relay_loop(socket, relay_port, assigned).await;
    result.map_err(TunnelFailure::from)
}

async fn relay_loop(
    socket: tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    relay_port: u16,
    assigned: &Arc<RwLock<String>>,
) -> anyhow::Result<()> {
    let (mut sink, mut stream) = socket.split();
    // 所有帧都经这一条信道出门，网络写和业务读写互不阻塞。
    let (frames_tx, mut frames_rx) = mpsc::channel::<Message>(QUEUE_FRAMES);
    let writer = tokio::spawn(async move {
        while let Some(frame) = frames_rx.recv().await {
            if sink.send(frame).await.is_err() {
                break;
            }
        }
    });

    let mut connections: HashMap<u32, Connection> = HashMap::new();
    let mut heartbeat = tokio::time::interval(HEARTBEAT);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_frame = Instant::now();
    let mut last_note: Option<Instant> = None;
    let result: anyhow::Result<()> = loop {
        tokio::select! {
            message = stream.next() => {
                let Some(message) = message else {
                    break Ok(());
                };
                let message = message.context("隧道读失败")?;
                last_frame = Instant::now();
                match message {
                    Message::Text(text) => {
                        // 一个坏帧只丢它自己。这条隧道上同时挂着别的公网请求，
                        // 不能因为一次版本不一致（未知帧、非 JSON）把它们全拆掉。
                        match serde_json::from_str::<Value>(&text) {
                            Err(error) => note_throttled(
                                &mut last_note,
                                "relay.control_frame_not_json",
                                json!({ "error": error.to_string() }),
                            ),
                            Ok(value) => match value.get("type").and_then(Value::as_str).unwrap_or_default() {
                                "hello" => {
                                    let host = value.get("host").and_then(Value::as_str).unwrap_or_default();
                                    // 域名无效说明对端不是我们认识的 relay；带着空域名继续跑
                                    // 只会让每个请求都撞上 421，重连一次反而更干净。
                                    anyhow::ensure!(valid_host(host), "relay 分配的域名无效");
                                    *assigned.write().unwrap_or_else(|e| e.into_inner()) = host.to_ascii_lowercase();
                                    set_tunnel_status(true, None);
                                }
                                "req" => {
                                    let parsed = connection_id(&value)
                                        .and_then(|id| RequestHead::parse(&value).map(|head| (id, head)));
                                    match parsed {
                                        Ok((id, head)) => {
                                            if connections.len() >= MAX_CONNECTIONS {
                                                // 收掉这一路而不是整条隧道：别的请求还在跑。
                                                let _ = frames_tx
                                                    .send(control(json!({
                                                        "type": "close",
                                                        "connId": id,
                                                        "reason": "这台电脑同时处理的请求太多",
                                                    })))
                                                    .await;
                                            } else {
                                                let started = Connection::start(id, head, relay_port, assigned, frames_tx.clone());
                                                if let Some(previous) = connections.insert(id, started) {
                                                    let _ = previous.events.send(Event::Close).await;
                                                }
                                            }
                                        }
                                        Err(error) => {
                                            // 认得出是哪一路就只收掉那一路；认不出就丢掉这一帧。
                                            // 以前这里 `?` 会把整条隧道连同所有在途请求一起结束：
                                            // 任何知道公网域名的人发一个不合规的方法就能做到。
                                            match connection_id(&value) {
                                                Ok(id) => {
                                                    let _ = frames_tx
                                                        .send(control(json!({
                                                            "type": "close",
                                                            "connId": id,
                                                            "reason": format!("{error:#}"),
                                                        })))
                                                        .await;
                                                }
                                                Err(_) => note_throttled(
                                                    &mut last_note,
                                                    "relay.malformed_request_frame",
                                                    json!({ "error": format!("{error:#}") }),
                                                ),
                                            }
                                        }
                                    }
                                }
                                "end" => {
                                    if let Ok(id) = connection_id(&value) {
                                        if let Some(connection) = connections.get(&id) {
                                            let _ = connection.events.send(Event::End).await;
                                        }
                                    }
                                }
                                "pause" => {
                                    if let Ok(id) = connection_id(&value) {
                                        if let Some(connection) = connections.get(&id) {
                                            let _ = connection.events.send(Event::Pause).await;
                                        }
                                    }
                                }
                                "resume" => {
                                    if let Ok(id) = connection_id(&value) {
                                        if let Some(connection) = connections.get(&id) {
                                            let _ = connection.events.send(Event::Resume).await;
                                        }
                                    }
                                }
                                "close" => {
                                    if let Ok(id) = connection_id(&value) {
                                        if let Some(connection) = connections.remove(&id) {
                                            let _ = connection.events.send(Event::Close).await;
                                        }
                                    }
                                }
                                other => note_throttled(
                                    &mut last_note,
                                    "relay.unknown_control_frame",
                                    json!({ "type": other }),
                                ),
                            },
                        }
                    }
                    Message::Binary(bytes) => {
                        let Some((id, payload)) = split_binary(&bytes) else { continue };
                        if let Some(connection) = connections.get(&id) {
                            if connection.events.send(Event::Body(payload.to_vec())).await.is_err() {
                                connections.remove(&id);
                            }
                        }
                    }
                    Message::Close(_) => break Ok(()),
                    // 心跳帧由 tungstenite 自动回 pong；这里只刷新活跃时间。
                    Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                }
            }
            _ = heartbeat.tick() => {
                if last_frame.elapsed() > IDLE_TIMEOUT {
                    anyhow::bail!("CloudRelay 已经很久没有响应");
                }
                if frames_tx.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break Ok(());
                }
            }
            _ = frames_tx.closed() => break Ok(()),
        }
    };
    for (_, connection) in connections.drain() {
        let _ = connection.events.send(Event::Close).await;
    }
    writer.abort();
    result
}

/// 把一个协议异常写进诊断日志，但每 [`NOTE_INTERVAL`] 最多一次。
///
/// 这些帧来自 relay 服务而不是公网客户端，正常频率极低；限速只是兜底一个
/// 坏掉的 relay——没有它，每帧一次同步写文件就能把磁盘刷满。
fn note_throttled(last: &mut Option<Instant>, event: &str, detail: Value) {
    if last.is_some_and(|at| at.elapsed() < NOTE_INTERVAL) {
        return;
    }
    *last = Some(Instant::now());
    let _ = crate::diagnostic_log::append_diagnostic_log(event, detail);
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn connection_id(value: &Value) -> anyhow::Result<u32> {
    let id = value
        .get("connId")
        .and_then(Value::as_u64)
        .filter(|id| *id > 0 && *id <= u32::MAX as u64)
        .context("relay 控制帧缺少 connId")?;
    Ok(id as u32)
}

fn split_binary(bytes: &[u8]) -> Option<(u32, &[u8])> {
    let (head, payload) = bytes.split_first_chunk::<4>()?;
    let id = u32::from_be_bytes(*head);
    (id != 0).then_some((id, payload))
}

impl Connection {
    fn start(
        id: u32,
        head: RequestHead,
        relay_port: u16,
        assigned: &Arc<RwLock<String>>,
        frames: mpsc::Sender<Message>,
    ) -> Self {
        let (events, receiver) = mpsc::channel(16);
        let host = assigned.read().unwrap_or_else(|e| e.into_inner()).clone();
        tokio::spawn(async move {
            if let Err(error) = serve_connection(id, head, relay_port, host, receiver, frames.clone()).await {
                let _ = frames
                    .send(control(json!({ "type": "close", "connId": id, "reason": format!("{error:#}") })))
                    .await;
            }
        });
        Self { events }
    }
}

fn control(value: Value) -> Message {
    Message::Text(value.to_string().into())
}

fn data(id: u32, payload: Vec<u8>) -> Message {
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&id.to_be_bytes());
    frame.extend_from_slice(&payload);
    Message::Binary(frame.into())
}

/// 一路请求：攒齐请求体 → 转给本机服务 → 把响应搬回去（WebSocket 升级后改裸转发）。
async fn serve_connection(
    id: u32,
    head: RequestHead,
    relay_port: u16,
    host: String,
    mut events: mpsc::Receiver<Event>,
    frames: mpsc::Sender<Message>,
) -> anyhow::Result<()> {
    let mut body = Vec::new();
    loop {
        // `req` 之后迟迟等不到下一帧时不能无限等：每一路都占着一份并发名额，
        // 停摆的 relay 能让它们全部卡死在这里。
        let event = match tokio::time::timeout(BODY_TIMEOUT, events.recv()).await {
            Ok(event) => event,
            Err(_) => anyhow::bail!("请求体 {BODY_TIMEOUT:?} 内没有收完"),
        };
        match event {
            Some(Event::Body(bytes)) => {
                anyhow::ensure!(body.len() + bytes.len() <= MAX_REQUEST_BODY, "请求体太大");
                body.extend_from_slice(&bytes);
            }
            Some(Event::End) => break,
            Some(Event::Pause) | Some(Event::Resume) => {}
            Some(Event::Close) | None => return Ok(()),
        }
    }
    let RequestHead { method, target, headers } = head;

    let mut stream = TcpStream::connect(("127.0.0.1", relay_port)).await.context("连接本机服务失败")?;
    let mut head = format!("{method} {target} HTTP/1.1\r\n");
    for (name, value) in &headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str(&format!("Host: {host}\r\n"));
    head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
    stream.write_all(head.as_bytes()).await?;
    stream.write_all(&body).await?;

    let (status, response_headers) = match read_response_head(&mut stream, &mut events).await? {
        Some(head) => head,
        // relay 已经收掉这一路了（超时或公网客户端走了），不必再回报。
        None => return Ok(()),
    };
    frames
        .send(control(json!({
            "type": "res",
            "connId": id,
            "status": status,
            "headers": response_headers,
        })))
        .await
        .context("隧道已关闭")?;
    if status == 101 {
        return relay_upgraded(id, stream, events, frames).await;
    }
    stream_response(id, &mut stream, events, frames).await
}

/// `req` 控制帧里的请求行与请求头。只搬运，不做解释：Host / Origin 的校验在服务端。
struct RequestHead {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
}

impl RequestHead {
    fn parse(value: &Value) -> anyhow::Result<Self> {
        let method = value
            .get("method")
            .and_then(Value::as_str)
            .filter(|method| !method.is_empty() && method.len() <= 16 && method.bytes().all(|b| b.is_ascii_uppercase()))
            .context("req 帧缺少请求方法")?
            .to_string();
        let target = value
            .get("target")
            .and_then(Value::as_str)
            .filter(|target| target.starts_with('/') && target.len() <= 4096 && !target.bytes().any(|b| b < 0x20 || b == 0x7f))
            .context("req 帧的路径无效")?
            .to_string();
        let mut headers = Vec::new();
        if let Some(map) = value.get("headers").and_then(Value::as_object) {
            for (name, header) in map {
                let Some(header) = header.as_str() else { continue };
                let valid_name = !name.is_empty()
                    && name.len() <= 64
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
                let valid_value = !header.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7f);
                anyhow::ensure!(valid_name && valid_value, "req 帧的请求头无效");
                // 由本机入口自己定这两个，别让隧道那头覆盖。
                if name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("content-length") {
                    continue;
                }
                headers.push((name.clone(), header.to_string()));
            }
        }
        Ok(Self { method, target, headers })
    }
}

async fn relay_upgraded(
    id: u32,
    mut stream: TcpStream,
    mut events: mpsc::Receiver<Event>,
    frames: mpsc::Sender<Message>,
) -> anyhow::Result<()> {
    let mut buffer = vec![0u8; CHUNK];
    loop {
        tokio::select! {
            read = stream.read(&mut buffer) => {
                let read = read?;
                if read == 0 {
                    // 本机把这条连接关了。relay 收不到任何帧就无从收尾，公网那头会一直挂着，
                    // 所以这里补一个 `done`；relay 据此收掉自己的一路，并回 `close` 清掉本端记录。
                    frames.send(control(json!({ "type": "done", "connId": id }))).await.context("隧道已关闭")?;
                    return Ok(());
                }
                frames.send(data(id, buffer[..read].to_vec())).await.context("隧道已关闭")?;
            }
            event = events.recv() => {
                match event {
                    Some(Event::Body(bytes)) => stream.write_all(&bytes).await?,
                    // relay 已经收掉这一路了，不必再回报。
                    Some(Event::Close) | None => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

async fn stream_response(
    id: u32,
    stream: &mut TcpStream,
    mut events: mpsc::Receiver<Event>,
    frames: mpsc::Sender<Message>,
) -> anyhow::Result<()> {
    let mut buffer = vec![0u8; CHUNK];
    let mut paused = false;
    loop {
        if paused {
            match events.recv().await {
                Some(Event::Resume) => paused = false,
                Some(Event::Close) | None => return Ok(()),
                _ => continue,
            }
        }
        tokio::select! {
            read = stream.read(&mut buffer) => {
                let read = read?;
                if read == 0 {
                    break;
                }
                frames.send(data(id, buffer[..read].to_vec())).await.context("隧道已关闭")?;
            }
            event = events.recv() => {
                match event {
                    Some(Event::Pause) => paused = true,
                    Some(Event::Close) | None => return Ok(()),
                    _ => {}
                }
            }
        }
    }
    frames.send(control(json!({ "type": "done", "connId": id }))).await.context("隧道已关闭")?;
    Ok(())
}

/// 读本机服务的响应头。返回 `None` 表示 relay 已经收掉这一路，调用方直接退出。
///
/// 逐字节读到 `\r\n\r\n` 是为了不吞掉响应体，所以这里必须自己设上限：
/// - 本机 handler 一直不响应时，超时后放弃，不占着任务和 loopback 连接；
/// - 等的同时继续收 relay 的事件，`close` 一到就立刻退出。
async fn read_response_head(
    stream: &mut TcpStream,
    events: &mut mpsc::Receiver<Event>,
) -> anyhow::Result<Option<(u16, Vec<(String, String)>)>> {
    let deadline = tokio::time::sleep(HEAD_TIMEOUT);
    tokio::pin!(deadline);
    let mut head = Vec::with_capacity(2048);
    let mut byte = [0u8; 1];
    while head.len() < 64 * 1024 {
        tokio::select! {
            read = stream.read(&mut byte) => {
                let read = read?;
                if read == 0 {
                    anyhow::bail!("本机服务没有响应");
                }
                head.push(byte[0]);
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            event = events.recv() => {
                match event {
                    Some(Event::Close) | None => return Ok(None),
                    // 请求体早已发完，头还没到手：pause/resume/body 都没意义。
                    _ => {}
                }
            }
            _ = &mut deadline => {
                anyhow::bail!("本机服务 {HEAD_TIMEOUT:?} 内没有响应");
            }
        }
    }
    // 一直读到上限都没见到空行：这不是能用的响应。
    anyhow::ensure!(head.ends_with(b"\r\n\r\n"), "响应头过长或没有结束");
    let text = String::from_utf8_lossy(&head);
    let mut lines = text.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .context("响应状态行无法解析")?;
    let headers = lines
        .take_while(|line| !line.is_empty())
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            Some((name.trim().to_string(), value.trim().to_string()))
        })
        .collect();
    Ok(Some((status, headers)))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_frames_carry_the_connection_prefix() {
        let frame = data(7, b"hello".to_vec());
        let Message::Binary(bytes) = frame else { panic!("二进制帧") };
        assert_eq!(split_binary(&bytes), Some((7, b"hello".as_slice())));
    }

    #[test]
    fn binary_frames_reject_zero_ids_and_short_payloads() {
        assert_eq!(split_binary(&[]), None);
        assert_eq!(split_binary(&[0, 0, 0]), None);
        assert_eq!(split_binary(&[0, 0, 0, 0, b'x']), None, "0 号连接不存在");
    }

    #[test]
    fn tunnel_hosts_must_be_plain_dns_names() {
        assert!(valid_host("abc123.remote.cloudrelay.cn"));
        assert!(!valid_host(""));
        assert!(!valid_host("abc123.remote.cloudrelay.cn."));
        assert!(!valid_host("evil.example/../x"));
        assert!(!valid_host("evil.example:443"));
        assert!(!valid_host("evil_example"));
    }
}
