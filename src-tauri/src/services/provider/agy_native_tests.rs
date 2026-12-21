use super::*;
use crate::agy_config::{customizations_dir, gateway_config_path};
use crate::database::Database;
use crate::mode::operation::{self, failpoint};
use crate::services::ProviderService;
use crate::test_support::TestHome;
use serde_json::json;
use serial_test::serial;
use std::{fs, sync::Arc};

fn fixture() -> (TestHome, AppState) {
    let home = TestHome::new();
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    fs::create_dir_all(customizations_dir()).unwrap();
    (home, state)
}

fn write(value: &Value) {
    fs::write(gateway_config_path(), serde_json::to_vec(value).unwrap()).unwrap();
}

fn read() -> Value {
    serde_json::from_slice(&fs::read(gateway_config_path()).unwrap()).unwrap()
}

fn activate(state: &AppState) {
    let key = Provider::with_id(
        "key".into(),
        "Google Official".into(),
        json!({
            "env":{"GEMINI_API_KEY":"synthetic-key","GOOGLE_GEMINI_BASE_URL":"https://relay.test/v1beta"},
            "gateway":{"models":["m1","m2"],"caCertPath":"/test/ca.pem"}
        }),
        None,
    );
    ProviderService::add(state, AppType::Agy, key, true).unwrap();
    assert_eq!(mode(state).unwrap(), AgyMode::Gateway);
}

fn confirm(state: &AppState) -> String {
    let outcome = restore(state, None).unwrap();
    let wire = serde_json::to_string(&outcome).unwrap();
    assert!(!wire.contains("synthetic") && !wire.contains("apiKey"));
    let RestoreOutcome::Confirm { token } = outcome else {
        panic!("expected confirmation")
    };
    token
}

#[test]
#[serial]
fn agy_native_round_trip_preserves_the_card_and_user_settings() {
    let (_home, state) = fixture();
    assert_eq!(mode(&state).unwrap(), AgyMode::Native);
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Unchanged);
    assert!(!gateway_config_path().exists());
    assert!(!crate::settings::agy_follows_native());
    write(&json!({"plugins":{"p":true},"userSettings":{"theme":"dark"}}));
    activate(&state);
    let mut live = read();
    live["sidecars"] = json!(["saved"]);
    write(&live);
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    assert_eq!(
        read(),
        json!({"plugins":{"p":true},"userSettings":{"theme":"dark"},
                              "sidecars":["saved"]})
    );
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    assert_eq!(mode(&state).unwrap(), AgyMode::Native);
    let rows = ProviderService::list(&state, AppType::Agy).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows["key"].settings_config["env"]["GEMINI_API_KEY"],
        "synthetic-key"
    );
    crate::settings::reload_settings().unwrap();
    super::super::live::sync_current_provider_for_app_respecting_mode(&state, &AppType::Agy)
        .unwrap();
    assert!(read().get("gateway").is_none());
    ProviderService::switch(&state, AppType::Agy, "key").unwrap();
    assert_eq!(read()["gateway"]["apiKey"], "synthetic-key");
    let mut live = read();
    live["caCertPath"] = json!("/user/own.pem");
    write(&live);
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    assert_eq!(read()["caCertPath"], "/user/own.pem");
}

#[test]
#[serial]
fn agy_native_confirm_is_one_use_and_bound_to_the_current_blocks() {
    let (_home, state) = fixture();
    activate(&state);
    let mut live = read();
    live["gateway"]["customHeaders"]["X-Owner"] = json!("external");
    write(&live);
    let original = fs::read(gateway_config_path()).unwrap();
    let old = confirm(&state);
    assert_eq!(fs::read(gateway_config_path()).unwrap(), original);
    assert_eq!(
        ProviderService::current(&state, AppType::Agy).unwrap(),
        "key"
    );
    live["models"]["defaultModelId"] = json!("external-model");
    write(&live);
    assert_eq!(restore(&state, Some(&old)).unwrap(), RestoreOutcome::Stale);
    assert_eq!(read(), live);
    let token = confirm(&state);
    live["plugins"] = json!({"external":true});
    write(&live);
    assert_eq!(
        restore(&state, Some(&token)).unwrap(),
        RestoreOutcome::Applied
    );
    assert_eq!(read(), json!({"plugins":{"external":true}}));
    assert_eq!(
        restore(&state, Some(&token)).unwrap(),
        RestoreOutcome::Stale
    );
}

