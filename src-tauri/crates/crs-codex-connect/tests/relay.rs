//! CloudRelay 公网入口：内部回环监听 + 分配域名的 Host/Origin/令牌校验。
//!
//! 隧道本身（WSS 拨号、帧转发）在本阶段之后的 relay 客户端里覆盖；这里只验证入口本身：
//! relay 把请求转进来之后，服务端按「只认分配到的那个域名、只认设备令牌」把关。

use crs_codex_connect::{HostPaths, configure_host};
mod common;

use crs_codex_connect::remote_control::devices::{self, Role};
use crs_codex_connect::remote_control::server::relay_host_allowed;
use crs_codex_connect::remote_control::{
    ListenOptions, RelayOptions, generate_token, set_relay_assigned_host, start_with,
};
use serde_json::Value;

const ASSIGNED: &str = "abc123.remote.cloudrelay.cn";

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
        crs_codex_connect::remote_control::stop();
        crs_codex_connect::remote_control::set_state_path_for_tests(None);
    }
}

#[test]
fn relay_host_must_match_the_assigned_domain_exactly() {
    assert!(relay_host_allowed(Some(ASSIGNED), ASSIGNED));
    assert!(
        relay_host_allowed(Some("ABC123.Remote.CloudRelay.CN"), ASSIGNED),
        "域名大小写不敏感"
    );
    assert!(!relay_host_allowed(None, ASSIGNED), "没有 Host 一律拒绝");
    assert!(
        !relay_host_allowed(Some(ASSIGNED), ""),
        "还没分配域名时什么都不放行"
    );
    assert!(
        !relay_host_allowed(Some("evil.example"), ASSIGNED),
        "别的域名指向本机就是 DNS 重绑定"
    );
    assert!(!relay_host_allowed(
        Some("abc123.remote.cloudrelay.cn.evil.example"),
        ASSIGNED
    ));
    assert!(
        !relay_host_allowed(Some("other.remote.cloudrelay.cn"), ASSIGNED),
        "只认分配到的那个子域"
    );
    assert!(
        !relay_host_allowed(Some("127.0.0.1:57360"), ASSIGNED),
        "TLS 在 Caddy 终止，Host 不带端口"
    );
}

