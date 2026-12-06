use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::{
    LazyLock, RwLock,
    atomic::{AtomicBool, AtomicU16, AtomicU64, Ordering},
};

#[derive(Debug, Clone)]
pub struct HostPaths {
    pub state_dir: PathBuf,
    pub codex_home: PathBuf,
    pub desktop_dir: Option<PathBuf>,
    pub codex_cli: Option<PathBuf>,
}

static PATHS: LazyLock<RwLock<Option<HostPaths>>> = LazyLock::new(|| RwLock::new(None));
static MANAGEMENT_VISIBLE: AtomicBool = AtomicBool::new(true);
static SURFACE_GENERATION: AtomicU64 = AtomicU64::new(1);
static MIRROR_CHANGE: LazyLock<tokio::sync::watch::Sender<u64>> =
    LazyLock::new(|| tokio::sync::watch::channel(0).0);
#[derive(Clone)]
pub(crate) struct DesktopTarget {
    pub port: u16,
    pub target_id: String,
    pub verify_peer: Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>,
}

static DESKTOP_TARGET: RwLock<Option<DesktopTarget>> = RwLock::new(None);
static DESKTOP_PORT: AtomicU16 = AtomicU16::new(0);

/// Called by CRS with its private device directory and the selected Codex installation.
pub fn configure_host(paths: HostPaths) {
    let mut host = PATHS.write().unwrap_or_else(|error| error.into_inner());
    *host = Some(paths);
}

pub(crate) fn configured() -> bool {
    PATHS
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .is_some()
}

pub(crate) fn paths() -> HostPaths {
    PATHS
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .clone()
        .expect("CR-Switch must configure the Codex host first")
}

pub(crate) fn state_dir() -> PathBuf {
    paths().state_dir
}
pub(crate) fn codex_home() -> PathBuf {
    paths().codex_home
}

/// The owner of the desktop process clears this binding when its verified instance ends.
pub fn set_desktop_port(port: Option<u16>) {
    let mut target = DESKTOP_TARGET
        .write()
        .unwrap_or_else(|error| error.into_inner());
    *target = None;
    let port = port.unwrap_or(0);
    if DESKTOP_PORT.swap(port, Ordering::AcqRel) != port {
        MANAGEMENT_VISIBLE.store(true, Ordering::Release);
        SURFACE_GENERATION.fetch_add(1, Ordering::AcqRel);
        notify_mirror_change();
    }
}

pub(crate) fn desktop_port() -> Option<u16> {
    let port = DESKTOP_PORT.load(Ordering::Acquire);
    (port != 0).then_some(port)
}

/// Called before presenting local management content and after clearing it on navigation.
pub fn set_management_visible(visible: bool) {
    if MANAGEMENT_VISIBLE.swap(visible, Ordering::AcqRel) != visible {
        SURFACE_GENERATION.fetch_add(1, Ordering::AcqRel);
        notify_mirror_change();
    }
}

pub(crate) fn mirror_surface() -> Option<u64> {
    let generation = SURFACE_GENERATION.load(Ordering::Acquire);
    (!MANAGEMENT_VISIBLE.load(Ordering::Acquire)).then_some(generation)
}

pub(crate) fn notify_mirror_change() {
    MIRROR_CHANGE.send_modify(|version| *version = version.wrapping_add(1));
}

pub(crate) fn mirror_changes() -> tokio::sync::watch::Receiver<u64> {
    MIRROR_CHANGE.subscribe()
}

/// Publishes the exact inspected renderer. Each new socket is checked against that Codex PID.
pub fn bind_desktop_target(
    port: u16,
    target_id: String,
    verify_peer: Arc<dyn Fn(SocketAddr) -> bool + Send + Sync>,
) {
    let mut target = DESKTOP_TARGET
        .write()
        .unwrap_or_else(|error| error.into_inner());
    MANAGEMENT_VISIBLE.store(true, Ordering::Release);
    SURFACE_GENERATION.fetch_add(1, Ordering::AcqRel);
    if port != 0
        && !target_id.is_empty()
        && target_id.len() <= 128
        && target_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        DESKTOP_PORT.store(port, Ordering::Release);
        *target = Some(DesktopTarget {
            port,
            target_id,
            verify_peer,
        });
    } else {
        DESKTOP_PORT.store(0, Ordering::Release);
        *target = None;
    }
    notify_mirror_change();
}

pub(crate) fn desktop_target(port: u16) -> anyhow::Result<DesktopTarget> {
    DESKTOP_TARGET
        .read()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|target| target.port == port)
        .cloned()
        .ok_or_else(|| anyhow::anyhow!("请先从 CR-Switch 连接本机 Codex 主窗口"))
}