#[test]
#[serial]
fn agy_native_checks_model_only_changes_and_replaced_keys() {
    let (_home, state) = fixture();
    activate(&state);
    let original = read();
    let mut model = original.clone();
    model["models"]["list"][0]["label"] = json!("external label");
    write(&model);
    let model_token = confirm(&state);
    assert_eq!(read(), model);
    let mut replaced = original.clone();
    replaced["gateway"]["apiKey"] = json!("replacement");
    write(&replaced);
    assert_eq!(
        restore(&state, Some(&model_token)).unwrap(),
        RestoreOutcome::Stale
    );
    let ticket = confirm(&state);
    assert_eq!(read(), replaced);
    assert_eq!(
        restore(&state, Some(&ticket)).unwrap(),
        RestoreOutcome::Applied
    );
    assert_eq!(read(), json!({}));
    ProviderService::switch(&state, AppType::Agy, "key").unwrap();
    assert_eq!(read(), original);
}

#[test]
#[serial]
fn agy_native_unowned_gateway_and_imported_defaults() {
    let (_home, state) = fixture();
    let live =
        json!({"gateway":{"enabled":true,"apiKey":"synthetic-import","url":"https://relay.test"}});
    write(&live);
    assert_eq!(mode(&state).unwrap(), AgyMode::Check);
    let _cancelled = confirm(&state);
    assert_eq!(read(), live);
    assert!(ProviderService::import_default_config(&state, AppType::Agy).unwrap());
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    assert_eq!(read(), json!({}));
    ProviderService::switch(&state, AppType::Agy, "default").unwrap();
    let mut live = read();
    live["gateway"]["newOption"] = json!(true);
    write(&live);
    let _cancelled = confirm(&state);
    assert_eq!(read(), live);
}

#[test]
#[serial]
fn agy_native_does_not_choose_a_bound_card_or_require_google_credentials() {
    use crate::provider::{AuthBinding, AuthBindingSource, ProviderMeta};
    let (_home, state) = fixture();
    activate(&state);
    let mut bound = Provider::with_id("bound".into(), "Google".into(), json!({"env":{}}), None);
    bound.category = Some("official".into());
    bound.meta = Some(ProviderMeta {
        auth_binding: Some(AuthBinding {
            source: AuthBindingSource::ManagedAccount,
            auth_provider: Some("agy_oauth".into()),
            account_id: Some("not-on-device".into()),
        }),
        ..Default::default()
    });
    state.db.save_provider(&AppType::Agy, &bound).unwrap();
    fs::remove_file(gateway_config_path()).unwrap();
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    assert!(!gateway_config_path().exists());
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    // 只模拟已选自建卡的指针，不调用账号管理。
    crate::settings::set_current_provider(&AppType::Agy, Some("bound")).unwrap();
    assert_eq!(mode(&state).unwrap(), AgyMode::OfficialCard);
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Unchanged);
    assert_eq!(
        ProviderService::current(&state, AppType::Agy).unwrap(),
        "bound"
    );
}

