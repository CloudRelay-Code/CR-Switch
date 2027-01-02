use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use reqwest::{header::HeaderValue, Client};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use uuid::Uuid;

use super::bridge::Bridge;

type Error = &'static str;
const NOT_READY: Error = "CR-Code 尚未就绪或实例身份已改变";
const EXITED: Error = "CR-Code 已停止";
const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const START_TIMEOUT: Duration = Duration::from_secs(20);
pub(super) fn private_home(home: &Path) -> Result<(), Error> {
    let mut dirs = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dirs.mode(0o700);
    }
    dirs.recursive(true)
        .create(home)
        .map_err(|_| "无法创建 CR-Code 专用数据目录")
}

pub(super) fn runtime_home(
    app_data: impl FnOnce() -> tauri::Result<PathBuf>,
) -> Result<PathBuf, Error> {
    let root = match crate::config::test_home_override() {
        Some(root) => root,
        None => app_data().map_err(|_| "无法定位应用数据目录")?,
    };
    // The child's current directory is this home. Resolve relative test overrides before spawning.
    Ok(std::path::absolute(root)
        .map_err(|_| "无法定位应用数据目录")?
        .join("mobile-control")
        .join("cr-code"))
}

fn local_client() -> Result<Client, Error> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "无法连接本机 CR-Code")
}

#[derive(Deserialize, PartialEq, Eq)]
struct Identity {
    listen: SocketAddr,
    pid: u32,
    instance_id: String,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Descriptor {
    #[serde(flatten)]
    identity: Identity,
    local_token: String,
}

async fn read_descriptor(home: &Path, pid: u32) -> Option<Descriptor> {
    let data = tokio::fs::read(home.join("gateway.local.json"))
        .await
        .ok()?;
    let descriptor: Descriptor = serde_json::from_slice(&data).ok()?;
    let id = &descriptor.identity;
    if id.pid != pid
        || id.listen.ip() != Ipv4Addr::LOCALHOST
        || id.listen.port() == 0
        || Uuid::parse_str(&id.instance_id).is_err()
        || descriptor.local_token.is_empty()
    {
        return None;
    }
    let instance = tokio::fs::read_to_string(home.join("gateway.instance"))
        .await
        .ok()?;
    (instance.trim() == id.instance_id).then_some(descriptor)
}

#[derive(Deserialize)]
struct Health {
    ok: bool,
}

pub(super) struct Endpoint {
    home: PathBuf,
    descriptor: Descriptor,
    client: Client,
}

impl Endpoint {
    fn url(&self, route: &str) -> String {
        format!("http://{}{route}", self.descriptor.identity.listen)
    }

    async fn online(&self) -> bool {
        async fn probe<T: serde::de::DeserializeOwned>(client: &Client, url: String) -> Option<T> {
            let response = client.get(url).timeout(PROBE_TIMEOUT).send().await.ok()?;
            if !response.status().is_success() {
                return None;
            }
            response.json().await.ok()
        }
        let (health, info) = tokio::join!(
            probe::<Health>(&self.client, self.url("/health")),
            probe::<Identity>(&self.client, self.url("/gateway/info")),
        );
        health.is_some_and(|h| h.ok) && info.as_ref() == Some(&self.descriptor.identity)
    }

    pub async fn verified(&self) -> bool {
        read_descriptor(&self.home, self.descriptor.identity.pid)
            .await
            .as_ref()
            == Some(&self.descriptor)
            && self.online().await
    }

    async fn admin(
        &self,
        method: reqwest::Method,
        route: &str,
    ) -> Result<reqwest::RequestBuilder, Error> {
        if !self.verified().await {
            return Err(NOT_READY);
        }
        let mut token =
            HeaderValue::from_str(&self.descriptor.local_token).map_err(|_| NOT_READY)?;
        token.set_sensitive(true);
        Ok(self
            .client
            .request(method, self.url(route))
            .header("x-niuma-local-token", token))
    }

    pub async fn devices(&self) -> Result<Vec<Device>, Error> {
        let devices: Vec<Device> = self
            .admin(reqwest::Method::GET, "/devices")
            .await?
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| NOT_READY)?
            .json()
            .await
            .map_err(|_| NOT_READY)?;
        Ok(devices
            .into_iter()
            .filter(|d| d.status == "active")
            .collect())
    }

    pub async fn revoke(&self, id: &str) -> Result<(), Error> {
        let id = Uuid::parse_str(id).map_err(|_| "设备编号无效")?;
        self.admin(reqwest::Method::DELETE, &format!("/devices/{id}"))
            .await?
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| "无法解除配对")?;
        Ok(())
    }

    pub async fn pair(&self) -> Result<Pairing, Error> {
        let reply: Pairing = self
            .admin(reqwest::Method::POST, "/admin/pairing")
            .await?
            .json(&serde_json::json!({ "rendezvous": false, "ttl_seconds": 90, "relay": true }))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| "CR-Code 无法创建配对会话")?
            .json()
            .await
            .map_err(|_| NOT_READY)?;
        if reply.token.is_empty() || reply.expires_at <= Utc::now() {
            return Err(NOT_READY);
        }
        Ok(reply)
    }
}

// The WebView never receives device keys, gateway addresses or local admin tokens.
#[derive(Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct Device {
    #[serde(rename(deserialize = "device_id"))]
    id: String,
    #[serde(rename(deserialize = "display_name"))]
    name: String,
    paired_at: DateTime<Utc>,
    #[serde(skip_serializing)]
    status: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all(serialize = "camelCase"))]
