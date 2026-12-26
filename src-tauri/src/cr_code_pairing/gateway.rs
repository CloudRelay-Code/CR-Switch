use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use reqwest::{header::HeaderValue, Client};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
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
const BIN: &str = if cfg!(windows) {
    "cr-code.exe"
} else {
    "cr-code"
};

pub fn binary(resource_dir: Option<&Path>) -> Result<PathBuf, Error> {
    if let Some(resources) = resource_dir.and_then(|p| p.canonicalize().ok()) {
        if let Ok(path) = resources.join("cr-code").join(BIN).canonicalize() {
            if path.starts_with(&resources) && path.is_file() {
                return Ok(path);
            }
            return Err("安装包内的 CR-Code 路径无效");
        }
    }
    #[cfg(debug_assertions)]
    if let Some(value) = std::env::var_os("CR_CODE_GATEWAY_BIN") {
        let path = Path::new(&value);
        if path.is_absolute() && path.is_file() {
            return path.canonicalize().map_err(|_| "无法读取开发用 CR-Code");
        }
        return Err("CR_CODE_GATEWAY_BIN 必须指向受信任的绝对文件路径");
    }
    Err("安装包缺少 CR-Code 网关")
}

fn private_home(home: &Path) -> Result<(), Error> {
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

pub fn paths(app: &AppHandle) -> Result<(PathBuf, PathBuf), Error> {
    let path = binary(app.path().resource_dir().ok().as_deref())?;
    let home = runtime_home(|| app.path().app_local_data_dir())?;
    Ok((path, home))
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

struct Endpoint {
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

    async fn verified(&self) -> bool {
        read_descriptor(&self.home, self.descriptor.identity.pid)
            .await
            .as_ref()
            == Some(&self.descriptor)
            && self.online().await
    }

    async fn pair(&self, rendezvous: bool) -> Result<Pairing, Error> {
        if !self.verified().await {
            return Err(NOT_READY);
        }
        let mut token =
            HeaderValue::from_str(&self.descriptor.local_token).map_err(|_| NOT_READY)?;
        token.set_sensitive(true);
        let response = self
            .client
            .post(self.url("/admin/pairing"))
            .header("x-niuma-local-token", token)
            .json(
                &serde_json::json!({ "rendezvous": rendezvous, "ttl_seconds": 90, "relay": true }),
            )
            .send()
            .await
            .map_err(|_| "CR-Code 配对请求失败")?;
        if !response.status().is_success() {
            return Err("CR-Code 无法创建可用的配对会话");
        }
        let reply: PairingReply = response.json().await.map_err(|_| "CR-Code 配对响应无效")?;
        if reply.pairing_token.is_empty() {
            return Err("CR-Code 返回了空配对口令");
        }
        Ok(Pairing {
            pairing_token: reply.pairing_token,
            code: reply.rendezvous_code,
            expires_at: reply.rendezvous_expires_at.or(reply.expires_at),
        })
    }
}

#[derive(Deserialize)]
struct PairingReply {
    pairing_token: String,
    rendezvous_code: Option<String>,
    rendezvous_expires_at: Option<String>,
    expires_at: Option<String>,
}

#[derive(Serialize)]
pub struct Pairing {
    pub(super) pairing_token: String,
    code: Option<String>,
    expires_at: Option<String>,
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
    endpoint: Arc<Endpoint>,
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

    pub fn pairing(
        &self,
        rendezvous: bool,
    ) -> impl std::future::Future<Output = Result<Pairing, Error>> + 'static {
        let endpoint = self.endpoint.clone();
        let mut stopped = self.stopped.clone();
        async move {
            tokio::select! {
                biased;
                _ = stopped.wait_for(|v| *v) => Err(EXITED),
                result = endpoint.pair(rendezvous) => result,
            }
        }
    }

    pub async fn stop(self) {
        drop(self.stop);
        let _ = self.supervisor.await;
    }
}
