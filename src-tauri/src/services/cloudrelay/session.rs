use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use super::api::{PasswordResponse, Tokens};
use super::catalog::CloudRelayGroup;
use super::{
    CloudRelayAccount, CloudRelayError, CloudRelayPhase, CloudRelayService, DeviceData, LoginKind,
    State,
};

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedLogin {
    pub(super) account: CloudRelayAccount,
    pub(super) kind: LoginKind,
    pub(super) refresh_reference: String,
}

impl DeviceData {
    fn take_remembered(&mut self, account_id: &str) -> Result<SavedLogin, CloudRelayError> {
        let index = self
            .remembered_logins
            .iter()
            .position(|login| login.account.id == account_id)
            .ok_or(CloudRelayError::StaleSession)?;
        Ok(self.remembered_logins.remove(index))
    }
}

pub(super) struct ActiveSession {
    pub(super) account: CloudRelayAccount,
    pub(super) kind: LoginKind,
    access: String,
    refresh: Option<String>,
    expires_at: Option<Instant>,
    pub(super) can_change_group: bool,
    pub(super) can_use_console: bool,
}

impl ActiveSession {
    fn new(account: CloudRelayAccount, kind: LoginKind, tokens: Tokens) -> Self {
        let can_change_group = tokens.can_change_group(kind);
        let can_use_console = tokens.can_use_console(kind);
        Self {
            account,
            kind,
            access: tokens.access_token,
            refresh: tokens.refresh_token,
            expires_at: tokens
                .expires_in
                .and_then(|seconds| Instant::now().checked_add(Duration::from_secs(seconds))),
            can_change_group,
            can_use_console,
        }
    }

    fn expires_soon(&self) -> bool {
        self.expires_at.is_some_and(|expires_at| {
            expires_at.saturating_duration_since(Instant::now()) <= Duration::from_secs(5)
        })
    }
}

pub(super) fn reference(prefix: &str, origin: &str, account_id: &str, subject: &str) -> String {
    let hash = Sha256::digest(
        [
            origin.as_bytes(),
            b"\0",
            account_id.as_bytes(),
            b"\0",
            subject.as_bytes(),
        ]
        .concat(),
    );
    let tag = hash[..12]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("{prefix}-{tag}-{}", Uuid::new_v4().simple())
}

impl CloudRelayService {
    pub(crate) async fn restore(&self) -> bool {
        let _gate = self.restore_gate.lock().await;
        let (revision, saved) = {
            let mut state = self.state();
            if state.initialized {
                return false;
            }
            state.initialized = true;
            self.reap_unused(&mut state);
            (state.revision, state.device.saved_login.clone())
        };

        let capabilities = self.api.capabilities().await;
        {
            let mut state = self.state();
            if state.revision != revision {
                return true;
            }
            match capabilities {
                Ok(caps) => {
                    state.capabilities = caps;
                    state.capabilities_known = true;
                }
                Err(error) => {
                    state.error = Some(error);
                }
            }
        }
        if let Some(saved) = saved {
            let _ = self.restore_session(revision, saved).await;
        } else {
            let mut state = self.state();
            if state.revision == revision {
                state.phase = CloudRelayPhase::SignedOut;
                if state.device.snapshot.is_some() {
                    self.forget_catalog(&mut state);
                }
            }
        }
        true
    }

