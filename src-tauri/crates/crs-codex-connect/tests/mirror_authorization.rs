use crs_codex_connect::remote_control::{self as remote, devices};
use crs_codex_connect::{
    HostPaths, bind_desktop_target, configure_host, set_desktop_port, set_management_visible,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{WebSocketStream, accept_async, tungstenite::Message};

mod common;

async fn serve_codex_page(listener: TcpListener) -> WebSocketStream<TcpStream> {
    let (stream, _) = listener.accept().await.unwrap();
    accept_async(stream).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn downgrade_and_management_panel_stop_live_mirror_input_and_frames() {
    let temp = tempfile::tempdir().unwrap();
    configure_host(HostPaths {
        state_dir: temp.path().join("state"),
        codex_home: temp.path().join("home"),
        desktop_dir: None,
        codex_cli: None,
    });
    let master = remote::generate_token();
    tokio::task::block_in_place(|| remote::start(0, &master)).unwrap();
    let port = remote::running_port().unwrap();
    let pairing = devices::start_pairing(devices::Role::Full);
    let (device, token) = devices::redeem(&pairing.code, "测试手机").unwrap();
    for protect_panel in [false, true] {
        devices::set_role(&device.id, devices::Role::Full).unwrap();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        bind_desktop_target(
            listener.local_addr().unwrap().port(),
            "main".into(),
            std::sync::Arc::new(|peer| peer.ip().is_loopback()),
        );
        set_management_visible(false);
        let page = tokio::spawn(serve_codex_page(listener));
        let (mut phone, _) = tokio_tungstenite::connect_async(format!(
            "ws://127.0.0.1:{port}/api/mirror?token={token}"
        ))
        .await
        .unwrap();
        let mut codex = tokio::time::timeout(Duration::from_secs(3), page)
            .await
            .unwrap()
            .unwrap();
        let ready = phone.next().await.unwrap().unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(ready.to_text().unwrap()).unwrap()["type"],
            "ready"
        );
        let input =
            |text: &str| Message::Text(json!({"type":"text","text":text}).to_string().into());
        phone.send(input("allowed")).await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(Ok(message)) = codex.next().await {
                if message.to_text().unwrap().contains("allowed") {
                    return;
                }
            }
            panic!("授权输入没有到达 Codex");
        })
        .await
        .unwrap();
        if protect_panel {
            set_management_visible(true);
        } else {
            devices::set_role(&device.id, devices::Role::View).unwrap();
        }
        let _ = phone.send(input("blocked-input")).await;
        let _=codex.send(Message::Text(json!({"method":"Page.screencastFrame","params":{
            "data":"cHJpdmF0ZQ==","sessionId":3,"metadata":{"deviceWidth":32,"deviceHeight":64}
        }}).to_string().into())).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(Ok(message)) = phone.next().await {
                assert!(!message.is_binary(), "管理画面或已降级设备收到了屏幕帧");
                if message.is_close() {
                    break;
                }
            }
            while let Some(Ok(message)) = codex.next().await {
                if message.is_close() {
                    break;
                }
                let text = message.to_text().unwrap();
                assert!(
                    !text.contains("blocked-input"),
                    "设备授权变化后的输入到达了桌面"
                );
                if text.contains("Page.stopScreencast") {
                    break;
                }
            }
        })
        .await
        .unwrap();
    }
    devices::set_role(&device.id, devices::Role::Full).unwrap();
    let impostor = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    bind_desktop_target(
        impostor.local_addr().unwrap().port(),
        "main".into(),
        std::sync::Arc::new(|_| false),
    );
    set_management_visible(false);
    let (mut phone, _) =
        tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/api/mirror?token={token}"))
            .await
            .unwrap();
    let (mut other, _) = impostor.accept().await.unwrap();
    use tokio::io::AsyncReadExt;
    let mut bytes = [0u8; 32];
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), other.read(&mut bytes))
            .await
            .unwrap()
            .unwrap(),
        0,
        "归属校验失败后不能发送握手数据"
    );
    assert_eq!(
        serde_json::from_str::<Value>(phone.next().await.unwrap().unwrap().to_text().unwrap())
            .unwrap()["type"],
        "error"
    );
    set_desktop_port(None);
    tokio::task::block_in_place(remote::stop);
}
