//! CloudRelay 编辑与原生客户端写入使用同一可恢复提交目标。

use serde_json::Value;

use crate::app_config::AppType;
use crate::error::AppError;
use crate::live::project::claude::{direct_patch, ClaudeProjection, PROXY_TOKEN_PLACEHOLDER};
use crate::mode::operation::AppWrite;
use crate::mode::state::{op, PendingTarget};
use crate::provider::{CloudRelayEditScope, Provider};
use crate::services::cloudrelay::providers::{self as cloudrelay, save::EditTarget};
use crate::store::AppState;

use super::agy_editor::{AgyEdits, ConfigWrite};
use super::claude_editor::{ConflictPolicy, EditorPlan};
use super::codex_direct::{Owner, Target};
use super::editor_toml::TomlEdits;
use super::gemini_editor::GeminiEdits;
use super::{
    agy_direct, agy_editor, claude_editor, codex_direct, codex_editor, gemini_direct,
    gemini_editor, grok_direct, grok_editor, EditorSave, SwitchResult,
};

/// 各客户端编辑器识别出的全局字段改动，关键字段由原生投影负责。
#[derive(Default)]
pub(crate) struct CloudRelayEditorPlan {
    pub(crate) claude: Option<EditorPlan>,
    pub(crate) codex: Option<TomlEdits>,
    pub(crate) gemini: Option<GeminiEdits>,
    pub(crate) grok: Option<TomlEdits>,
    pub(crate) agy: Option<AgyEdits>,
    pub(crate) on_conflict: ConflictPolicy,
}

impl CloudRelayEditorPlan {
    pub(crate) fn from_display(
        app: &AppType,
        stored: &Provider,
        base: &Value,
        edited: &Value,
        on_conflict: ConflictPolicy,
    ) -> Result<Self, AppError> {
        let mut plan = Self {
            on_conflict,
            ..Self::default()
        };
        match app {
            AppType::Claude => {
                plan.claude = Some(claude_editor::plan_save(
                    Some(&stored.settings_config),
                    edited,
                    base,
                )?);
            }
            AppType::Codex => {
                plan.codex = Some(
                    codex_editor::plan_save(
                        Some(&stored.settings_config),
                        edited,
                        base,
                        &codex_editor::Origin::row(&stored.settings_config)?,
                        false,
                        false,
                        on_conflict,
                    )?
                    .edits,
                );
            }
            AppType::Gemini => {
                plan.gemini = Some(
                    gemini_editor::plan_save(
                        Some(&stored.settings_config),
                        edited,
                        base,
                        on_conflict,
                    )?
                    .edits,
                );
            }
            AppType::GrokBuild => {
                plan.grok = Some(grok_editor::plan_cloudrelay_edits(
                    edited,
                    base,
                    on_conflict,
                )?);
            }
            AppType::Agy => {
                plan.agy = Some(agy_editor::plan_save(edited, base, on_conflict)?.edits);
            }
            _ => {}
        }
        Ok(plan)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.claude.as_ref().is_none_or(EditorPlan::is_empty)
            && self.codex.as_ref().is_none_or(TomlEdits::is_empty)
            && self
                .gemini
                .as_ref()
                .is_none_or(|edits| !edits.touches_env() && !edits.touches_settings())
            && self.grok.as_ref().is_none_or(TomlEdits::is_empty)
            && self.agy.as_ref().is_none_or(AgyEdits::is_empty)
    }

    /// 显式启用或重新投影时，把已保存的用户覆盖叠到当前客户端显示之上。
    pub(crate) fn persisted(
        state: &AppState,
        app: &AppType,
        provider: &Provider,
        scope: CloudRelayEditScope,
    ) -> Result<Self, AppError> {
        if cloudrelay::managed_meta(provider)
            .and_then(|meta| meta.local_edits.as_ref())
            .is_none()
        {
            return Ok(Self::default());
        }
        let settings = &provider.settings_config;
        let category = provider.category.as_deref();
        // 使用原生预览取得实时全局字段。公开编辑入口还会叠加 localEdits，不能作为底。
        let base = match app {
            AppType::Claude => claude_editor::view(state, settings)?,
            AppType::Codex => {
                codex_editor::view(state, settings, category, provider.meta.as_ref())?
            }
            AppType::Gemini => gemini_editor::view(state, settings, category)?,
            AppType::GrokBuild => {
                let preview = cloudrelay::hydrate(app, provider, PROXY_TOKEN_PLACEHOLDER)?;
                grok_editor::view(state, &preview.settings_config, category)?
            }
            AppType::Agy => agy_editor::view(state, settings, category)?,
            _ => return Ok(Self::default()),
        }
        .settings;
        let mut displayed = provider.clone();
        displayed.settings_config = base.clone();
        let edited = cloudrelay::edits::apply_provider(app, displayed, provider, scope)?;
        Self::from_display(
            app,
            provider,
            &base,
            &edited.settings_config,
            ConflictPolicy::KeepMine,
        )
    }
}