    async fn restore_session(
        &self,
        revision: u64,
        saved: SavedLogin,
    ) -> Result<(), CloudRelayError> {
        let refresh_gate = self.refresh_gate.lock().await;
        let saved = {
            let state = self.state();
            if state.revision != revision {
                return Err(CloudRelayError::StaleSession);
            }
            if let Some(active) = &state.session {
                return if active.kind == saved.kind && active.account.id == saved.account.id {
                    Ok(())
                } else {
                    Err(CloudRelayError::StaleSession)
                };
            }
            state
                .device
                .saved_login
                .as_ref()
                .filter(|current| {
                    current.kind == saved.kind && current.account.id == saved.account.id
                })
                .cloned()
                .ok_or(CloudRelayError::StaleSession)?
        };
        let refresh = match self.vault.load(&saved.refresh_reference) {
            Ok(Some(refresh)) => refresh,
            Ok(None) => {
                return Err(self.authentication_failure(revision, CloudRelayError::SessionExpired))
            }
            Err(error) => return Err(self.authentication_failure(revision, error)),
        };
        let tokens = self
            .api
            .refresh(saved.kind, &refresh)
            .await
            .map_err(|error| self.authentication_failure(revision, error))?;
        // A successful response consumes the old refresh token even if the subsequent
        // identity request fails, so persist its replacement before that request.
        {
            let mut state = self.state();
            if state.revision != revision {
                return Err(CloudRelayError::StaleSession);
            }
            self.save_refresh_or_keep_in_memory(&mut state, &saved.account, saved.kind, &tokens);
        }
        let account = if saved.kind == LoginKind::Password {
            self.api.profile(&tokens.access_token).await
        } else {
            self.api
                .list(saved.kind, &tokens.access_token, 1)
                .await
                .and_then(|page| page.account.ok_or(CloudRelayError::InvalidResponse))
        }
        .map_err(|error| self.authentication_failure(revision, error))?;
        if account.id != saved.account.id {
            return Err(self.authentication_failure(revision, CloudRelayError::SessionExpired));
        }
        self.attach_session(revision, saved.kind, account, tokens, true)?;
        drop(refresh_gate);
        self.sync_current().await
    }

    /// Select a remembered account, or leave the current account available for
    /// quick sign-in while the user adds another one. Opening the picker is local
    /// to the UI, so it never revokes or rotates the active grant.
    pub(crate) async fn switch_account(
        &self,
        generation: u64,
        account_id: Option<&str>,
    ) -> Result<(), CloudRelayError> {
        let gate = self.refresh_gate.lock().await;
        let (revision, selected) = {
            let mut state = self.state();
            if !state.initialized
                || state.generation != generation
                || state.syncing
                || !matches!(
                    state.phase,
                    CloudRelayPhase::SignedIn
                        | CloudRelayPhase::SignedOut
                        | CloudRelayPhase::Offline
                )
                || (state.device.saved_login.is_none()
                    && (state.session.is_some() || account_id.is_none()))
            {
                return Err(CloudRelayError::StaleSession);
            }
            let mut device = state.device.clone();
            let selected = account_id
                .map(|id| device.take_remembered(id))
                .transpose()?;
            if let Some(previous) = device.saved_login.take() {
                device.remembered_logins.insert(0, previous);
            }
            device.saved_login = selected.clone();
            device.snapshot = None;
            // Commit the switch before dropping a usable session. The new
            // account must prove its identity before any keys become visible.
            self.write_device(&mut state, device)?;
            state.revision = state.revision.wrapping_add(1);
            state.generation = state.generation.wrapping_add(1);
            state.session = None;
            state.memory_snapshot = None;
            state.memory_keys.clear();
            state.notice_acknowledged = true;
            state.error = None;
            state.phase = if selected.is_some() {
                CloudRelayPhase::Checking
            } else {
                CloudRelayPhase::SignedOut
            };
            self.reap_unused(&mut state);
            (state.revision, selected)
        };
        drop(gate);
        if let Some(login) = selected {
            // As in startup restore, the status carries the result, including
            // offline or expired. The committed switch still needs projection.
            let _ = self.restore_session(revision, login).await;
        }
        Ok(())
    }

