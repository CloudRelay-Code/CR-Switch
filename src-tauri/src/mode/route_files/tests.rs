use super::*;
use crate::live::{engine::LiveFile, patch::WholeFile};
use crate::mode::operation::{failpoint, AppWrite, FileChange};
use crate::mode::route_release::ClientReleases;
use crate::mode::state::{op, Contract, Mode, PendingTarget};
use crate::test_support::{EnvVars, TestHome};
use serial_test::serial;
use std::{fs, path::Path};

const ORIGIN: &str = "http://127.0.0.1:31577";

fn route(key: &str) -> ModeState {
    ModeState {
        mode: Some(Mode::Proxy),
        attached: true,
        proxy_route: Some("test".into()),
        contract: Some(Contract {
            version: 1,
            key: key.into(),
            exclusive: Default::default(),
        }),
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

#[test]
#[serial]
fn hot_restore_codex_uses_the_actual_preimage_and_keeps_an_unowned_login() {
    let home = TestHome::new();
    let db = Database::memory().unwrap();
    let config = crate::codex_config::get_codex_config_path();
    let auth = crate::codex_config::get_codex_auth_path();
    let catalog = crate::codex_config::get_codex_model_catalog_path();
    assert!(config.starts_with(home.path()));
    let fresh_direct =
        b"openai_base_url = 'https://cc.example/v1'\n# changed while CRS was preparing\n";
    write(&config, b"model = 'old'\n");
    write(&auth, b"untouched native session");
    let first = format!("openai_base_url = '{ORIGIN}/v1'\n");
    let second = format!("openai_base_url = '{ORIGIN}/v1'\nmodel = 'different'\n");
    failpoint::on_before_publish(Some(Box::new(move |index, file| {
        if index == 0 {
            fs::write(file, fresh_direct).unwrap();
        }
    })));
    let result = AppWrite::begin(&db, AppType::Codex.as_str()).unwrap().run(
        op::ENTER,
        &[
            FileChange {
                file: LiveFile::private(&config),
                patch: &WholeFile::Write(first.into_bytes()),
            },
            FileChange {
                file: LiveFile::shared(&catalog),
                patch: &WholeFile::Write(b"CRS catalog".to_vec()),
            },
        ],
        PendingTarget::mode(route("first")),
    );
    failpoint::on_before_publish(None);
    result.unwrap();
    AppWrite::begin(&db, AppType::Codex.as_str())
        .unwrap()
        .run(
            op::ROUTE,
            &[FileChange {
                file: LiveFile::private(&config),
                patch: &WholeFile::Write(second.as_bytes().to_vec()),
            }],
            PendingTarget::mode(route("second")),
        )
        .unwrap();
    write(&auth, b"client refreshed its login");
    {
        let mut releases = ClientReleases::prepare(&db, ORIGIN).unwrap();
        releases.publish().unwrap();
        assert_eq!(fs::read(&config).unwrap(), fresh_direct);
        assert!(!catalog.exists());
        assert_eq!(fs::read(&auth).unwrap(), b"client refreshed its login");
        // Dropping an uncommitted replacement returns the old generation to service.
    }
    assert_eq!(fs::read(&config).unwrap(), second.as_bytes());
    assert_eq!(fs::read(&catalog).unwrap(), b"CRS catalog");
    assert_eq!(fs::read(&auth).unwrap(), b"client refreshed its login");
    let elsewhere = format!("{second}profile='personal'\n[profiles.personal]\nmodel_provider='cc'\n[model_providers.cc]\nbase_url='http://localhost:31801/v1'\n");
    write(&config, elsewhere.as_bytes());
    assert!(plan(&db, &AppType::Codex, &route("second"), ORIGIN)
        .unwrap()
        .is_none());
    assert_eq!(fs::read_to_string(&config).unwrap(), elsewhere);
}

#[test]
#[serial]
fn hot_restore_skips_a_foreign_gemini_route_and_protects_changed_contract_files() {
    let home = TestHome::new();
    let db = Database::memory().unwrap();
    let env = crate::gemini_config::get_gemini_env_path();
    let settings = crate::gemini_config::get_gemini_settings_path();
    assert!(env.starts_with(home.path()));
    write(&env, b"GOOGLE_GEMINI_BASE_URL=https://direct.example\n");
    write(&settings, b"{}");
    let routed_env = format!("GOOGLE_GEMINI_BASE_URL={ORIGIN}\nGEMINI_API_KEY=PROXY_MANAGED\n");
    AppWrite::begin(&db, AppType::Gemini.as_str())
        .unwrap()
        .run(
            op::ENTER,
            &[
                FileChange {
                    file: LiveFile::private(&env),
                    patch: &WholeFile::Write(routed_env.as_bytes().to_vec()),
                },
                FileChange {
                    file: LiveFile::private(&settings),
                    patch: &WholeFile::Write(
                        br#"{"security":{"auth":{"selectedType":"gemini-api-key"}}}"#.to_vec(),
                    ),
                },
            ],
            PendingTarget::mode(route("current")),
        )
        .unwrap();
    write(
        &settings,
        br#"{"security":{"auth":{"selectedType":"gemini-api-key"}},"client":"edited"}"#,
    );
    assert!(plan(&db, &AppType::Gemini, &route("current"), ORIGIN).is_err());
    assert_eq!(fs::read(&env).unwrap(), routed_env.as_bytes());
    let foreign = b"GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:31234\nGEMINI_API_KEY=PROXY_MANAGED\n";
    write(&env, foreign);
    assert!(plan(&db, &AppType::Gemini, &route("current"), ORIGIN)
        .unwrap()
        .is_none());
    assert_eq!(fs::read(&env).unwrap(), foreign);
}

#[test]
#[serial]
fn hot_restore_keeps_a_client_edit_across_a_crs_listener_move() {
    let home = TestHome::new();
    let db = Database::memory().unwrap();
    let env = crate::gemini_config::get_gemini_env_path();
    assert!(env.starts_with(home.path()));
    write(&env, b"GOOGLE_GEMINI_BASE_URL=https://direct.example\n");
    let first_origin = "http://127.0.0.1:31578";
    let first = format!("GOOGLE_GEMINI_BASE_URL={first_origin}\n");
    let publish = |name, origin: &str| {
        let bytes = format!("GOOGLE_GEMINI_BASE_URL={origin}\n");
        AppWrite::begin(&db, AppType::Gemini.as_str())
            .unwrap()
            .run(
                name,
                &[FileChange {
                    file: LiveFile::private(&env),
                    patch: &WholeFile::Write(bytes.into_bytes()),
                }],
                PendingTarget::mode(route("address")),
            )
            .unwrap();
    };
    publish(op::ENTER, first_origin);
    write(&env, format!("{first}# client edit\n").as_bytes());
    publish(op::ROUTE, ORIGIN);
    assert!(plan(&db, &AppType::Gemini, &route("address"), ORIGIN).is_err());
    assert_eq!(
        fs::read_to_string(env).unwrap(),
        format!("GOOGLE_GEMINI_BASE_URL={ORIGIN}\n")
    );
}

#[test]
#[serial]
fn hot_restore_grok_needs_a_preimage_that_releases_the_retiring_endpoint() {
    let home = TestHome::new();
    let db = Database::memory().unwrap();
    let path = crate::grok_config::get_grok_config_path();
    assert!(path.starts_with(home.path()));
    let config = |origin: &str| {
        format!("[models]\ndefault='chosen'\n[model.chosen]\nmodel='x'\nname='Grok'\nbase_url='{origin}/grokbuild/v1'\napi_backend='openai'\ncontext_window=1000\n")
    };
    let direct = config("https://cc.example");
    let proxied = config(ORIGIN);
    write(&path, direct.as_bytes());
    let mode = route("grok");
    let change = WholeFile::Write(proxied.as_bytes().to_vec());
    AppWrite::begin(&db, AppType::GrokBuild.as_str())
        .unwrap()
        .run(
            op::ENTER,
            &[FileChange {
                file: LiveFile::private(&path),
                patch: &change,
            }],
            PendingTarget::mode(mode.clone()),
        )
        .unwrap();
    let files = plan(&db, &AppType::GrokBuild, &mode, ORIGIN)
        .unwrap()
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].direct.as_deref(), Some(direct.as_bytes()));
    db.route_lifecycle.files.clear();
    assert!(plan(&db, &AppType::GrokBuild, &mode, ORIGIN).is_err());
    // Reattaching to an already proxied file supplies bytes, but restoring
    // those bytes would still route the client to the outgoing listener.
    let changed = format!("{proxied}# new metadata\n");
    AppWrite::begin(&db, AppType::GrokBuild.as_str())
        .unwrap()
        .run(
            op::ATTACH,
            &[FileChange {
                file: LiveFile::private(&path),
                patch: &WholeFile::Write(changed.into_bytes()),
            }],
            PendingTarget::mode(mode.clone()),
        )
        .unwrap();
    assert!(plan(&db, &AppType::GrokBuild, &mode, ORIGIN).is_err());
}

