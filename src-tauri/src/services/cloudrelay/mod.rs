mod api;
mod browser;
mod catalog;
mod console;
mod credentials;
mod model_parameters;
pub(crate) use self::model_parameters::ModelDefaults;
mod session;

pub(crate) mod compatibility;
pub(crate) mod providers;
pub(crate) mod provision;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use tokio::sync::{watch, Mutex as AsyncMutex};

use crate::live::engine::DeviceStore;
use crate::sync_utils::MutexExt;

use self::api::{CloudRelayApi, PublicCapabilities};
pub use self::catalog::{CloudRelayAccount, CloudRelayCatalog, CloudRelayGroup, CloudRelayKey};
use self::catalog::{Snapshot, StoredKey};
pub(crate) use self::credentials::CredentialStore;
use self::credentials::SystemCredentialStore;
use self::session::{reference, ActiveSession, SavedLogin};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CloudRelayPhase {
    Checking,
    SignedOut,
    SignedIn,
    TotpRequired,
    BrowserPending,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
pub enum CloudRelayError {
    #[error("invalidCredentials")]
    InvalidCredentials,
    #[error("invalidTotp")]
    InvalidTotp,
    #[error("passwordUnavailable")]
    PasswordUnavailable,
    #[error("browserUnavailable")]
    BrowserUnavailable,
    #[error("browserDenied")]
    BrowserDenied,
    #[error("browserTimedOut")]
    BrowserTimedOut,
    #[error("sessionExpired")]
    SessionExpired,
    #[error("network")]
    Network,
    #[error("rateLimited")]
    RateLimited,
    #[error("credentialStoreUnavailable")]
    CredentialStoreUnavailable,
    #[error("syncFailed")]
    SyncFailed,
    #[error("permissionDenied")]
    PermissionDenied,
    #[error("groupAvailabilityUnavailable")]
    GroupAvailabilityUnavailable,
    #[error("noAvailableGroup")]
    NoAvailableGroup,
    #[error("groupEditUnavailable")]
    GroupEditUnavailable,
    #[error("staleSession")]
    StaleSession,
    #[error("invalidResponse")]
    InvalidResponse,
    #[error("untrustedEndpoint")]
    UntrustedEndpoint,
    #[error("refreshUncertain")]
    RefreshUncertain,
    #[error("clipboardUnavailable")]
    ClipboardUnavailable,
    #[error("revocationFailed")]
    RevocationFailed,
}

impl CloudRelayError {
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidCredentials => "invalidCredentials",
            Self::InvalidTotp => "invalidTotp",
            Self::PasswordUnavailable => "passwordUnavailable",
            Self::BrowserUnavailable => "browserUnavailable",
            Self::BrowserDenied => "browserDenied",
            Self::BrowserTimedOut => "browserTimedOut",
            Self::SessionExpired => "sessionExpired",
            Self::Network => "network",
            Self::RateLimited => "rateLimited",
            Self::CredentialStoreUnavailable => "credentialStoreUnavailable",
            Self::SyncFailed => "syncFailed",
            Self::PermissionDenied => "permissionDenied",
            Self::GroupAvailabilityUnavailable => "groupAvailabilityUnavailable",
            Self::NoAvailableGroup => "noAvailableGroup",
            Self::GroupEditUnavailable => "groupEditUnavailable",
            Self::StaleSession => "staleSession",
            Self::InvalidResponse => "invalidResponse",
            Self::UntrustedEndpoint => "untrustedEndpoint",
            Self::RefreshUncertain => "refreshUncertain",
            Self::ClipboardUnavailable => "clipboardUnavailable",
            Self::RevocationFailed => "revocationFailed",
        }
    }
}