    pub(crate) async fn forget_account(
        &self,
        generation: u64,
        account_id: &str,
    ) -> Result<(), CloudRelayError> {
        let _gate = self.refresh_gate.lock().await;
        let (login, token) = {
            let mut state = self.state();
            if state.generation != generation {
                return Err(CloudRelayError::StaleSession);
            }
            let mut device = state.device.clone();
            let login = device.take_remembered(account_id)?;
            let token = self.vault.load(&login.refresh_reference);
            self.write_device(&mut state, device)?;
            self.reap_unused(&mut state);
            (login, token)
        };
        match token {
            Ok(Some(token)) => self
                .api
                .revoke(login.kind, &token)
                .await
                .map_err(|_| CloudRelayError::RevocationFailed),
            _ => Err(CloudRelayError::RevocationFailed),
        }
    }

    pub(crate) async fn login_password(
        &self,
        email: &str,
        password: &str,
    ) -> Result<(), CloudRelayError> {
        if email.trim().is_empty() || password.is_empty() {
            return Err(CloudRelayError::InvalidCredentials);
        }
        self.restore().await;
        if !self.state().capabilities.password {
            return Err(CloudRelayError::PasswordUnavailable);
        }
        let revision = self.begin_login()?;
        let response = self
            .api
            .login(email.trim(), password)
            .await
            .map_err(|error| self.login_failed(revision, error))?;
        if response.requires_2fa {
            if response.temp_token.is_empty() {
                return Err(self.login_failed(revision, CloudRelayError::InvalidResponse));
            }
            let mut state = self.state();
            if state.revision != revision {
                return Err(CloudRelayError::StaleSession);
            }
            state.totp_token = Some(response.temp_token);
            state.phase = CloudRelayPhase::TotpRequired;
            return Ok(());
        }
        self.finish_password_response(revision, response).await
    }

