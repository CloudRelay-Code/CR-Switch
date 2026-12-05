use super::*;
use crate::services::sync_protocol::build_local_snapshot;
use tauri::Manager;

#[tokio::test]
#[serial]
async fn schema_ownership_later_cc_route_survives_background_provider_sync() {
    let home = Home::new();
    let state = recovered_profile(&home, 31023, false, V30Profile::Alongside);
    seed_settings(USER_SETTINGS);
    state
        .db
        .conn
        .lock()
        .unwrap()
        .execute("DELETE FROM proxy_live_backup WHERE app_type='claude'", [])
        .unwrap();
    let notice = crate::mode::ownership::prepare(&state).unwrap();
    assert!(!notice.iter().any(|name| name == "claude"));
    // CC enables a route after CRS has already delivered this generation's startup notice.
    seed_settings(
        r#"{"env":{"ANTHROPIC_BASE_URL":"http://127.0.0.1:31023","ANTHROPIC_AUTH_TOKEN":"PROXY_MANAGED"}}"#,
    );
    let previous = fs::read(settings_path()).unwrap();

    ProviderService::sync_current_provider_for_app(&state, AppType::Claude).unwrap();
    assert_eq!(fs::read(settings_path()).unwrap(), previous);
    assert!(
        app_mode_view(&state, &AppType::Claude)
            .unwrap()
            .takeover_deferred
    );
    assert!(
        !crate::mode::ownership::allows_automatic_route_writes(&state.db, &AppType::Claude)
            .unwrap()
    );
}

enum Restore {
    Sql,
    Binary,
    BinaryCcEdited,
    WebDav,
}

async fn health(
    client: &mut hyper::client::conn::http1::SendRequest<axum::body::Body>,
    address: &str,
) -> Result<http::StatusCode, hyper::Error> {
    use http_body_util::BodyExt;
    let request = http::Request::get("/health")
        .header("Host", address)
        .body(axum::body::Body::empty())
        .unwrap();
    let response = client.send_request(request).await?;
    let status = response.status();
    response.into_body().collect().await?;
    Ok(status)
}

