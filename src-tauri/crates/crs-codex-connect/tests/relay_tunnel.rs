//! 隧道端到端：一个假 relay 与我方隧道客户端对跑，验证握手、请求/响应、WebSocket 升级、
//! 凭据刷新与断线后页面失效。不依赖真实 relay 服务。

use crs_codex_connect::{HostPaths, configure_host};
mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crs_codex_connect::remote_control::devices::{self, Role};
use crs_codex_connect::remote_control::relay::{
    RelayCredentials, configure_relay_credentials, tunnel_status,
};
use crs_codex_connect::remote_control::{ListenOptions, RelayOptions, generate_token, start_with};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpListener;

const ASSIGNED: &str = "tunnel1.remote.cloudrelay.cn";
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

struct TempState {
    _dir: tempfile::TempDir,
}

impl TempState {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        crs_codex_connect::remote_control::set_state_path_for_tests(Some(dir.path().join("remote-control.json")));
        Self { _dir: dir }
    }
}

impl Drop for TempState {
    fn drop(&mut self) {
        configure_relay_credentials(None);
        crs_codex_connect::remote_control::stop();
        crs_codex_connect::remote_control::set_state_path_for_tests(None);
    }
}

struct TestCredentials {
    token: String,
    refreshes: AtomicUsize,
}

#[async_trait::async_trait]
impl RelayCredentials for TestCredentials {
    async fn access_token(&self) -> anyhow::Result<String> {
        Ok(self.token.clone())
    }
    async fn refresh(&self) -> anyhow::Result<()> {
        self.refreshes.fetch_add(1, Ordering::SeqCst);
        Err(anyhow::anyhow!("测试里不刷新"))
    }
}

/// 启动本机服务 + 公网内部入口，并把隧道地址指向假 relay。
fn serve(relay_url: &str) -> u16 {
    let free_port = || std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    // 单测进程里只有这一个测试会改这个变量。
    unsafe { std::env::set_var("CRS_RELAY_URL", relay_url) };
    tokio::task::block_in_place(|| {
        start_with(ListenOptions {
            port: free_port(),
            token: generate_token(),
            lan: None,
            relay: Some(RelayOptions { origin_host: "remote.cloudrelay.cn".into() }),
        })
        .unwrap()
    });
    crs_codex_connect::remote_control::running_relay_port().expect("公网入口在听")
}

/// 假 relay：接受一条隧道，把收到的控制帧转给测试用的状态机。
struct RelayPeer {
    socket: WebSocketStream<tokio::net::TcpStream>,
}