#[test]
#[serial]
fn agy_native_refuses_unreadable_config_and_late_changes() {
    let (_home, state) = fixture();
    activate(&state);
    let before = read();
    for invalid in ["{", "[]", "null", "", " \t\n", "\u{feff} \n"] {
        fs::write(gateway_config_path(), invalid).unwrap();
        assert!(mode(&state).is_err());
        assert!(restore(&state, None).is_err());
        assert_eq!(fs::read_to_string(gateway_config_path()).unwrap(), invalid);
    }
    write(&before);
    failpoint::on_before_publish(Some(Box::new(|_, path| {
        fs::write(path, br#"{"gateway":{"enabled":true,"apiKey":"late"}}"#).unwrap();
    })));
    let result = restore(&state, None);
    failpoint::on_before_publish(None);
    assert!(result.is_err());
    assert_eq!(read()["gateway"]["apiKey"], "late");
    assert_eq!(
        ProviderService::current(&state, AppType::Agy).unwrap(),
        "key"
    );
    let _pending = confirm(&state);
}

const EXTERNAL_EDIT: &str = r#"{"gateway":{"enabled":true,"unknown":true},"plugins":["new"]}"#;

fn assert_external_edit_preserved(state: &AppState) {
    assert_eq!(
        fs::read_to_string(gateway_config_path()).unwrap(),
        EXTERNAL_EDIT
    );
    assert!(!operation::has_pending("agy"));
    assert!(!crate::settings::agy_follows_native());
    assert_eq!(
        ProviderService::current(state, AppType::Agy).unwrap(),
        "key"
    );
}

#[test]
#[serial]
fn agy_native_rejects_an_edit_after_the_publish_marker() {
    let (_home, state) = fixture();
    activate(&state);
    failpoint::edit_before_agy_replace(EXTERNAL_EDIT);
    let result = restore(&state, None);
    assert!(result.is_err());
    assert_external_edit_preserved(&state);
}

#[test]
#[serial]
fn agy_native_recovery_rechecks_before_replacing_the_file() {
    let (_home, state) = fixture();
    activate(&state);
    failpoint::crash_at(Some("marked"));
    let interrupted = restore(&state, None);
    failpoint::crash_at(None);
    assert!(interrupted.is_err());
    failpoint::edit_before_agy_replace(EXTERNAL_EDIT);
    let recovered = operation::settle(&state.db, "agy").unwrap();
    assert_external_edit_preserved(&state);
    assert!(matches!(
        recovered,
        Some(operation::RecoveryOutcome::Abandoned { .. })
    ));
}

#[test]
#[serial]
fn agy_native_recovery_distinguishes_staged_and_published_files_after_an_edit() {
    for point in ["marked", "published:0"] {
        let (_home, state) = fixture();
        activate(&state);
        failpoint::crash_at(Some(point));
        let interrupted = restore(&state, None);
        failpoint::crash_at(None);
        assert!(interrupted.is_err());
        fs::write(gateway_config_path(), EXTERNAL_EDIT).unwrap();
        operation::recover_on_startup(&state.db);
        if point == "marked" {
            assert_external_edit_preserved(&state);
        } else {
            assert_eq!(
                fs::read_to_string(gateway_config_path()).unwrap(),
                EXTERNAL_EDIT
            );
            assert!(crate::settings::agy_follows_native());
            assert!(!operation::has_pending("agy"));
        }
    }
}

#[test]
#[serial]
fn agy_native_recovery_follows_publication() {
    let (_home, state) = fixture();
    activate(&state);
    failpoint::crash_at(Some("pending"));
    let before = restore(&state, None);
    failpoint::crash_at(None);
    assert!(before.is_err());
    operation::settle(&state.db, "agy").unwrap();
    assert_eq!(
        ProviderService::current(&state, AppType::Agy).unwrap(),
        "key"
    );
    assert_eq!(read()["gateway"]["enabled"], true);
    failpoint::crash_at(Some("published:0"));
    let after = restore(&state, None);
    failpoint::crash_at(None);
    assert!(after.is_err());
    operation::recover_on_startup(&state.db);
    crate::settings::reload_settings().unwrap();
    assert_eq!(mode(&state).unwrap(), AgyMode::Native);
    assert!(crate::settings::agy_follows_native());
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    assert!(read().get("gateway").is_none());
}

#[test]
#[serial]
fn agy_native_keeps_missing_selection_until_confirmed() {
    let (_home, state) = fixture();
    crate::settings::set_current_provider(&AppType::Agy, Some("missing")).unwrap();
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    crate::settings::reload_settings().unwrap();
    assert_eq!(
        crate::mode::current::local_direct_pointer(&AppType::Agy).as_deref(),
        Some("missing")
    );
    assert_eq!(mode(&state).unwrap(), AgyMode::Check);
    let live = json!({"gateway":{"enabled":true, "unknown":true}, "caCertPath":"/other.pem"});
    write(&live);
    let token = confirm(&state);
    crate::settings::reload_settings().unwrap();
    assert_eq!(
        crate::mode::current::local_direct_pointer(&AppType::Agy).as_deref(),
        Some("missing")
    );
    crate::settings::set_current_provider(&AppType::Agy, Some("another")).unwrap();
    assert_eq!(
        restore(&state, Some(&token)).unwrap(),
        RestoreOutcome::Stale
    );
    assert_eq!(read(), live);
    let token = confirm(&state);
    assert_eq!(
        restore(&state, Some(&token)).unwrap(),
        RestoreOutcome::Applied
    );
    assert_eq!(read(), json!({"caCertPath":"/other.pem"}));
}

#[test]
#[serial]
fn agy_native_db_fallback_requires_no_local_choice() {
    let (_home, state) = fixture();
    activate(&state);
    crate::settings::set_current_provider(&AppType::Agy, None).unwrap();
    assert_eq!(
        ProviderService::current(&state, AppType::Agy).unwrap(),
        "key"
    );
    assert_eq!(mode(&state).unwrap(), AgyMode::Gateway);
    crate::settings::set_current_provider(&AppType::Agy, Some("missing")).unwrap();
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    assert_eq!(mode(&state).unwrap(), AgyMode::Check);
    let _cancelled = confirm(&state);
    assert_eq!(read()["gateway"]["enabled"], true);
    crate::settings::set_current_provider(&AppType::Agy, None).unwrap();
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    state.db.set_current_provider(&AppType::Agy, "key").unwrap();
    assert_eq!(ProviderService::current(&state, AppType::Agy).unwrap(), "");
    assert_eq!(mode(&state).unwrap(), AgyMode::Native);
}

#[test]
#[serial]
fn agy_native_failed_confirmation_cannot_be_replayed() {
    let (_home, state) = fixture();
    let live = json!({"models":{"list":["unknown"]}});
    write(&live);
    let token = confirm(&state);
    fs::write(gateway_config_path(), "{").unwrap();
    assert!(restore(&state, Some(&token)).is_err());
    write(&live);
    assert_eq!(
        restore(&state, Some(&token)).unwrap(),
        RestoreOutcome::Stale
    );
    assert_eq!(read(), live);
}

#[test]
#[serial]
fn agy_native_pointer_only_restoration_keeps_file_bytes() {
    let (_home, state) = fixture();
    activate(&state);
    let unchanged = br#"{  "plugins" : [ "leave alone" ]  }"#;
    fs::write(gateway_config_path(), unchanged).unwrap();
    assert_eq!(mode(&state).unwrap(), AgyMode::Check);
    assert_eq!(restore(&state, None).unwrap(), RestoreOutcome::Applied);
    assert_eq!(fs::read(gateway_config_path()).unwrap(), unchanged);
    assert!(crate::settings::agy_follows_native());
}

#[test]
#[serial]
fn agy_native_older_confirmation_does_not_consume_the_latest() {
    let (_home, state) = fixture();
    let live = json!({"gateway":{"enabled":false}, "models":{"unknown":true}});
    write(&live);
    let first = confirm(&state);
    let latest = confirm(&state);
    assert_eq!(
        restore(&state, Some(&first)).unwrap(),
        RestoreOutcome::Stale
    );
    assert_eq!(read(), live);
    assert_eq!(
        restore(&state, Some(&latest)).unwrap(),
        RestoreOutcome::Applied
    );
    assert_eq!(read(), json!({}));
}