pub(crate) fn apply_cloudrelay_edit_live(
    state: &AppState,
    app: &AppType,
    before: &Provider,
    effective: &Provider,
    target: &EditTarget,
    editor: Option<&EditorSave>,
    displayed: Option<(&Value, &Value)>,
) -> Result<(), AppError> {
    if app.spec().additive {
        return super::cloudrelay_edit_additive::apply(state, app, before, effective, target);
    }
    if !crate::mode::ownership::allows_automatic_route_writes(&state.db, app)? {
        return target.commit(&state.db, app);
    }
    let plan = match (editor, displayed) {
        (Some(editor), Some((base, displayed))) => {
            CloudRelayEditorPlan::from_display(app, before, base, displayed, editor.on_conflict)?
        }
        _ => CloudRelayEditorPlan::default(),
    };
    if futures::executor::block_on(crate::mode::controller::apply_cloudrelay_edit_locked(
        state, app, target, &plan,
    ))
    .map_err(AppError::Message)?
    {
        return Ok(());
    }
    let payload =
        serde_json::to_value(target).map_err(|source| AppError::JsonSerialize { source })?;
    let pending = PendingTarget {
        cloudrelay_edit: Some(payload),
        ..PendingTarget::default()
    };
    let mode = crate::mode::current::mode_state(app);
    let direct =
        crate::mode::current::provider_for(&state.db, app, crate::mode::current::Purpose::Direct)?;
    if !mode.attached && direct.as_deref() == Some(effective.id.as_str()) {
        let (previous, next) = target
            .native_pair(state, app)?
            .ok_or_else(|| AppError::Config("CloudRelay 当前条目缺少直连启用记录".into()))?;
        return write_direct(
            state,
            app,
            op::APPLY,
            Some(&previous),
            &next,
            &plan,
            pending,
        );
    }
    if target.placements.is_empty() {
        return target.commit(&state.db, app);
    }
    AppWrite::begin(&state.db, app.as_str())?.run(op::APPLY, &[], pending)?;
    Ok(())
}

pub(super) fn write_direct(
    state: &AppState,
    app: &AppType,
    op_name: &str,
    previous: Option<&Provider>,
    provider: &Provider,
    plan: &CloudRelayEditorPlan,
    pending: PendingTarget,
) -> Result<(), AppError> {
    match app {
        AppType::Claude => {
            let previous = previous.map(|row| ClaudeProjection::of(&row.settings_config));
            let mut patch = direct_patch(
                previous.as_ref(),
                &ClaudeProjection::of(&provider.settings_config),
            );
            super::claude_official::strip_from_patch(&mut patch);
            super::claude_official::with_login_switch(Some(provider), || {
                claude_editor::run_with_edits(
                    &state.db,
                    op_name,
                    Some(&patch),
                    pending,
                    plan.claude.as_ref(),
                    plan.on_conflict,
                )
            })?;
        }
        AppType::Codex => {
            let owner = previous.map_or(Owner::None, Owner::Provider);
            let spec = Target::Direct(Some(provider));
            let prepared = codex_direct::prepare(&state.codex_oauth_manager, &owner, &spec)?;
            let planned = codex_direct::plan(&state.db, &owner, &spec, &prepared)?;
            codex_direct::run_with_edits(
                &state.db,
                op_name,
                planned,
                &prepared,
                pending,
                plan.codex.as_ref(),
            )?;
        }
        AppType::Gemini => {
            let projection = gemini_direct::projection(provider)?;
            gemini_direct::run_with_edits(
                &state.db,
                op_name,
                Some(&projection),
                pending,
                plan.gemini.as_ref(),
            )?;
        }
        AppType::GrokBuild => {
            let projection = grok_direct::projection(provider)?;
            let login = grok_direct::prepare_login(&state.xai_oauth_manager, provider)?;
            grok_direct::run(
                &state.db,
                op_name,
                previous,
                Some(&projection),
                pending,
                plan.grok.as_ref(),
                login.as_ref(),
            )?;
        }
        AppType::Agy => {
            let previous = previous.and_then(|row| agy_direct::projection(row).ok());
            let projection = agy_direct::projection(provider)?;
            let key_fields =
                crate::live::project::agy::direct_patch(previous.as_ref(), &projection);
            let patch = ConfigWrite {
                edits: plan.agy.as_ref(),
                key_fields: Some(&key_fields),
            };
            agy_direct::run(&state.db, op_name, Some(&patch), pending)?;
        }
        AppType::ClaudeDesktop => {
            crate::claude_desktop_config::write_direct(
                &state.db,
                op_name,
                Some(provider),
                pending,
            )?;
        }
        _ => return Err(AppError::Config("Invalid CloudRelay direct client".into())),
    }
    Ok(())
}