/// 公网入口的完整鉴权矩阵：Host 421、Origin 403、主令牌 401、未配对 401、
/// 设备令牌按角色放行、加加工具口一律 401、握手复位域名后旧页面立刻失效。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn relay_entry_serves_the_assigned_domain_to_paired_devices_only() {
    let _guard = crate::common::global_state_lock();
    let _temp = TempState::new();
    let free_port = || {
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let port = free_port();
    let token = generate_token();
    tokio::task::block_in_place(|| {
        start_with(ListenOptions {
            port,
            token: token.clone(),
            lan: None,
            relay: Some(RelayOptions {
                origin_host: "remote.cloudrelay.cn".into(),
            }),
        })
        .unwrap()
    });
    let relay_port =
        crs_codex_connect::remote_control::running_relay_port().expect("公网入口随公网开关启动");

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://127.0.0.1:{relay_port}");
    let request = |method: reqwest::Method, path: &str| {
        client
            .request(method, format!("{base}{path}"))
            .header("Host", ASSIGNED.to_string())
    };
    let get = |path: &str, bearer: &str| {
        request(reqwest::Method::GET, path)
            .bearer_auth(bearer)
            .send()
    };

    // 握手之前还没有域名：什么都不认。
    assert_eq!(
        get("/", "").await.unwrap().status(),
        421,
        "隧道还没握手时域名未知，不能放行任何请求"
    );
    assert_eq!(
        crs_codex_connect::remote_control::relay_assigned_host(),
        None
    );

    set_relay_assigned_host(ASSIGNED);
    assert_eq!(
        crs_codex_connect::remote_control::relay_assigned_host().as_deref(),
        Some(ASSIGNED)
    );

    let page = get("/", "").await.unwrap();
    assert_eq!(page.status(), 200);
    let csp = page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(
        csp.contains(&format!("wss://{ASSIGNED}")),
        "CSP 的 connect-src 要指向公网域名：{csp}"
    );

    let evil = |host: &str| {
        client
            .get(format!("{base}/"))
            .header("Host", host.to_string())
            .send()
    };
    assert_eq!(
        evil("evil.example").await.unwrap().status(),
        421,
        "Host 不是分配到的域名"
    );
    assert_eq!(
        evil(&format!("{ASSIGNED}:443")).await.unwrap().status(),
        421,
        "Host 不带端口"
    );
    assert_eq!(
        evil("other.remote.cloudrelay.cn").await.unwrap().status(),
        421,
        "只认分配到的子域"
    );
    assert_eq!(
        get("/api/me", &token).await.unwrap().status(),
        401,
        "公网入口不认主令牌"
    );
    assert_eq!(
        get("/api/me", &generate_token()).await.unwrap().status(),
        401,
        "未配对的令牌"
    );

    // 配对：公网入口能直接扫码。
    let pairing = devices::start_pairing(Role::View);
    let paired: Value = client
        .post(format!("{base}/api/pair"))
        .header("Host", ASSIGNED)
        .json(&serde_json::json!({ "code": pairing.code, "name": "测试手机" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(paired["ok"], true, "{paired}");
    let device_token = paired["data"]["token"].as_str().unwrap().to_string();
    let device_id = paired["data"]["device"]["id"].as_str().unwrap().to_string();

    let me: Value = get("/api/me", &device_token)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["data"]["role"], "view");
    assert_eq!(me["data"]["kind"], "device");
    let thread = uuid::Uuid::new_v4();
    let interrupt = request(
        reqwest::Method::POST,
        &format!("/api/threads/{thread}/interrupt"),
    )
    .bearer_auth(&device_token)
    .send()
    .await
    .unwrap();
    assert_eq!(interrupt.status(), 403, "只读设备不能停止会话");

    let cross = client
        .get(format!("{base}/api/me"))
        .header("Host", ASSIGNED)
        .bearer_auth(&device_token)
        .header("Origin", "https://evil.example")
        .send()
        .await
        .unwrap();
    assert_eq!(cross.status(), 403, "跨站 Origin 一律拒绝");
    let same = client
        .get(format!("{base}/api/me"))
        .header("Host", ASSIGNED)
        .bearer_auth(&device_token)
        .header("Origin", format!("https://{ASSIGNED}"))
        .send()
        .await
        .unwrap();
    assert_eq!(same.status(), 200, "同源请求放行");

    let jiajia = request(reqwest::Method::POST, "/api/jiajia/tool")
        .bearer_auth(&device_token)
        .json(&serde_json::json!({ "name": "get_status", "arguments": {} }))
        .send()
        .await
        .unwrap();
    assert_eq!(jiajia.status(), 401, "加加的工具口只认本机入口和专用令牌");

    // relay 在隧道里写了真实来源：设备列表里记的是手机的公网地址，而不是隧道的 127.0.0.1。
    let me = client
        .get(format!("{base}/api/me"))
        .header("Host", ASSIGNED)
        .bearer_auth(&device_token)
        .header("X-Forwarded-For", "203.0.113.9, 10.0.0.1")
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), 200);
    let devices = crs_codex_connect::remote_control::devices::list();
    assert_eq!(devices[0].last_address.as_deref(), Some("203.0.113.9"), "取链路上第一个（最靠近客户端的）地址");
    let me = client
        .get(format!("{base}/api/me"))
        .header("Host", ASSIGNED)
        .bearer_auth(&device_token)
        .header("X-Forwarded-For", "not-an-ip")
        .send()
        .await
        .unwrap();
    assert_eq!(me.status(), 200, "解析不了的来源不拦请求，只是不记录");
    assert_eq!(
        crs_codex_connect::remote_control::devices::list()[0].last_address.as_deref(),
        Some("203.0.113.9"),
        "无效来源不覆盖上一次"
    );

    // 隧道断开（域名复位）后，旧页面与旧请求立刻失效。
    set_relay_assigned_host("");
    assert_eq!(get("/api/me", &device_token).await.unwrap().status(), 421);

    devices::revoke(&device_id).unwrap();
    tokio::task::block_in_place(crs_codex_connect::remote_control::stop);
    assert_eq!(
        crs_codex_connect::remote_control::running_relay_port(),
        None
    );
}

/// 只开了公网入口时也能开始配对（以前只有局域网入口能配对）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pairing_works_with_only_the_relay_entry_running() {
    let _guard = crate::common::global_state_lock();
    let _temp = TempState::new();
    let free_port = || {
        std::net::TcpListener::bind(("127.0.0.1", 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };
    let port = free_port();
    tokio::task::block_in_place(|| {
        start_with(ListenOptions {
            port,
            token: generate_token(),
            lan: None,
            relay: Some(RelayOptions {
                origin_host: "remote.cloudrelay.cn".into(),
            }),
        })
        .unwrap()
    });
    let status = crs_codex_connect::remote_control::start_pairing("view").unwrap();
    assert_eq!(status["pairing"]["role"], "view");
    assert!(
        status["pairing"]["links"]
            .as_array()
            .is_some_and(|links| links.is_empty()),
        "还没握手，没有可扫的地址"
    );
    crs_codex_connect::remote_control::cancel_pairing();
    tokio::task::block_in_place(crs_codex_connect::remote_control::stop);
}