#[test]
#[serial]
fn hot_restore_preserves_another_selected_desktop_profile_and_releases_its_own() {
    use crate::claude_desktop_config::{self, DesktopTarget, PROFILE_ID};
    let home = TestHome::new();
    let _desktop_dirs = EnvVars::new()
        .set("XDG_CONFIG_HOME", home.path().join(".config"))
        .set("LOCALAPPDATA", home.path().join("AppData/Local"));
    let db = Database::memory().unwrap();
    let library = claude_desktop_config::get_config_library_path().unwrap();
    assert!(library.starts_with(home.path()));
    let profile = library.join(format!("{PROFILE_ID}.json"));
    let meta = library.join("_meta.json");
    let route_profile = serde_json::json!({"inferenceProvider":"gateway", "inferenceGatewayBaseUrl": format!("{ORIGIN}/claude-desktop")});
    let mode = route("desktop");
    claude_desktop_config::run(
        &db,
        op::ENTER,
        Some(DesktopTarget::Profile(&route_profile)),
        PendingTarget::mode(mode.clone()),
    )
    .unwrap();
    let expected_meta = fs::read(&meta).unwrap();
    write(&meta, br#"{"appliedId":"foreign"}"#);
    assert!(plan(&db, &AppType::ClaudeDesktop, &mode, ORIGIN)
        .unwrap()
        .is_none());
    write(&meta, &expected_meta);
    let mut releases = ClientReleases::prepare(&db, ORIGIN).unwrap();
    releases.publish().unwrap();
    releases.commit();
    assert!(!profile.exists());
    assert!(!meta.exists());
}