impl From<CloudRelayError> for crate::error::AppError {
    fn from(error: CloudRelayError) -> Self {
        Self::Message(error.code().into())
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudRelayStatus {
    pub phase: CloudRelayPhase,
    pub account: Option<CloudRelayAccount>,
    pub remembered_accounts: Vec<CloudRelayAccount>,
    pub keys: Vec<CloudRelayKey>,
    pub browser_available: bool,
    pub password_available: bool,
    pub capabilities_known: bool,
    pub can_change_group: bool,
    pub can_use_console: bool,
    pub can_read_group_status: bool,
    pub session_revision: u64,
    pub browser_console_available: bool,
    pub notice_pending: bool,
    pub generation: u64,
    pub persistent: bool,
    pub session_restorable: bool,
    pub syncing: bool,
    pub synchronized_at: Option<String>,
    pub error: Option<CloudRelayError>,
}

pub struct CloudRelayCredential {
    pub account_id: String,
    pub key_id: String,
    pub model_base_url: String,
    pub secret: String,
    pub reference: String,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
enum LoginKind {
    Password,
    Browser,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct DeviceData {
    origin: String,
    saved_login: Option<SavedLogin>,
    // Only saved_login can be restored automatically. Account switching keeps
    // inactive refresh references here, never a second copy of their secrets.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    remembered_logins: Vec<SavedLogin>,
    snapshot: Option<Snapshot>,
    // References are journaled before writing the vault. Anything not referenced by
    // the committed catalog, a login, or an enabled placement can be removed.
    references: BTreeMap<String, Option<String>>,
    pins: BTreeMap<String, String>,
}

struct State {
    device: DeviceData,
    device_writable: bool,
    initialized: bool,
    notice_acknowledged: bool,
    phase: CloudRelayPhase,
    capabilities: PublicCapabilities,
    capabilities_known: bool,
    generation: u64,
    revision: u64,
    session: Option<ActiveSession>,
    totp_token: Option<String>,
    browser_cancel: Option<watch::Sender<bool>>,
    memory_snapshot: Option<Snapshot>,
    memory_keys: HashMap<String, String>,
    pinned_keys: HashMap<String, String>,
    syncing: bool,
    error: Option<CloudRelayError>,
}

impl State {
    fn account(&self) -> Option<&CloudRelayAccount> {
        self.session
            .as_ref()
            .map(|session| &session.account)
            .or_else(|| {
                if self.phase == CloudRelayPhase::Offline {
                    self.device.saved_login.as_ref().map(|login| &login.account)
                } else {
                    None
                }
            })
    }

    fn visible_snapshot(&self) -> Option<&Snapshot> {
        let account = self.account()?;
        self.memory_snapshot
            .as_ref()
            .or(self.device.snapshot.as_ref())
            .filter(|snapshot| snapshot.account_id == account.id)
    }

    fn catalog(&self) -> CloudRelayCatalog {
        let snapshot = self.visible_snapshot();
        CloudRelayCatalog {
            account: self.account().cloned(),
            keys: snapshot.map_or_else(Vec::new, |snapshot| {
                snapshot
                    .keys
                    .iter()
                    .map(|entry| entry.metadata.clone())
                    .collect()
            }),
            model_base_url: self
                .capabilities
                .model_base_url
                .clone()
                .or_else(|| snapshot.and_then(|snapshot| snapshot.model_base_url.clone())),
            generation: self.generation,
            persistent: self.memory_snapshot.is_none() && snapshot.is_some(),
        }
    }
}

impl CloudRelayKey {
    pub(crate) fn active_at(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.status == "active"
            && self.expires_at.as_deref().is_none_or(|value| {
                chrono::DateTime::parse_from_rfc3339(value).is_ok_and(|expiry| expiry > now)
            })
    }
}

fn reference_version(entry: &StoredKey) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(entry.reference.as_bytes()))
}

pub struct CloudRelayService {
    api: CloudRelayApi,
    pub(crate) model_cache: providers::ModelCache,
    state_path: PathBuf,
    vault: Arc<dyn CredentialStore>,
    state: Mutex<State>,
    clipboard: Mutex<Option<arboard::Clipboard>>,
    restore_gate: AsyncMutex<()>,
    refresh_gate: AsyncMutex<()>,
    sync_gate: AsyncMutex<()>,
}

impl CloudRelayService {
    pub(crate) fn new() -> Self {
        Self::with_store(
            CloudRelayApi::production(),
            DeviceStore::for_device().file("cloudrelay-state.json"),
            Arc::new(SystemCredentialStore),
        )
    }

    #[cfg(test)]
    fn for_test(origin: &str, state_path: PathBuf, vault: Arc<dyn CredentialStore>) -> Self {
        Self::with_store(CloudRelayApi::new(origin, true).unwrap(), state_path, vault)
    }

    fn with_store(
        api: CloudRelayApi,
        state_path: PathBuf,
        vault: Arc<dyn CredentialStore>,
    ) -> Self {
        let initial = DeviceData {
            origin: api.origin().into(),
            ..DeviceData::default()
        };
        let (device, device_writable) = match std::fs::read(&state_path) {
            Ok(bytes) => match serde_json::from_slice::<DeviceData>(&bytes) {
                Ok(device) if device.origin == api.origin() => (device, true),
                _ => (initial, false),
            },
            Err(error) if error.kind() == ErrorKind::NotFound => (initial, true),
            Err(_) => (initial, false),
        };
        Self {
            api,
            model_cache: Default::default(),
            state_path,
            vault,
            state: Mutex::new(State {
                device,
                device_writable,
                initialized: false,
                notice_acknowledged: false,
                phase: CloudRelayPhase::Checking,
                capabilities: PublicCapabilities::default(),
                capabilities_known: false,
                generation: 0,
                revision: 0,
                session: None,
                totp_token: None,
                browser_cancel: None,
                memory_snapshot: None,
                memory_keys: HashMap::new(),
                pinned_keys: HashMap::new(),
                syncing: false,
                error: None,
            }),
            clipboard: Mutex::new(None),
            restore_gate: AsyncMutex::new(()),
            refresh_gate: AsyncMutex::new(()),
            sync_gate: AsyncMutex::new(()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock_recover()
    }

    pub fn catalog(&self) -> CloudRelayCatalog {
        self.state().catalog()
    }

    /// Pin Cursor draft bindings to the visible account and the locally issued key reference.
    /// A catalog refresh reuses a reference only if the credential itself is unchanged.
    pub(crate) fn cursor_binding_catalog(&self) -> (CloudRelayCatalog, BTreeMap<String, String>) {
        let state = self.state();
        let versions = state
            .visible_snapshot()
            .into_iter()
            .flat_map(|snapshot| &snapshot.keys)
            .filter(|entry| entry.metadata.active_at(chrono::Utc::now()))
            .map(|entry| (entry.metadata.id.clone(), reference_version(entry)))
            .collect();
        (state.catalog(), versions)
    }

    pub(crate) fn cursor_key_binding(
        &self,
        provider_id: &str,
        key_id: &str,
    ) -> Result<(u64, String), CloudRelayError> {
        let state = self.state();
        let entry = self.validate_active_key(&state, state.generation, key_id)?;
        self.validate_cursor_copy_binding(&state, entry, provider_id)?;
        Ok((state.generation, reference_version(entry)))
    }

    fn validate_cursor_copy_binding(
        &self,
        state: &State,
        entry: &StoredKey,
        provider_id: &str,
    ) -> Result<(), CloudRelayError> {
        let account = state.account().ok_or(CloudRelayError::StaleSession)?;
        if providers::card_id(self.account_origin(), &account.id, &entry.metadata.id) != provider_id
            || !entry.metadata.active_at(chrono::Utc::now())
        {
            return Err(CloudRelayError::StaleSession);
        }
        Ok(())
    }

    pub(crate) fn account_origin(&self) -> &str {
        self.api.origin()
    }

    pub(crate) async fn fetch_model_catalog(
        &self,
        credential: &CloudRelayCredential,
        path: &str,
    ) -> Result<serde_json::Value, CloudRelayError> {
        self.api
            .fetch_model_catalog(&credential.model_base_url, path, &credential.secret)
            .await
    }

    pub fn acknowledge_startup_prompt(&self) {
        self.state().notice_acknowledged = true;
    }

    /// Cached accounts can be displayed while offline, but cannot advertise a computer.
    pub(crate) fn pairing_session(&self) -> Option<(u64, String, bool)> {
        if self.account_origin() != api::SITE {
            return None;
        }
        let state = self.state();
        let session = state.session.as_ref()?;
        let id = session.account.id.parse::<u64>().ok()?;
        if id == 0 || id.to_string() != session.account.id {
            return None;
        }
        Some((state.revision, id.to_string(), session.can_use_console))
    }

    pub fn status(&self) -> CloudRelayStatus {
        let state = self.state();
        let catalog = state.catalog();
        CloudRelayStatus {
            phase: state.phase,
            account: catalog.account,
            remembered_accounts: state
                .device
                .remembered_logins
                .iter()
                .map(|login| login.account.clone())
                .collect(),
            keys: catalog.keys,
            browser_available: state.capabilities.browser,
            password_available: state.capabilities.password,
            capabilities_known: state.capabilities_known,
            can_change_group: state
                .session
                .as_ref()
                .is_some_and(|session| session.can_change_group),
            session_revision: state.revision,
            can_use_console: state
                .session
                .as_ref()
                .is_some_and(|session| session.can_use_console),
            can_read_group_status: state.session.as_ref().is_some_and(|session| {
                session.kind == LoginKind::Password && session.can_use_console
            }),
            browser_console_available: state.capabilities.browser_console,
            notice_pending: !state.notice_acknowledged && state.phase == CloudRelayPhase::SignedOut,
            generation: catalog.generation,
            persistent: catalog.persistent,
            session_restorable: state.device.saved_login.is_some(),
            syncing: state.syncing,
            synchronized_at: state
                .visible_snapshot()
                .map(|snapshot| snapshot.synchronized_at.clone()),
            error: state.error,
        }
    }

    fn write_device(&self, state: &mut State, device: DeviceData) -> Result<(), CloudRelayError> {
        if !state.device_writable {
            return Err(CloudRelayError::CredentialStoreUnavailable);
        }
        let payload =
            serde_json::to_vec(&device).map_err(|_| CloudRelayError::CredentialStoreUnavailable)?;
        crate::config::atomic_write_private(&self.state_path, &payload)
            .map_err(|_| CloudRelayError::CredentialStoreUnavailable)?;
        state.device = device;
        Ok(())
    }

    fn validate_active_key<'a>(
        &self,
        state: &'a State,
        generation: u64,
        key_id: &str,
    ) -> Result<&'a StoredKey, CloudRelayError> {
        if state.generation != generation || state.session.is_none() {
            return Err(CloudRelayError::StaleSession);
        }
        state
            .visible_snapshot()
            .and_then(|snapshot| {
                snapshot
                    .keys
                    .iter()
                    .find(|entry| entry.metadata.id == key_id)
            })
            .ok_or(CloudRelayError::StaleSession)
    }

    pub(crate) fn key_for_model_catalog(
        &self,
        generation: u64,
        key_id: &str,
    ) -> Result<CloudRelayCredential, CloudRelayError> {
        self.key_for_catalog(generation, key_id, false)
    }

    pub(crate) fn key_for_activation(
        &self,
        generation: u64,
        key_id: &str,
    ) -> Result<CloudRelayCredential, CloudRelayError> {
        self.key_for_catalog(generation, key_id, true)
    }

    fn key_for_catalog(
        &self,
        generation: u64,
        key_id: &str,
        require_vault: bool,
    ) -> Result<CloudRelayCredential, CloudRelayError> {
        let state = self.state();
        let entry = self.validate_active_key(&state, generation, key_id)?;
        if require_vault && state.memory_snapshot.is_some() {
            return Err(CloudRelayError::CredentialStoreUnavailable);
        }
        let model_base_url = state
            .visible_snapshot()
            .and_then(|snapshot| snapshot.model_base_url.clone())
            .ok_or(CloudRelayError::UntrustedEndpoint)?;
        if state
            .capabilities
            .model_base_url
            .as_ref()
            .is_some_and(|base| base != &model_base_url)
        {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        let cached = (!require_vault)
            .then(|| state.memory_keys.get(&entry.reference))
            .flatten();
        let secret = match cached {
            Some(key) => key.clone(),
            None => self
                .vault
                .load(&entry.reference)?
                .ok_or(CloudRelayError::CredentialStoreUnavailable)?,
        };
        Ok(CloudRelayCredential {
            account_id: state
                .account()
                .ok_or(CloudRelayError::StaleSession)?
                .id
                .clone(),
            key_id: key_id.into(),
            model_base_url,
            secret,
            reference: entry.reference.clone(),
            generation,
        })
    }

    pub(crate) fn copy_key(
        &self,
        generation: u64,
        key_id: &str,
        cursor_provider_id: Option<&str>,
    ) -> Result<(), CloudRelayError> {
        let state = self.state();
        let entry = self.validate_active_key(&state, generation, key_id)?;
        if let Some(id) = cursor_provider_id {
            self.validate_cursor_copy_binding(&state, entry, id)?;
        }
        let secret = match state.memory_keys.get(&entry.reference) {
            Some(secret) => secret.clone(),
            None => self
                .vault
                .load(&entry.reference)?
                .ok_or(CloudRelayError::CredentialStoreUnavailable)?,
        };
        let mut clipboard = self.clipboard.lock_recover();
        if clipboard.is_none() {
            *clipboard =
                Some(arboard::Clipboard::new().map_err(|_| CloudRelayError::ClipboardUnavailable)?);
        }
        clipboard
            .as_mut()
            .ok_or(CloudRelayError::ClipboardUnavailable)?
            .set_text(secret)
            .map_err(|_| CloudRelayError::ClipboardUnavailable)
    }

    pub(crate) fn pin_key(
        &self,
        placement_id: &str,
        credential: &CloudRelayCredential,
    ) -> Result<(), CloudRelayError> {
        let mut state = self.state();
        let entry = self.validate_active_key(&state, credential.generation, &credential.key_id)?;
        if state.memory_snapshot.is_some()
            || entry.reference != credential.reference
            || state
                .account()
                .is_none_or(|account| account.id != credential.account_id)
        {
            return Err(CloudRelayError::StaleSession);
        }
        if state
            .device
            .references
            .get(&credential.reference)
            .and_then(Option::as_ref)
            != Some(&credential.model_base_url)
        {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        self.set_pin(&mut state, placement_id, Some(&credential.reference))?;
        state
            .pinned_keys
            .insert(credential.reference.clone(), credential.secret.clone());
        Ok(())
    }

    pub(crate) fn placement_reference(&self, placement_id: &str) -> Option<String> {
        self.state().device.pins.get(placement_id).cloned()
    }

    pub(crate) fn pin_reference(
        &self,
        placement_id: &str,
        reference: Option<&str>,
    ) -> Result<(), CloudRelayError> {
        self.set_pin(&mut self.state(), placement_id, reference)
    }

    pub(crate) fn unpin_key(&self, placement_id: &str) -> Result<(), CloudRelayError> {
        self.pin_reference(placement_id, None)
    }

    fn set_pin(
        &self,
        state: &mut State,
        placement_id: &str,
        reference: Option<&str>,
    ) -> Result<(), CloudRelayError> {
        if state.device.pins.get(placement_id).map(String::as_str) == reference {
            return Ok(());
        }
        let mut device = state.device.clone();
        match reference {
            Some(reference) => {
                if device
                    .references
                    .get(reference)
                    .and_then(Option::as_ref)
                    .is_none()
                {
                    return Err(CloudRelayError::StaleSession);
                }
                device.pins.insert(placement_id.into(), reference.into());
            }
            None => {
                device.pins.remove(placement_id);
            }
        }
        self.write_device(state, device)
    }

    pub(crate) fn pinned_key(
        &self,
        reference: &str,
        model_base_url: &str,
    ) -> Result<String, CloudRelayError> {
        if self.api.model_base_url(model_base_url)?.as_str() != model_base_url {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        let mut state = self.state();
        if !state.device.pins.values().any(|value| value == reference) {
            return Err(CloudRelayError::StaleSession);
        }
        if state
            .device
            .references
            .get(reference)
            .and_then(Option::as_deref)
            != Some(model_base_url)
        {
            return Err(CloudRelayError::UntrustedEndpoint);
        }
        if let Some(cached) = state.pinned_keys.get(reference) {
            return Ok(cached.clone());
        }
        let secret = self
            .vault
            .load(reference)?
            .ok_or(CloudRelayError::CredentialStoreUnavailable)?;
        state.pinned_keys.insert(reference.into(), secret.clone());
        Ok(secret)
    }

    pub(crate) fn collect_unused_credentials(&self) {
        let mut state = self.state();
        self.reap_unused(&mut state);
    }

    fn reap_unused(&self, state: &mut State) {
        let mut device = state.device.clone();
        let mut referenced = std::collections::HashSet::new();
        referenced.extend(device.pins.values().cloned());
        if let Some(snapshot) = &device.snapshot {
            referenced.extend(snapshot.keys.iter().map(|entry| entry.reference.clone()));
        }
        for login in device.saved_login.iter().chain(&device.remembered_logins) {
            referenced.insert(login.refresh_reference.clone());
        }
        let original_len = device.references.len();
        device.references.retain(|reference, _| {
            referenced.contains(reference) || self.vault.remove(reference).is_err()
        });
        state
            .pinned_keys
            .retain(|reference, _| device.pins.values().any(|pinned| pinned == reference));
        if original_len != device.references.len() {
            let _ = self.write_device(state, device);
        }
    }
}