async fn hot_restore(entry: Restore) {
    let home = Home::new();
    let cc_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let cc_port = cc_listener.local_addr().unwrap().port();
    let state = recovered_profile(&home, cc_port, true, V30Profile::Alongside);
    let direct_server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let direct_origin = format!("http://{}", direct_server.local_addr().unwrap());
    let direct = tokio::spawn(async move {
        let routes =
            axum::Router::new().route("/health", axum::routing::get(|| async { "old-direct" }));
        axum::serve(direct_server, routes).await.unwrap();
    });
    state
        .db
        .save_provider(&AppType::Claude, &claude("a", &direct_origin, json!({})))
        .unwrap();
    crate::mode::ownership::prepare(&state).unwrap();
    let raw = raw_listeners(&state);
    let source = home.dir.path().join("source.sql");
    state.db.export_sql(&source).unwrap();
    let backup = state.db.backup_database_file().unwrap().unwrap();
    let snapshot = build_local_snapshot(&state.db).unwrap();
    let before = crate::mode::ownership::scoped(&state.db).unwrap().nonce;
    let mut config = state.db.get_global_proxy_config().await.unwrap();
    config.listen_port = 0;
    state
        .proxy_service
        .update_global_config(&config)
        .await
        .unwrap();
    enter_with_route(&state, &AppType::Claude, false, Some("b"))
        .await
        .unwrap();
    let crs_port = state.proxy_service.get_status().await.unwrap().port;
    assert_ne!(crs_port, cc_port);
    let address = format!("127.0.0.1:{crs_port}");
    let stream = tokio::net::TcpStream::connect(&address).await.unwrap();
    let (mut client, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    assert!(health(&mut client, &address).await.unwrap().is_success());
    let foreign_codex = fs::read(codex_config_path()).unwrap();
    let mut live = settings();
    live["hooks"] = json!({"userHook": "edited after claim"});
    let cc_edited = matches!(entry, Restore::BinaryCcEdited);
    if cc_edited {
        live["env"]["ANTHROPIC_BASE_URL"] = json!(format!("http://127.0.0.1:{cc_port}"));
        live["env"]["ANTHROPIC_AUTH_TOKEN"] = json!("changed-by-cc");
    }
    seed_settings(&live.to_string());
    let active_config = fs::read(settings_path()).unwrap();
    let app = tauri::test::mock_builder()
        .manage(state.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();

    let invalid = home.dir.path().join("invalid.sql");
    fs::write(&invalid, b"not a CRS backup").unwrap();
    assert!(crate::commands::import_config_from_file(
        invalid.to_string_lossy().into_owned(),
        app.state()
    )
    .await
    .is_err());
    assert!(state.proxy_service.get_status().await.unwrap().running);
    assert_eq!(fs::read(settings_path()).unwrap(), active_config);
    assert!(health(&mut client, &address).await.unwrap().is_success());
    assert_eq!(
        crate::mode::ownership::scoped(&state.db).unwrap().nonce,
        before
    );

    match entry {
        Restore::Sql => {
            crate::commands::import_config_from_file(
                source.to_string_lossy().into_owned(),
                app.state(),
            )
            .await
            .unwrap();
        }
        Restore::Binary | Restore::BinaryCcEdited => {
            crate::commands::restore_db_backup(
                app.state(),
                backup.file_name().unwrap().to_str().unwrap().to_owned(),
            )
            .await
            .unwrap();
        }
        Restore::WebDav => {
            let dav = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base_url = format!("http://{}", dav.local_addr().unwrap());
            let artifacts = Arc::new(snapshot);
            let router =
                axum::Router::new().fallback(axum::routing::get(move |uri: axum::http::Uri| {
                    let artifacts = artifacts.clone();
                    async move {
                        match uri.path().rsplit('/').next().unwrap_or_default() {
                            "manifest.json" => artifacts.manifest_bytes.clone(),
                            "db.sql" => artifacts.db_sql.clone(),
                            "skills.zip" => artifacts.skills_zip.clone(),
                            name => panic!("unexpected WebDAV artifact: {name}"),
                        }
                    }
                }));
            let server = tokio::spawn(async move { axum::serve(dav, router).await.unwrap() });
            crate::settings::set_webdav_sync_settings(Some(crate::settings::WebDavSyncSettings {
                enabled: true,
                base_url,
                username: "test".into(),
                password: "test".into(),
                ..Default::default()
            }))
            .unwrap();
            crate::commands::webdav_sync_download(app.state())
                .await
                .unwrap();
            server.abort();
        }
    }

    assert_ne!(
        crate::mode::ownership::scoped(&state.db).unwrap().nonce,
        before
    );
    assert!(
        !state.proxy_service.get_status().await.unwrap().running,
        "old database's listener is still running"
    );
    assert!(
        std::net::TcpListener::bind(("127.0.0.1", crs_port)).is_ok(),
        "old CRS socket is still bound"
    );
    assert!(
        health(&mut client, &address).await.is_err(),
        "an existing keep-alive connection served the new database"
    );
    assert_eq!(raw_listeners(&state), raw);
    assert_eq!(settings()["hooks"], live["hooks"]);
    if cc_edited {
        assert_eq!(settings()["env"], live["env"]);
    } else {
        assert_eq!(settings()["env"]["ANTHROPIC_BASE_URL"], direct_origin);
        assert_eq!(settings()["env"]["ANTHROPIC_AUTH_TOKEN"], "sk-a");
        let direct_client = reqwest::Client::builder().no_proxy().build().unwrap();
        let restored_origin = settings()["env"]["ANTHROPIC_BASE_URL"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(
            direct_client
                .get(format!("{restored_origin}/health"))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap(),
            "old-direct",
        );
    }
    direct.abort();
    assert_eq!(fs::read(codex_config_path()).unwrap(), foreign_codex);
    assert!(std::net::TcpStream::connect(("127.0.0.1", cc_port)).is_ok());
    assert!(!mode(&AppType::Claude).attached);
    assert!(
        !crate::mode::ownership::allows_automatic_route_writes(&state.db, &AppType::Claude)
            .unwrap()
    );
    let after_release = settings()["env"].clone();
    let error = enter_with_route(&state, &AppType::Claude, false, Some("b"))
        .await
        .expect_err("the restored generation uses the CC port and requires a new claim");
    assert!(error.contains("port"), "{error}");
    assert_eq!(settings()["env"], after_release);
    assert!(!state.proxy_service.is_running().await);
}

#[tokio::test]
#[serial]
async fn schema_ownership_hot_sql_restore_retires_only_crs_listener() {
    hot_restore(Restore::Sql).await;
}

#[tokio::test]
#[serial]
async fn schema_ownership_hot_binary_restore_retires_only_crs_listener() {
    hot_restore(Restore::Binary).await;
}

#[tokio::test]
#[serial]
async fn schema_ownership_hot_restore_preserves_ccs_later_route() {
    hot_restore(Restore::BinaryCcEdited).await;
}

#[tokio::test]
#[serial]
async fn schema_ownership_hot_webdav_download_retires_only_crs_listener() {
    hot_restore(Restore::WebDav).await;
}

#[tokio::test]
#[serial]
async fn schema_ownership_hot_restore_keeps_generation_during_client_switch() {
    let home = Home::new();
    let state = recovered_profile(&home, 31023, false, V30Profile::Alongside);
    crate::mode::ownership::prepare(&state).unwrap();
    let old = crate::mode::ownership::scoped(&state.db).unwrap();
    let sql = state.db.export_sql_string().unwrap();

    let switching = lock_settled(&state, &AppType::Claude).await.unwrap();
    let error = state
        .db
        .import_sql_string(&sql)
        .expect_err("active route switch pins its database");
    assert!(error.to_string().contains("retry"), "{error}");
    assert_eq!(
        crate::mode::ownership::scoped(&state.db).unwrap().nonce,
        old.nonce
    );
    drop(switching);

    state.db.import_sql_string(&sql).unwrap();
    assert_ne!(
        crate::mode::ownership::scoped(&state.db).unwrap().nonce,
        old.nonce
    );
}

#[tokio::test]
#[serial]
async fn schema_ownership_failed_database_publish_restores_the_old_client_and_listener() {
    let home = Home::new();
    let state = recovered_profile(&home, 31023, true, V30Profile::Alongside);
    crate::mode::ownership::prepare(&state).unwrap();
    let source = home.dir.path().join("valid.sql");
    state.db.export_sql(&source).unwrap();
    let mut config = state.db.get_global_proxy_config().await.unwrap();
    config.listen_port = 0;
    state
        .proxy_service
        .update_global_config(&config)
        .await
        .unwrap();
    enter_with_route(&state, &AppType::Claude, false, Some("b"))
        .await
        .unwrap();
    let listener = state.proxy_service.get_status().await.unwrap();
    let original_config = fs::read(settings_path()).unwrap();
    let original_nonce = crate::mode::ownership::scoped(&state.db).unwrap().nonce;
    let app = tauri::test::mock_builder()
        .manage(state.clone())
        .build(tauri::test::mock_context(tauri::test::noop_assets()))
        .unwrap();

    // WAL permits staging and safety snapshots while this independent writer holds
    // the live database. Its write lock blocks the final SQLite Backup::step.
    let writer =
        rusqlite::Connection::open(crate::config::get_app_config_dir().join("cc-switch.db"))
            .unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    state
        .db
        .conn
        .lock()
        .unwrap()
        .busy_timeout(std::time::Duration::from_millis(60))
        .unwrap();
    let error = crate::commands::import_config_from_file(
        source.to_string_lossy().into_owned(),
        app.state(),
    )
    .await
    .expect_err("another writer prevents final database publication");
    assert!(
        error.contains("替换主数据库") || error.contains("locked") || error.contains("busy"),
        "{error}"
    );
    assert_eq!(fs::read(settings_path()).unwrap(), original_config);
    assert_eq!(
        crate::mode::ownership::scoped(&state.db).unwrap().nonce,
        original_nonce
    );
    assert!(state.proxy_service.get_status().await.unwrap().running);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    assert!(client
        .get(format!("http://127.0.0.1:{}/health", listener.port))
        .send()
        .await
        .unwrap()
        .status()
        .is_success());
    writer.execute_batch("ROLLBACK").unwrap();
    detach_all(&state).await;
}