    pub(crate) async fn verify_totp(&self, code: &str) -> Result<(), CloudRelayError> {
        if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CloudRelayError::InvalidTotp);
        }
        let (revision, token) = {
            let state = self.state();
            if state.phase != CloudRelayPhase::TotpRequired {
                return Err(CloudRelayError::StaleSession);
            }
            (
                state.revision,
                state
                    .totp_token
                    .clone()
                    .ok_or(CloudRelayError::StaleSession)?,
            )
        };
        let response = self.api.totp(&token, code).await?;
        self.finish_password_response(revision, response).await
    }

    pub(super) async fn finish_password_response(
        &self,
        revision: u64,
        response: PasswordResponse,
    ) -> Result<(), CloudRelayError> {
        let tokens = response
            .tokens
            .validate_password()
            .map_err(|error| self.login_failed(revision, error))?;
        let account = match response.user {
            Some(account) => account,
            None => match self.api.profile(&tokens.access_token).await {
                Ok(account) => account,
                Err(error) => {
                    self.revoke_tokens(LoginKind::Password, &tokens).await;
                    return Err(self.login_failed(revision, error));
                }
            },
        };
        self.finish_login(revision, LoginKind::Password, account, tokens)
            .await
    }

    pub(super) fn begin_login(&self) -> Result<u64, CloudRelayError> {
        let mut state = self.state();
        if state.session.is_some() || state.device.saved_login.is_some() {
            return Err(CloudRelayError::StaleSession);
        }
        if let Some(attempt) = state.browser_cancel.take() {
            let _ = attempt.send(true);
        }
        state.totp_token = None;
        state.revision = state.revision.wrapping_add(1);
        state.generation = state.generation.wrapping_add(1);
        state.phase = CloudRelayPhase::SignedOut;
        state.error = None;
        Ok(state.revision)
    }

    pub(crate) fn cancel_login(&self) {
        let mut state = self.state();
        if state.session.is_none() && state.device.saved_login.is_none() {
            state.revision = state.revision.wrapping_add(1);
            state.generation = state.generation.wrapping_add(1);
            if let Some(attempt) = state.browser_cancel.take() {
                let _ = attempt.send(true);
            }
            state.totp_token = None;
            state.phase = CloudRelayPhase::SignedOut;
            state.error = None;
        }
    }

    pub(super) fn login_failed(&self, revision: u64, error: CloudRelayError) -> CloudRelayError {
        let mut state = self.state();
        if state.revision != revision || state.session.is_some() {
            return CloudRelayError::StaleSession;
        }
        state.browser_cancel = None;
        state.totp_token = None;
        state.phase = CloudRelayPhase::SignedOut;
        state.error = Some(error);
        error
    }

    pub(super) async fn finish_login(
        &self,
        revision: u64,
        kind: LoginKind,
        account: CloudRelayAccount,
        tokens: Tokens,
    ) -> Result<(), CloudRelayError> {
        let refresh = tokens.refresh_token.clone();
        if let Err(error) = self.attach_session(revision, kind, account, tokens, false) {
            if let Some(refresh) = refresh {
                let _ = self.api.revoke(kind, &refresh).await;
            }
            return Err(error);
        }
        // The account is usable even when its first catalog sync is temporarily unavailable.
        let _gate = self.sync_gate.lock().await;
        let _ = self.sync_session(Some(revision)).await;
        Ok(())
    }

    pub(super) async fn revoke_tokens(&self, kind: LoginKind, tokens: &Tokens) {
        if let Some(refresh) = &tokens.refresh_token {
            let _ = self.api.revoke(kind, refresh).await;
        }
    }

    fn attach_session(
        &self,
        revision: u64,
        kind: LoginKind,
        account: CloudRelayAccount,
        tokens: Tokens,
        restored: bool,
    ) -> Result<(), CloudRelayError> {
        let mut state = self.state();
        if state.revision != revision || state.session.is_some() {
            return Err(CloudRelayError::StaleSession);
        }
        if !restored {
            state.error = None;
            // The new sign-in supersedes any older grant for this same account,
            // including when the new session cannot be saved. Otherwise signing
            // out could leave that account available for quick sign-in.
            if state.device.take_remembered(&account.id).is_ok() {
                let device = state.device.clone();
                let _ = self.write_device(&mut state, device);
            }
            if state
                .device
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| snapshot.account_id != account.id)
            {
                self.forget_catalog(&mut state);
            }
            self.save_refresh_or_keep_in_memory(&mut state, &account, kind, &tokens);
        }
        state.session = Some(ActiveSession::new(account, kind, tokens));
        state.totp_token = None;
        state.browser_cancel = None;
        state.phase = CloudRelayPhase::SignedIn;
        state.notice_acknowledged = true;
        Ok(())
    }

    fn save_refresh_or_keep_in_memory(
        &self,
        state: &mut State,
        account: &CloudRelayAccount,
        kind: LoginKind,
        tokens: &Tokens,
    ) {
        if let Some(refresh) = tokens.refresh_token.as_ref() {
            if self.save_refresh(state, account, kind, refresh).is_err() {
                self.forget_refresh(state);
                state.error = Some(CloudRelayError::CredentialStoreUnavailable);
            }
        } else {
            self.forget_refresh(state);
        }
        self.reap_unused(state);
    }

    fn save_refresh(
        &self,
        state: &mut State,
        account: &CloudRelayAccount,
        kind: LoginKind,
        refresh: &str,
    ) -> Result<(), CloudRelayError> {
        let purpose = match kind {
            LoginKind::Password => "password",
            LoginKind::Browser => "browser",
        };
        let reference = reference("refresh", self.api.origin(), &account.id, purpose);
        let mut journal = state.device.clone();
        journal.references.insert(reference.clone(), None);
        self.write_device(state, journal)?;
        self.vault.store(&reference, refresh)?;

        let mut device = state.device.clone();
        device.saved_login = Some(SavedLogin {
            account: account.clone(),
            kind,
            refresh_reference: reference,
        });
        self.write_device(state, device)
    }

    fn forget_refresh(&self, state: &mut State) {
        let mut device = state.device.clone();
        if let Some(saved) = device.saved_login.take() {
            // Invalidate the stored token even if a durable state write fails.
            let _ = self.vault.remove(&saved.refresh_reference);
            if self.write_device(state, device.clone()).is_err() {
                state.device = device;
            }
        }
    }

    fn forget_catalog(&self, state: &mut State) {
        state.memory_snapshot = None;
        state.memory_keys.clear();
        let mut device = state.device.clone();
        if device.snapshot.take().is_some() && self.write_device(state, device.clone()).is_err() {
            state.device = device;
        }
        self.reap_unused(state);
    }

    fn authentication_failure(&self, revision: u64, error: CloudRelayError) -> CloudRelayError {
        let mut state = self.state();
        if state.revision != revision {
            return CloudRelayError::StaleSession;
        }
        state.error = Some(error);
        if matches!(
            error,
            CloudRelayError::SessionExpired | CloudRelayError::RefreshUncertain
        ) {
            self.forget_refresh(&mut state);
            self.forget_catalog(&mut state);
            state.session = None;
            state.revision = state.revision.wrapping_add(1);
            state.generation = state.generation.wrapping_add(1);
            state.notice_acknowledged = false;
            state.phase = CloudRelayPhase::SignedOut;
        } else {
            state.phase = CloudRelayPhase::Offline;
        }
        error
    }

    async fn refresh_access(
        &self,
        revision: u64,
        previous_access: &str,
    ) -> Result<String, CloudRelayError> {
        let _gate = self.refresh_gate.lock().await;
        let (kind, account, refresh) = {
            let state = self.state();
            let session = state
                .session
                .as_ref()
                .filter(|_| state.revision == revision)
                .ok_or(CloudRelayError::StaleSession)?;
            if session.access != previous_access {
                return Ok(session.access.clone());
            }
            (
                session.kind,
                session.account.clone(),
                session.refresh.clone(),
            )
        };
        let refresh = refresh.ok_or_else(|| {
            self.authentication_failure(revision, CloudRelayError::SessionExpired)
        })?;
        let tokens = self
            .api
            .refresh(kind, &refresh)
            .await
            .map_err(|error| self.authentication_failure(revision, error))?;
        let mut state = self.state();
        if state.revision != revision {
            return Err(CloudRelayError::StaleSession);
        }
        self.save_refresh_or_keep_in_memory(&mut state, &account, kind, &tokens);
        let access = tokens.access_token.clone();
        state.session = Some(ActiveSession::new(account, kind, tokens));
        Ok(access)
    }

    pub(super) async fn list_authorized(
        &self,
        revision: u64,
        kind: LoginKind,
        page: usize,
    ) -> Result<super::catalog::KeyPage, CloudRelayError> {
        self.authorized(revision, kind, |access| async move {
            self.api.list(kind, &access, page).await
        })
        .await
    }

    pub(super) async fn authorized<T, Fut>(
        &self,
        revision: u64,
        kind: LoginKind,
        request: impl Fn(String) -> Fut,
    ) -> Result<T, CloudRelayError>
    where
        Fut: std::future::Future<Output = Result<T, CloudRelayError>>,
    {
        let (mut access, expires) = {
            let state = self.state();
            let session = state
                .session
                .as_ref()
                .filter(|session| state.revision == revision && kind == session.kind)
                .ok_or(CloudRelayError::StaleSession)?;
            (session.access.clone(), session.expires_soon())
        };
        if expires {
            access = self.refresh_access(revision, &access).await?;
        }
        match request(access.clone()).await {
            Err(CloudRelayError::SessionExpired) => {
                let access = self.refresh_access(revision, &access).await?;
                request(access).await.map_err(|error| {
                    if error == CloudRelayError::SessionExpired {
                        self.authentication_failure(revision, error)
                    } else {
                        error
                    }
                })
            }
            other => other,
        }
    }

    fn group_edit_session(
        &self,
        generation: u64,
        key_id: &str,
    ) -> Result<(u64, LoginKind), CloudRelayError> {
        let state = self.state();
        let session = state
            .session
            .as_ref()
            .ok_or(CloudRelayError::StaleSession)?;
        if state.generation != generation
            || !state
                .visible_snapshot()
                .is_some_and(|snapshot| snapshot.keys.iter().any(|key| key.metadata.id == key_id))
        {
            return Err(CloudRelayError::StaleSession);
        }
        if !session.can_change_group {
            return Err(CloudRelayError::GroupEditUnavailable);
        }
        Ok((state.revision, session.kind))
    }

    pub(crate) async fn available_groups(
        &self,
        generation: u64,
        key_id: &str,
    ) -> Result<Vec<CloudRelayGroup>, CloudRelayError> {
        let (revision, kind) = self.group_edit_session(generation, key_id)?;
        let groups = self
            .authorized(revision, kind, |access| async move {
                self.api.list_groups(kind, &access).await
            })
            .await?;
        self.group_edit_session(generation, key_id)?;
        Ok(groups.into_iter().map(Into::into).collect())
    }

    pub(crate) async fn change_group(
        &self,
        generation: u64,
        key_id: &str,
        group_id: &str,
    ) -> Result<bool, CloudRelayError> {
        let _gate = self.sync_gate.lock().await;
        let (revision, kind) = self.group_edit_session(generation, key_id)?;
        let positive_id = |value: &str| {
            value
                .parse::<i64>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or(CloudRelayError::InvalidResponse)
        };
        let key_id = positive_id(key_id)?;
        let group_id = positive_id(group_id)?;
        self.authorized(revision, kind, |access| async move {
            self.api.set_group(kind, &access, key_id, group_id).await
        })
        .await?;
        // Retry the catalog sync independently if the site saved the group.
        Ok(self.sync_session(Some(revision)).await.is_ok())
    }

    /// 当前登录账号的 access token；快过期就先刷新，没登录返回 SessionExpired。
    /// 远程控制的 CloudRelay 隧道拿它当登录凭证。
    pub(crate) async fn current_access_token(&self) -> Result<String, CloudRelayError> {
        self.restore().await;
        let refresh_gate = self.refresh_gate.lock().await;
        let (revision, access, expires_soon) = {
            let state = self.state();
            let session = state
                .session
                .as_ref()
                .ok_or(CloudRelayError::SessionExpired)?;
            (
                state.revision,
                session.access.clone(),
                session.expires_soon(),
            )
        };
        drop(refresh_gate);
        if expires_soon {
            return self.refresh_access(revision, &access).await;
        }
        Ok(access)
    }

    /// 强制换一枚新的 access token，不等它自然过期。
    ///
    /// 隧道被 relay 以 401 拒绝时用它：那说明账户服务端已经不认手里这枚令牌了
    /// （提前吊销、服务器换了签名密钥），继续拿同一枚重试只会一直被拒。
    /// 没登录返回 SessionExpired；没有 refresh token 的会话也只能报 SessionExpired。
    pub(crate) async fn force_refresh_access_token(&self) -> Result<String, CloudRelayError> {
        self.restore().await;
        let (revision, previous) = {
            let state = self.state();
            let session = state
                .session
                .as_ref()
                .ok_or(CloudRelayError::SessionExpired)?;
            (state.revision, session.access.clone())
        };
        self.refresh_access(revision, &previous).await
    }

    pub(crate) async fn sync_keys(&self) -> Result<(), CloudRelayError> {
        if self.restore().await && self.state().session.is_some() {
            return Ok(());
        }
        let retry = {
            let state = self.state();
            if state.session.is_none() {
                state
                    .device
                    .saved_login
                    .clone()
                    .map(|saved| (state.revision, saved))
            } else {
                None
            }
        };
        if let Some((revision, saved)) = retry {
            return self.restore_session(revision, saved).await;
        }
        self.sync_current().await
    }

    async fn sync_current(&self) -> Result<(), CloudRelayError> {
        let _gate = self.sync_gate.lock().await;
        self.sync_session(None).await
    }

    // Caller holds sync_gate, including across any related key writes.
    pub(super) async fn sync_session(
        &self,
        expected_revision: Option<u64>,
    ) -> Result<(), CloudRelayError> {
        let (revision, kind, account) = {
            let mut state = self.state();
            if expected_revision.is_some_and(|revision| revision != state.revision) {
                return Err(CloudRelayError::StaleSession);
            }
            let session = state
                .session
                .as_ref()
                .ok_or(CloudRelayError::StaleSession)?;
            let identity = (state.revision, session.kind, session.account.clone());
            state.syncing = true;
            state.error = None;
            identity
        };
        let result = async {
            if let Ok(capabilities) = self.api.capabilities().await {
                let mut state = self.state();
                if state.revision != revision {
                    return Err(CloudRelayError::StaleSession);
                }
                state.capabilities = capabilities;
                state.capabilities_known = true;
            }
            let keys = match self.collect_catalog(revision, kind, &account).await {
                Err(CloudRelayError::SyncFailed) => {
                    self.collect_catalog(revision, kind, &account).await?
                }
                result => result?,
            };
            self.publish_catalog(revision, &account, keys)
        }
        .await;

        // If the vault was locked at sign-in, a later successful key sync can
        // persist the grant too. Never save a token in the middle of rotation.
        let _refresh = self.refresh_gate.lock().await;
        let mut state = self.state();
        if state.revision == revision || state.session.is_none() {
            state.syncing = false;
        }
        if state.revision == revision {
            match result {
                Ok(()) => {
                    state.phase = CloudRelayPhase::SignedIn;
                    if state.device.saved_login.is_none() && state.memory_snapshot.is_none() {
                        if let Some(refresh) =
                            state.session.as_ref().and_then(|s| s.refresh.clone())
                        {
                            if let Err(error) =
                                self.save_refresh(&mut state, &account, kind, &refresh)
                            {
                                state.error = Some(error);
                            }
                            self.reap_unused(&mut state);
                        }
                    }
                }
                Err(error) => {
                    state.error = Some(error);
                    if matches!(
                        error,
                        CloudRelayError::Network | CloudRelayError::RateLimited
                    ) {
                        state.phase = CloudRelayPhase::Offline;
                    }
                }
            }
        }
        result
    }

    pub(crate) async fn logout(&self) -> Result<(), CloudRelayError> {
        let _gate = self.refresh_gate.lock().await;
        let token = {
            let mut state = self.state();
            let token = match state.session.take() {
                Some(session) => session.refresh.map(|refresh| (session.kind, refresh)),
                None => state.device.saved_login.as_ref().and_then(|saved| {
                    self.vault
                        .load(&saved.refresh_reference)
                        .ok()
                        .flatten()
                        .map(|refresh| (saved.kind, refresh))
                }),
            };
            state.revision = state.revision.wrapping_add(1);
            state.generation = state.generation.wrapping_add(1);
            if let Some(cancel) = state.browser_cancel.take() {
                let _ = cancel.send(true);
            }
            state.totp_token = None;
            state.phase = CloudRelayPhase::SignedOut;
            state.notice_acknowledged = true;
            state.error = None;
            state.syncing = false;
            self.forget_refresh(&mut state);
            self.forget_catalog(&mut state);
            token
        };
        if let Some((kind, token)) = token {
            if self.api.revoke(kind, &token).await.is_err() {
                let mut state = self.state();
                if state.phase == CloudRelayPhase::SignedOut {
                    state.error = Some(CloudRelayError::RevocationFailed);
                }
                return Err(CloudRelayError::RevocationFailed);
            }
        }
        Ok(())
    }
}
