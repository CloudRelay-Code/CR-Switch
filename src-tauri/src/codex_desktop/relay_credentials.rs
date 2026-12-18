//! CloudRelay 隧道凭证：把 CloudRelay 账号的 access token 交给远程控制的公网访问。
//!
//! 隧道客户端在独立 crate 里，通过 `RelayCredentials` 向宿主要令牌；这里用
//! `AppState.cloudrelay` 的实现填上。没登录时返回错误，隧道状态会提示去登录。

use std::sync::Arc;

use async_trait::async_trait;
use crs_codex_connect::remote_control::relay::RelayCredentials;
use tauri::Manager;

use crate::services::cloudrelay::{CloudRelayError, CloudRelayService};
use crate::AppState;

pub(crate) struct CloudRelayCredentials {
    app: tauri::AppHandle,
}

impl CloudRelayCredentials {
    /// 在应用启动时调用：把手头的 CloudRelay 服务交给隧道客户端。
    pub(crate) fn install(app: &tauri::AppHandle) {
        crs_codex_connect::remote_control::relay::configure_relay_credentials(Some(Arc::new(
            Self { app: app.clone() },
        )));
    }

    fn service(&self) -> Option<Arc<CloudRelayService>> {
        self.app
            .try_state::<AppState>()
            .map(|state| state.cloudrelay.clone())
    }
}

#[async_trait]
impl RelayCredentials for CloudRelayCredentials {
    async fn access_token(&self) -> anyhow::Result<String> {
        let service = self
            .service()
            .ok_or_else(|| anyhow::anyhow!("CR-Switch 尚未就绪"))?;
        service
            .current_access_token()
            .await
            .map_err(|error| anyhow::anyhow!("{}", explain(error)))
    }

    async fn refresh(&self) -> anyhow::Result<()> {
        let service = self
            .service()
            .ok_or_else(|| anyhow::anyhow!("CR-Switch 尚未就绪"))?;
        // 必须真的换一枚：relay 已经拒过一次，再拿同一枚去连只是重复一次 401。
        // current_access_token() 在令牌尚未临近过期时原样返回，等于什么都没做。
        service
            .force_refresh_access_token()
            .await
            .map(|_| ())
            .map_err(|error| anyhow::anyhow!("{}", explain(error)))
    }
}

/// CloudRelay 的错误码换成一句能直接显示在「公网访问」状态里的说明。
fn explain(error: CloudRelayError) -> &'static str {
    match error {
        CloudRelayError::SessionExpired | CloudRelayError::StaleSession => {
            "请先在 CR-Switch 登录 CloudRelay"
        }
        CloudRelayError::Network => "连不上 CloudRelay，请检查网络",
        CloudRelayError::RateLimited => "CloudRelay 请求过于频繁，请稍后再试",
        _ => "CloudRelay 登录状态异常，请在 CR-Switch 重新登录",
    }
}
