//! A database generation pins route writes and the proxy serving that database.
//! Multiple AppState handles for the same database share its switch locks and listener.

use super::server::ProxyServer;
use super::switch_lock::SwitchLockManager;
use crate::database::Database;
use crate::error::AppError;
use crate::mode::route_release::ClientReleases;
use crate::sync_utils::MutexExt;
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::{watch, OwnedMutexGuard, OwnedRwLockReadGuard, OwnedRwLockWriteGuard, RwLock};

pub(crate) type ServerSlot = Mutex<Option<Arc<ProxyServer>>>;

#[derive(Default)]
pub(crate) struct RouteLifecycle {
    generation: Arc<RwLock<()>>,
    switches: SwitchLockManager,
    pub(crate) listener_change: RwLock<()>,
    pub(crate) files: Arc<crate::mode::route_files::RouteFiles>,
    replaced: watch::Sender<()>,
    // The server itself owns a database handle.
    server: Mutex<Weak<ServerSlot>>,
}

pub(crate) struct RouteSwitchGuard {
    _switch: OwnedMutexGuard<()>,
    _generation: Option<OwnedRwLockReadGuard<()>>,
}

pub(crate) struct RouteReplacementGuard {
    // Rollback happens while the generation and server slot are still pinned.
    clients: ClientReleases,
    files: Arc<crate::mode::route_files::RouteFiles>,
    replaced: watch::Sender<()>,
    _generation: OwnedRwLockWriteGuard<()>,
    server: Option<Arc<ServerSlot>>,
}

impl RouteLifecycle {
    pub(crate) fn server(&self) -> Arc<ServerSlot> {
        let mut slot = self.server.lock_recover();
        if let Some(server) = slot.upgrade() {
            return server;
        }
        let server = Arc::new(ServerSlot::default());
        *slot = Arc::downgrade(&server);
        server
    }

    pub(crate) fn replacements(&self) -> watch::Receiver<()> {
        self.replaced.subscribe()
    }

    pub(crate) async fn generation(&self) -> OwnedRwLockReadGuard<()> {
        self.generation.clone().read_owned().await
    }

    pub(crate) async fn lock_switch(&self, app: &str) -> RouteSwitchGuard {
        let switch = self.switches.lock_for_app(app).await;
        let routing = app
            .parse::<crate::app_config::AppType>()
            .is_ok_and(|app| app.spec().route_mode);
        RouteSwitchGuard {
            _switch: switch,
            _generation: if routing {
                Some(self.generation().await)
            } else {
                None
            },
        }
    }

    pub(crate) fn begin_replacement(
        &self,
        db: &Database,
    ) -> Result<RouteReplacementGuard, AppError> {
        // Cloud downloads can apply a database synchronously on an async runtime.
        // Waiting on that runtime (or while holding the Skills lock) could deadlock
        // a route switch. Fail before replacing anything so the caller can retry.
        let busy = |_| {
            AppError::localized(
                "backup.routes_busy",
                "本地路由正在使用中，请稍后重试还原。",
                "Local routing is busy. Please retry the restore.",
            )
        };
        let generation = self.generation.clone().try_write_owned().map_err(busy)?;
        let server = self.server.lock_recover().upgrade();
        let origin = server.as_ref().and_then(|slot| {
            let running = slot.lock_recover().clone();
            running.and_then(|server| server.client_origin())
        });
        let clients = if let Some(origin) = origin {
            ClientReleases::prepare(db, &origin)?
        } else {
            ClientReleases::default()
        };
        Ok(RouteReplacementGuard {
            clients,
            files: self.files.clone(),
            _generation: generation,
            server,
            replaced: self.replaced.clone(),
        })
    }
}

impl RouteReplacementGuard {
    pub(crate) fn release_clients(&mut self) -> Result<(), AppError> {
        self.clients.publish()
    }
    /// SQLite has published the new generation. Retire only this process's
    /// listener, without writing runtime flags into the replacement database.
    pub(crate) fn retire_listener(&mut self) {
        self.clients.commit();
        self.files.clear();
        self.replaced.send_replace(());
        if let Some(server) = self
            .server
            .as_ref()
            .and_then(|slot| slot.lock_recover().take())
        {
            server.release_listener();
        }
    }
}
