use crs_codex_connect::settings::{BackendSettings, SettingsStore};
use crs_codex_connect::{HostPaths, configure_host, request, restore, shutdown};
use serde_json::{Value, json};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use wiremock::{
    Mock, MockServer, Request, ResponseTemplate,
    matchers::{method, path, query_param},
};

mod common;

async fn call(action: &str) -> Value {
    request("/weixin-connect", json!({"action":action}), false)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn current_qr_alone_installs_credentials_restores_polling_and_shuts_down() {
    let temp = tempfile::tempdir().unwrap();
    configure_host(HostPaths {
        state_dir: temp.path().join("state"),
        codex_home: temp.path().join("home"),
        desktop_dir: None,
        codex_cli: None,
    });
    let server = MockServer::start().await;
    let uri = server.uri();
    let count = AtomicUsize::new(0);
    Mock::given(method("GET")).and(path("/ilink/bot/get_bot_qrcode")).respond_with(move |_:&Request|{
        let n=count.fetch_add(1,Ordering::SeqCst);
        ResponseTemplate::new(200).set_body_json(json!({"qrcode":format!("qr-{n}"),"qrcode_img_content":format!("https://example.invalid/scan/{n}")}))
    }).mount(&server).await;
    let old_poll = Arc::new(tokio::sync::Notify::new());
    let notified = Arc::clone(&old_poll);
    Mock::given(method("GET")).and(path("/ilink/bot/get_qrcode_status")).and(query_param("qrcode","qr-0"))
        .respond_with(move |_:&Request| {
            notified.notify_one();
            ResponseTemplate::new(200).set_delay(Duration::from_millis(300)).set_body_json(json!({
                "status":"confirmed","bot_token":"stale-token","ilink_bot_id":"stale","ilink_user_id":"old-owner"
            }))
        }).mount(&server).await;
    Mock::given(method("GET")).and(path("/ilink/bot/get_qrcode_status")).and(query_param("qrcode","qr-1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status":"confirmed","bot_token":"current-token","ilink_bot_id":"current","ilink_user_id":"current-owner"
        }))).mount(&server).await;
    Mock::given(method("POST"))
        .and(path("/ilink/bot/getupdates"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(100))
                .set_body_json(json!({"ret":0,"msgs":[]})),
        )
        .mount(&server)
        .await;
    SettingsStore::default()
        .save(&BackendSettings {
            weixin_connect_enabled: true,
            weixin_connect_token: "previous-secret".into(),
            weixin_connect_account_id: "previous".into(),
            weixin_connect_allow_from: "previous-owner".into(),
            weixin_connect_linked_user_id: "previous-owner".into(),
            weixin_connect_base_url: uri.clone(),
            weixin_connect_work_dir: temp.path().display().to_string(),
            weixin_connect_allow_outbound_attachments: true,
            ..BackendSettings::default()
        })
        .unwrap();
    restore();
    async fn wait_for_update(server: &MockServer, token: &str) {
        let auth = format!("Bearer {token}");
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if server.received_requests().await.unwrap().iter().any(|r| {
                    r.url.path().ends_with("/getupdates")
                        && r.headers.get("authorization").and_then(|h| h.to_str().ok())
                            == Some(&auth)
                }) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
    wait_for_update(&server, "previous-secret").await;
    assert_eq!(call("qrStart").await["qrStatus"], "wait");
    let stale = tokio::spawn(call("qrStatus"));
    tokio::time::timeout(Duration::from_secs(2), old_poll.notified())
        .await
        .unwrap();
    assert_eq!(call("qrStart").await["qrStatus"], "wait");
    let current = call("qrStatus").await;
    assert_eq!(current["qrStatus"], "confirmed", "{current}");
    assert_eq!(stale.await.unwrap()["qrStatus"], "missing");
    let settings = SettingsStore::default().load().unwrap();
    assert_eq!(settings.weixin_connect_account_id, "current");
    assert_eq!(settings.weixin_connect_linked_user_id, "current-owner");
    assert_eq!(settings.weixin_connect_allow_from, "current-owner");
    assert_eq!(settings.weixin_connect_token, "current-token");
    assert!(
        !settings.weixin_connect_allow_outbound_attachments,
        "新账号需要重新授权外发工作区附件"
    );
    wait_for_update(&server, "current-token").await;
    assert!(!server.received_requests().await.unwrap().iter().any(|r| {
        r.headers.get("authorization").and_then(|h| h.to_str().ok()) == Some("Bearer stale-token")
    }));
    for manager_action in ["advancedState", "saveAdvanced"] {
        assert!(
            request(
                "/weixin-connect",
                json!({"action":manager_action,"settings":{}}),
                false
            )
            .await
            .is_err()
        );
    }
    let advanced = request("/weixin-connect", json!({"action":"advancedState"}), true)
        .await
        .unwrap();
    assert_eq!(advanced["advanced"]["hasToken"], true);
    assert_eq!(advanced["advanced"]["weixinConnectBaseUrl"], uri);
    for value in [current, advanced, call("state").await] {
        assert!(!value.to_string().contains("current-token"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(temp.path().join("state/settings.json"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
    shutdown().await;
    assert_eq!(call("state").await["connection"]["state"], "stopped");
    assert!(
        SettingsStore::default()
            .load()
            .unwrap()
            .weixin_connect_enabled
    );
}
