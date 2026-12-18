//! 隧道控制帧的容错：一个坏帧只影响它自己那一路。
//!
//! 这里对着一台假 relay 直接发原始帧，验证三件事：
//! - 未知控制帧、非 JSON 文本帧不再拆掉整条隧道（以前任何知道公网域名的人
//!   都能用一帧让入口下线）；
//! - 不合规的 `req` 只回一个 `close` 收掉那一路，其它在途请求不受影响；
//! - 同时存在的请求数有上限，超出的一路被拒绝而不是无限开任务。

use crs_codex_connect::remote_control::relay::{
    RelayCredentials, configure_relay_credentials, tunnel_status,
};
// common/host.rs 在测试进程启动时调用 crate::configure_host，这两个名字必须在 crate 根可见。
use crs_codex_connect::{HostPaths, configure_host};
use crs_codex_connect::remote_control::{ListenOptions, RelayOptions, generate_token, start_with};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

mod common;

const ASSIGNED: &str = "tunnel1.remote.cloudrelay.cn";
/// 与 `remote_control::relay::MAX_CONNECTIONS` 保持一致；集成测试读不到私有常量。
const CONNECTION_CAP: u32 = 64;

struct TestCredentials {
    token: String,
}

#[async_trait::async_trait]
impl RelayCredentials for TestCredentials {
    async fn access_token(&self) -> anyhow::Result<String> {
        Ok(self.token.clone())
    }
    async fn refresh(&self) -> anyhow::Result<()> {
        Err(anyhow::anyhow!("测试里不刷新"))
    }
}

struct TempState {
    _dir: tempfile::TempDir,
}

impl TempState {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        crs_codex_connect::remote_control::set_state_path_for_tests(Some(
            dir.path().join("remote-control.json"),
        ));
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

fn serve(relay_url: &str) -> u16 {
    let free_port =
        || std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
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

async fn accept(listener: &TcpListener) -> WebSocketStream<tokio::net::TcpStream> {
    let (stream, _) =
        tokio::time::timeout(Duration::from_secs(5), listener.accept()).await.unwrap().unwrap();
    tokio_tungstenite::accept_async(stream).await.unwrap()
}

async fn wait_connected() {
    for _ in 0..300 {
        if tunnel_status().connected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("隧道没有连上");
}

/// 读到指定 `type` 的控制帧为止（跳过心跳和别的帧）。
async fn expect(peer: &mut WebSocketStream<tokio::net::TcpStream>, kind: &str) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), peer.next())
            .await
            .expect("等帧超时")
            .expect("隧道已关闭")
            .expect("隧道读失败");
        if let Message::Text(text) = message {
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["type"] == kind {
                return value;
            }
        }
    }
}

/// 走完一轮普通请求，证明隧道还在正常服务。返回响应状态码。
async fn assert_still_serving(peer: &mut WebSocketStream<tokio::net::TcpStream>, id: u32) -> u16 {
    peer.send(Message::Text(
        json!({ "type": "req", "connId": id, "method": "GET", "target": "/", "headers": {} })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    peer.send(Message::Text(json!({ "type": "end", "connId": id }).to_string().into())).await.unwrap();
    let head = expect(peer, "res").await;
    let status = head["status"].as_u64().unwrap_or_default() as u16;
    loop {
        let message = tokio::time::timeout(Duration::from_secs(10), peer.next())
            .await
            .expect("等响应超时")
            .expect("隧道已关闭")
            .expect("隧道读失败");
        match message {
            Message::Text(text) => {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["type"] == "done" && value["connId"] == id {
                    break;
                }
            }
            Message::Close(_) => panic!("隧道被关闭"),
            _ => {}
        }
    }
    assert!(tunnel_status().connected, "一轮正常请求之后隧道应仍然连着");
    assert_eq!(
        crs_codex_connect::remote_control::relay_assigned_host().as_deref(),
        Some(ASSIGNED),
        "分配到的域名不该被清掉"
    );
    status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn malformed_frames_only_affect_their_own_connection() {
    let _guard = common::global_state_lock();
    let _temp = TempState::new();
    let credentials: Arc<dyn RelayCredentials> =
        Arc::new(TestCredentials { token: "test-access-token".into() });
    configure_relay_credentials(Some(credentials));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("ws://{}/tunnel", listener.local_addr().unwrap());
    let _ = serve(&url);
    let mut peer = accept(&listener).await;
    peer.send(Message::Text(json!({ "type": "hello", "host": ASSIGNED }).to_string().into()))
        .await
        .unwrap();
    wait_connected().await;

    // 未知控制帧：丢掉这一帧，隧道照常。
    peer.send(Message::Text(json!({ "type": "reload" }).to_string().into())).await.unwrap();
    assert_eq!(assert_still_serving(&mut peer, 1).await, 200, "未知帧之后隧道应照常服务");

    // 非 JSON 文本帧：同样只丢这一帧。
    peer.send(Message::Text("not json at all".into())).await.unwrap();
    assert_eq!(assert_still_serving(&mut peer, 2).await, 200, "非 JSON 帧之后隧道应照常服务");

    // 不合规的 req（方法带数字，桌面端规则只收大写字母）：只回一个 close 收掉这一路。
    peer.send(Message::Text(
        json!({ "type": "req", "connId": 3, "method": "GET2", "target": "/", "headers": {} })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let close = expect(&mut peer, "close").await;
    assert_eq!(close["connId"], 3, "不合规的 req 应只收掉它自己那一路: {close}");
    assert_eq!(assert_still_serving(&mut peer, 4).await, 200, "坏 req 之后隧道应照常服务");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn requests_past_the_concurrency_cap_are_refused_one_by_one() {
    let _guard = common::global_state_lock();
    let _temp = TempState::new();
    let credentials: Arc<dyn RelayCredentials> =
        Arc::new(TestCredentials { token: "test-access-token".into() });
    configure_relay_credentials(Some(credentials));
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("ws://{}/tunnel", listener.local_addr().unwrap());
    let _ = serve(&url);
    let mut peer = accept(&listener).await;
    peer.send(Message::Text(json!({ "type": "hello", "host": ASSIGNED }).to_string().into()))
        .await
        .unwrap();
    wait_connected().await;

    // 每个 req 都不发 end，于是每一路都停在“等请求体”的状态，占着一个名额。
    for id in 1..=CONNECTION_CAP {
        peer.send(Message::Text(
            json!({ "type": "req", "connId": id, "method": "GET", "target": "/", "headers": {} })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    }
    // 第 cap+1 路必须被单独拒绝，而不是把整条隧道带走。
    peer.send(Message::Text(
        json!({ "type": "req", "connId": CONNECTION_CAP + 1, "method": "GET", "target": "/", "headers": {} })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    let close = expect(&mut peer, "close").await;
    assert_eq!(
        close["connId"],
        CONNECTION_CAP + 1,
        "超出并发上限应只拒绝新来的这一路: {close}"
    );
    assert!(tunnel_status().connected, "拒绝一路之后隧道应仍然连着");

    // 收掉一路，让出一个名额，新的请求又能进来并得到响应。
    peer.send(Message::Text(json!({ "type": "close", "connId": 1 }).to_string().into())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(assert_still_serving(&mut peer, 100).await, 200, "让出名额后应恢复服务");
}
