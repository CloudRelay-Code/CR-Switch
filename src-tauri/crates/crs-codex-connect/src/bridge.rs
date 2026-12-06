use anyhow::Context;
use std::time::Duration;
use tokio_tungstenite::{client_async_with_config, tungstenite::protocol::WebSocketConfig};
const CDP_MAX_MESSAGE_BYTES: usize = 40 * 1024 * 1024;
const CDP_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
fn cdp_websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(CDP_MAX_MESSAGE_BYTES))
        .max_frame_size(Some(CDP_MAX_MESSAGE_BYTES))
}

pub(crate) async fn connect_cdp_websocket(
    port: u16,
) -> anyhow::Result<tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>> {
    let target = crate::host::desktop_target(port)?;
    let socket = tokio::time::timeout(
        CDP_CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)),
    )
    .await??;
    let peer = socket.local_addr()?;
    let verify = target.verify_peer.clone();
    anyhow::ensure!(
        tokio::task::spawn_blocking(move || verify(peer)).await?,
        "此连接不属于当前 Codex 桌面"
    );
    let current = crate::host::desktop_target(port)?;
    anyhow::ensure!(
        std::sync::Arc::ptr_eq(&current.verify_peer, &target.verify_peer),
        "Codex 桌面已更换"
    );
    let url = format!("ws://127.0.0.1:{port}/devtools/page/{}", target.target_id);
    let (websocket, _) = tokio::time::timeout(
        CDP_CONNECT_TIMEOUT,
        client_async_with_config(url, socket, Some(cdp_websocket_config())),
    )
    .await
    .context("连接 Codex 桌面主窗口超时")??;
    Ok(websocket)
}

/// Only the fixed Codex navigation message built from a parsed thread UUID uses this command.
pub(crate) async fn navigate_thread(port: u16, expression: &str) -> anyhow::Result<()> {
    use futures_util::{SinkExt, StreamExt};
    use serde_json::{Value, json};
    use tokio_tungstenite::tungstenite::Message;
    let mut socket = connect_cdp_websocket(port).await?;
    tokio::time::timeout(CDP_CONNECT_TIMEOUT, async {
        socket.send(Message::Text(json!({
            "id":1,"method":"Runtime.evaluate","params":{"expression":expression,"returnByValue":true}
        }).to_string().into())).await?;
        while let Some(message) = socket.next().await {
            if let Message::Text(text) = message? {
                let result: Value = serde_json::from_str(&text)?;
                if result["id"] == 1 {
                    anyhow::ensure!(result["error"].is_null() && result["result"]["exceptionDetails"].is_null(), "Codex 桌面拒绝打开会话");
                    return Ok::<(),anyhow::Error>(());
                }
            }
        }
        anyhow::bail!("Codex 桌面连接已关闭");
    }).await??;
    Ok(())
}