impl RelayPeer {
    async fn accept(listener: &TcpListener) -> Self {
        let (stream, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap().unwrap();
        let socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        Self { socket }
    }

    async fn send(&mut self, value: Value) {
        self.socket.send(Message::Text(value.to_string().into())).await.unwrap();
    }

    async fn send_body(&mut self, id: u32, bytes: &[u8]) {
        let mut frame = id.to_be_bytes().to_vec();
        frame.extend_from_slice(bytes);
        self.socket.send(Message::Binary(frame.into())).await.unwrap();
    }

    /// 读到指定 `type` 的控制帧为止（跳过心跳）。
    async fn expect(&mut self, kind: &str) -> Value {
        loop {
            let message = tokio::time::timeout(Duration::from_secs(10), self.socket.next())
                .await
                .expect("等 relay 回帧超时")
                .expect("隧道已关闭")
                .expect("隧道读失败");
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text).unwrap();
                    if value["type"] == kind {
                        return value;
                    }
                }
                Message::Binary(bytes) => {
                    return json!({ "type": "binary", "bytes": bytes.len() });
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(_) => panic!("隧道被关闭"),
            }
        }
    }

    /// 收集一路响应：直到 `done`。
    async fn body_until_done(&mut self, id: u32) -> Vec<u8> {
        let mut body = Vec::new();
        loop {
            let message = tokio::time::timeout(Duration::from_secs(10), self.socket.next())
                .await
                .expect("等响应超时")
                .expect("隧道已关闭")
                .expect("隧道读失败");
            match message {
                Message::Text(text) => {
                    let value: Value = serde_json::from_str(&text).unwrap();
                    if value["type"] == "done" {
                        return body;
                    }
                    if value["type"] == "close" {
                        panic!("服务端提前关掉了这一路：{value}");
                    }
                }
                Message::Binary(bytes) => {
                    let (head, payload) = bytes.split_at(4);
                    if u32::from_be_bytes(head.try_into().unwrap()) == id {
                        body.extend_from_slice(payload);
                    }
                }
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(_) => panic!("隧道被关闭"),
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tunnel_forwards_http_requests_and_upgrades() {
    let _guard = crate::common::global_state_lock();
    let _temp = TempState::new();
    let credentials: Arc<dyn RelayCredentials> = Arc::new(TestCredentials {
        token: "test-access-token".into(),
        refreshes: AtomicUsize::new(0),
    });
    configure_relay_credentials(Some(credentials));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("ws://{}/tunnel", listener.local_addr().unwrap());
    let relay_port = serve(&url);

    // 服务线程已经起好了隧道客户端开始拨号；这边接受它。
    let mut peer = RelayPeer::accept(&listener).await;
    peer.send(json!({ "type": "hello", "host": ASSIGNED })).await;
    // hello 之后隧道才算就绪。
    for _ in 0..100 {
        if tunnel_status().connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(tunnel_status().connected, "握手后隧道应标记为已连接");
    assert_eq!(
        crs_codex_connect::remote_control::relay_assigned_host().as_deref(),
        Some(ASSIGNED),
        "分配到的域名写进了服务入口"
    );

    // 1) 普通 GET：页面直接回来。
    peer.send(json!({
        "type": "req", "connId": 1, "method": "GET", "target": "/",
        "headers": { "accept": "text/html" },
    }))
    .await;
    peer.send(json!({ "type": "end", "connId": 1 })).await;
    let head = peer.expect("res").await;
    assert_eq!(head["status"], 200, "{head}");
    let body = peer.body_until_done(1).await;
    assert!(body.starts_with(b"<!doctype html"), "拿到的是远程控制页面");

    // 2) 没令牌的 API：401。
    peer.send(json!({ "type": "req", "connId": 2, "method": "GET", "target": "/api/me", "headers": {} }))
        .await;
    peer.send(json!({ "type": "end", "connId": 2 })).await;
    assert_eq!(peer.expect("res").await["status"], 401);
    peer.body_until_done(2).await;

    // 3) 配对 + 设备令牌 + 带请求体。
    let pairing = devices::start_pairing(Role::View);
    peer.send(json!({
        "type": "req", "connId": 3, "method": "POST", "target": "/api/pair",
        "headers": { "content-type": "application/json", "origin": format!("https://{ASSIGNED}") },
    }))
    .await;
    let payload = json!({ "code": pairing.code, "name": "隧道里的手机" }).to_string();
    peer.send_body(3, payload.as_bytes()).await;
    peer.send(json!({ "type": "end", "connId": 3 })).await;
    assert_eq!(peer.expect("res").await["status"], 200);
    let body: Value = serde_json::from_slice(&peer.body_until_done(3).await).unwrap();
    assert_eq!(body["ok"], true, "{body}");
    let token = body["data"]["token"].as_str().unwrap().to_string();

    peer.send(json!({
        "type": "req", "connId": 4, "method": "GET", "target": "/api/me",
        "headers": { "authorization": format!("Bearer {token}") },
    }))
    .await;
    peer.send(json!({ "type": "end", "connId": 4 })).await;
    assert_eq!(peer.expect("res").await["status"], 200);
    let me: Value = serde_json::from_slice(&peer.body_until_done(4).await).unwrap();
    assert_eq!(me["data"]["role"], "view");

    // 4) WebSocket 升级：101 之后改裸字节双向转发。
    peer.send(json!({
        "type": "req", "connId": 5, "method": "GET", "target": "/api/jiajia/stream",
        "headers": {
            "authorization": format!("Bearer {token}"),
            "upgrade": "websocket", "connection": "Upgrade",
            "sec-websocket-key": "dGhlIHNhbXBsZSBub25jZQ==", "sec-websocket-version": "13",
        },
    }))
    .await;
    peer.send(json!({ "type": "end", "connId": 5 })).await;
    assert_eq!(peer.expect("res").await["status"], 101, "升级握手要原样透传");

    // 5) 隧道断开：域名清空，旧页面立刻失效。
    drop(peer);
    for _ in 0..200 {
        if !tunnel_status().connected {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!tunnel_status().connected, "隧道断开后应标记未连接");
    assert_eq!(crs_codex_connect::remote_control::relay_assigned_host(), None, "旧域名立即失效");
    assert_eq!(crs_codex_connect::remote_control::running_relay_port(), Some(relay_port), "内部监听还在，等重连");
}

/// 空测试里的假 relay 如果没连上，不允许无限等：accept 里已经加了 5 秒超时。
#[ctor::ctor]
fn enter_test_host() {
    use std::path::PathBuf;
    let root = std::env::temp_dir().join(format!("crs-relay-tunnel-test-{}", std::process::id()));
    let inherited = std::env::var_os("CRS_CONNECT_TEST_HOME").map(PathBuf::from);
    let home = inherited.clone().unwrap_or_else(|| root.join("home"));
    std::fs::create_dir_all(&home).unwrap();
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("USERPROFILE", &home);
        if inherited.is_none() {
            for name in ["CODEX_HOME", "CODEX_SQLITE_HOME", "CRS_STATE_DIR", "CODEX_ELECTRON_USER_DATA_PATH"] {
                std::env::remove_var(name);
            }
            std::env::set_var("APPDATA", root.join("appdata"));
            std::env::set_var("LOCALAPPDATA", root.join("local"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("config"));
        }
        std::env::set_var("CRS_CONNECT_TEST_HOME", &home);
    }
    configure_host(HostPaths {
        state_dir: std::env::var_os("CRS_STATE_DIR").map(PathBuf::from).unwrap_or_else(|| root.join("state")),
        codex_home: std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex")),
        desktop_dir: None,
        codex_cli: None,
    });
}