pub struct Pairing {
    #[serde(rename(deserialize = "pairing_token"))]
    pub(super) token: String,
    expires_at: DateTime<Utc>,
}

struct ChildTree {
    handle: Box<dyn ChildWrapper>,
    reaped: bool,
}

impl Drop for ChildTree {
    fn drop(&mut self) {
        // A cancelled launch or supervisor must also close its process group / Job Object.
        if !self.reaped {
            let _ = self.handle.start_kill();
        }
    }
}

impl ChildTree {
    async fn terminate(mut self) {
        #[cfg(unix)]
        if self.handle.signal(libc::SIGTERM).is_ok()
            && matches!(
                tokio::time::timeout(Duration::from_secs(4), self.handle.wait()).await,
                Ok(Ok(_))
            )
        {
            self.reaped = true;
            return;
        }
        let _ = self.handle.start_kill();
        self.reaped = self.handle.wait().await.is_ok();
    }
}

async fn clear_runtime(home: &Path, pid: u32) {
    // Windows terminates the Job Object without running the gateway's Unix signal handler.
    // Never remove another process's descriptor, and keep the database and device identity.
    if read_descriptor(home, pid).await.is_some()
        && tokio::fs::read_to_string(home.join("gateway.pid"))
            .await
            .ok()
            .and_then(|p| p.trim().parse::<u32>().ok())
            == Some(pid)
    {
        for name in ["gateway.local.json", "gateway.instance", "gateway.pid"] {
            let _ = tokio::fs::remove_file(home.join(name)).await;
        }
    }
}

async fn spawn(path: &Path, home: &Path, bridge: &Bridge) -> Result<ChildTree, Error> {
    let mut command = Command::new(path);
    command
        .args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--no-rendezvous",
            "--db",
        ])
        .arg(home.join("gateway.sqlite"))
        .current_dir(home)
        .env("CR_CODE_HOME", home)
        .env("CR_SWITCH_BRIDGE_URL", &bridge.url)
        .env_remove("CR_SWITCH_BRIDGE_TOKEN")
        .env_remove("CR_CODE_NPM_UPDATES")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    {
        let mut flags = process_wrap::tokio::CreationFlags(Default::default());
        flags.0 .0 = 0x0800_0000; // CREATE_NO_WINDOW
        command.wrap(flags).wrap(process_wrap::tokio::JobObject);
    }
    #[cfg(unix)]
    command.wrap(process_wrap::tokio::ProcessGroup::leader());
    let mut child = ChildTree {
        handle: command.spawn().map_err(|_| "无法启动 CR-Code 网关")?,
        reaped: false,
    };
    let mut stdin = child
        .handle
        .stdin()
        .take()
        .ok_or("无法打开 CR-Code 专用输入")?;
    let line = format!("{}\n", bridge.token());
    stdin.write_all(line.as_bytes()).await.map_err(|_| EXITED)?;
    stdin.flush().await.map_err(|_| EXITED)?;
    drop(stdin);
    Ok(child)
}

pub struct Session {
    pub(super) endpoint: Arc<Endpoint>,
    stopped: watch::Receiver<bool>,
    stop: oneshot::Sender<()>,
    supervisor: JoinHandle<()>,
}

impl Session {
    pub async fn start(
        path: PathBuf,
        home: PathBuf,
        mut bridge: Bridge,
        mut closing: watch::Receiver<bool>,
    ) -> Result<Self, Error> {
        if *closing.borrow() {
            return Err(EXITED);
        }
        private_home(&home)?;
        let client = local_client()?;
        let mut child = spawn(&path, &home, &bridge).await?;
        let pid = child.handle.id().ok_or(EXITED)?;
        let (stop, requested) = oneshot::channel();
        let (ended, mut stopped) = watch::channel(false);
        let runtime_home = home.clone();
        let supervisor = tokio::spawn(async move {
            tokio::select! {
                // Monitor the gateway itself, even if an AI CLI in the job is still running.
                _ = child.handle.inner_mut().wait() => {},
                _ = requested => {},
                _ = closing.changed() => {},
            }
            bridge.revoke();
            ended.send_replace(true);
            child.terminate().await;
            clear_runtime(&runtime_home, pid).await;
            bridge.close().await;
        });
        let ready = async {
            loop {
                if let Some(descriptor) = read_descriptor(&home, pid).await {
                    let endpoint = Endpoint {
                        home: home.clone(),
                        descriptor,
                        client: client.clone(),
                    };
                    if endpoint.online().await {
                        return endpoint;
                    }
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
        };
        let endpoint = tokio::select! {
            biased;
            _ = stopped.wait_for(|v| *v) => Err(EXITED),
            result = tokio::time::timeout(START_TIMEOUT, ready) => result.map_err(|_| NOT_READY),
        };
        match endpoint {
            Ok(endpoint) => Ok(Session {
                endpoint: Arc::new(endpoint),
                stopped,
                stop,
                supervisor,
            }),
            Err(error) => {
                drop(stop);
                let _ = supervisor.await;
                Err(error)
            }
        }
    }

    pub async fn running(&self) -> bool {
        !*self.stopped.borrow() && self.endpoint.verified().await && !*self.stopped.borrow()
    }

    pub async fn stop(self) {
        drop(self.stop);
        let _ = self.supervisor.await;
    }
}