pub(super) fn switch_direct(
    state: &AppState,
    app: &AppType,
    previous: Option<&Provider>,
    provider: &Provider,
    plan: &CloudRelayEditorPlan,
) -> Result<SwitchResult, AppError> {
    write_direct(
        state,
        app,
        op::SWITCH,
        previous,
        provider,
        plan,
        PendingTarget::pointer(Some(provider.id.clone())),
    )?;
    let mut result = SwitchResult::default();
    if app == &AppType::Claude {
        if let Err(error) = super::McpService::sync_enabled_for_app(state, app) {
            log::warn!("切换供应商后重投影 claude MCP 失败（将在下次同步时自愈）: {error}");
        }
    }
    if app == &AppType::Codex
        && !crate::settings::preserve_codex_official_auth_on_switch()
        && crate::codex_config::get_codex_auth_path().exists()
    {
        result.warnings.push("codex_auth_cleanup_failed".into());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use crate::live::engine::DeviceStore;
    use crate::mode::{operation::failpoint, state as mode_state};
    use crate::provider::{CloudRelayProviderMeta, ProviderMeta};
    use crate::services::provider::claude_direct;
    use crate::test_support::TestHome;
    use serde_json::json;
    use serial_test::serial;
    use std::fs;
    use std::sync::Arc;

    fn claude() -> Provider {
        Provider::with_id(
            "cloudrelay-edit-test".into(),
            "Fixture".into(),
            json!({"env":{
                "ANTHROPIC_BASE_URL":"https://relay.example",
                "ANTHROPIC_AUTH_TOKEN":"synthetic-key",
                "ANTHROPIC_MODEL":"old-model"
            }}),
            None,
        )
    }

    fn seed(path: &std::path::Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    #[serial]
    fn cloudrelay_edit_native_globals_and_row_recover_as_one_target() {
        for point in ["pending", "marked", "published:0", "target"] {
            let _home = TestHome::new();
            let app = AppType::Claude;
            let state = AppState::new(Arc::new(Database::memory().unwrap()));
            let before = claude();
            state.db.save_provider(&app, &before).unwrap();
            seed(
                &claude_direct::settings_file().path,
                r#"{"theme":"old","permissions":{"allow":["Bash"]}}"#,
            );
            let base = claude_editor::view(&state, &before.settings_config)
                .unwrap()
                .settings;
            let mut edited = base.clone();
            edited["theme"] = json!("custom");
            edited["env"]["ANTHROPIC_MODEL"] = json!("custom-model");
            let plan = CloudRelayEditorPlan::from_display(
                &app,
                &before,
                &base,
                &edited,
                ConflictPolicy::Refuse,
            )
            .unwrap();
            let mut next = before.clone();
            next.settings_config["env"]["ANTHROPIC_MODEL"] = json!("custom-model");
            let mut persisted = next.clone();
            persisted.settings_config["env"]["ANTHROPIC_AUTH_TOKEN"] = json!("");
            let target = EditTarget {
                provider: persisted.clone(),
                placements: Vec::new(),
            };
            let pending = PendingTarget {
                cloudrelay_edit: Some(serde_json::to_value(&target).unwrap()),
                ..PendingTarget::default()
            };
            failpoint::crash_at(Some(point));
            let result = write_direct(
                &state,
                &app,
                op::APPLY,
                Some(&before),
                &next,
                &plan,
                pending,
            );
            failpoint::crash_at(None);
            assert!(result.is_err(), "{point}");
            if point != "target" {
                assert_eq!(
                    state
                        .db
                        .get_provider_by_id(&before.id, &app)
                        .unwrap()
                        .unwrap()
                        .settings_config,
                    before.settings_config,
                    "{point}"
                );
            }
            let store = DeviceStore::for_device();
            let pending = mode_state::pending(&store, app.as_str()).unwrap().unwrap();
            assert_eq!(
                pending.target.cloudrelay_edit,
                Some(serde_json::to_value(&target).unwrap())
            );
            let next_state = AppState::new(state.db.clone());
            crate::mode::operation::settle(&next_state.db, app.as_str()).unwrap();
            assert!(mode_state::pending(&store, app.as_str()).unwrap().is_none());
            let live: Value =
                serde_json::from_slice(&fs::read(claude_direct::settings_file().path).unwrap())
                    .unwrap();
            let actual = next_state
                .db
                .get_provider_by_id(&before.id, &app)
                .unwrap()
                .unwrap();
            if point == "pending" {
                assert_eq!(actual.settings_config, before.settings_config);
                assert_eq!(live["theme"], "old");
            } else {
                assert_eq!(actual.settings_config, persisted.settings_config, "{point}");
                assert_eq!(live["theme"], "custom", "{point}");
                assert_eq!(live["env"]["ANTHROPIC_MODEL"], "custom-model", "{point}");
            }
            assert_eq!(live["permissions"]["allow"], json!(["Bash"]), "{point}");
        }
    }

    #[test]
    #[serial]
    fn cloudrelay_edit_saved_advanced_fields_apply_when_enabled() {
        let _home = TestHome::new();
        let app = AppType::Claude;
        let state = AppState::new(Arc::new(Database::memory().unwrap()));
        let mut provider = claude();
        seed(
            &claude_direct::settings_file().path,
            r#"{"theme":"old","permissions":{"allow":["Bash"]}}"#,
        );
        let mut before = provider.clone();
        before.settings_config = claude_editor::view(&state, &provider.settings_config)
            .unwrap()
            .settings;
        let mut edited = before.clone();
        edited.settings_config["theme"] = json!("custom");
        let edits =
            cloudrelay::edits::diff_provider(&app, &before, &edited, CloudRelayEditScope::Direct)
                .unwrap();
        provider.meta = Some(ProviderMeta {
            cloudrelay: Some(CloudRelayProviderMeta {
                local_edits: Some(edits),
                ..Default::default()
            }),
            ..Default::default()
        });
        state.db.save_provider(&app, &provider).unwrap();
        // 编辑未启用条目期间，另一项全局设置也发生了变化。
        seed(
            &claude_direct::settings_file().path,
            r#"{"theme":"external","permissions":{"allow":["Read"]}}"#,
        );
        let plan =
            CloudRelayEditorPlan::persisted(&state, &app, &provider, CloudRelayEditScope::Direct)
                .unwrap();
        assert!(!plan.is_empty());
        switch_direct(&state, &app, None, &provider, &plan).unwrap();
        let live: Value =
            serde_json::from_slice(&fs::read(claude_direct::settings_file().path).unwrap())
                .unwrap();
        assert_eq!(live["theme"], "custom");
        assert_eq!(live["permissions"]["allow"], json!(["Read"]));
        assert_eq!(
            crate::mode::current::provider_for(
                &state.db,
                &app,
                crate::mode::current::Purpose::Direct
            )
            .unwrap(),
            Some(provider.id)
        );
    }

    #[test]
    #[serial]
    fn cloudrelay_edit_saved_toml_global_preserves_live_comments_and_foreign_fields() {
        let _home = TestHome::new();
        let app = AppType::Codex;
        let state = AppState::new(Arc::new(Database::memory().unwrap()));
        let mut provider = Provider::with_id(
            "cloudrelay-codex-edit-test".into(),
            "Fixture".into(),
            json!({
                "auth":{"OPENAI_API_KEY":"synthetic-key"},
                "config":"model_provider = 'custom'\nmodel = 'custom-model'\n[model_providers.custom]\nname = 'Fixture'\nbase_url = 'https://relay.example/v1'\nwire_api = 'responses'\n"
            }),
            None,
        );
        let path = crate::codex_config::get_codex_config_path();
        seed(
            &path,
            "# retained comment\napproval_policy = 'on-request'\nsandbox_mode = 'read-only'\n",
        );
        let mut before = provider.clone();
        before.settings_config = codex_editor::view(&state, &provider.settings_config, None, None)
            .unwrap()
            .settings;
        let mut edited = before.clone();
        let mut document: toml_edit::DocumentMut = edited.settings_config["config"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        document["approval_policy"] = toml_edit::value("never");
        edited.settings_config["config"] = json!(document.to_string());
        let edits =
            cloudrelay::edits::diff_provider(&app, &before, &edited, CloudRelayEditScope::Direct)
                .unwrap();
        provider.meta = Some(ProviderMeta {
            cloudrelay: Some(CloudRelayProviderMeta {
                local_edits: Some(edits),
                ..Default::default()
            }),
            ..Default::default()
        });
        state.db.save_provider(&app, &provider).unwrap();
        let plan =
            CloudRelayEditorPlan::persisted(&state, &app, &provider, CloudRelayEditScope::Direct)
                .unwrap();
        assert!(!plan.is_empty());
        switch_direct(&state, &app, None, &provider, &plan).unwrap();
        let text = fs::read_to_string(path).unwrap();
        let document: toml::Value = text.parse().unwrap();
        assert_eq!(document["approval_policy"].as_str(), Some("never"));
        assert_eq!(document["sandbox_mode"].as_str(), Some("read-only"));
        assert_eq!(document["model"].as_str(), Some("custom-model"));
        assert!(text.contains("# retained comment"));
    }
}
