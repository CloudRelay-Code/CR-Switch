use super::*;
use crate::error::AppError;

const RELEASE: &str = include_str!("../fixtures/upstream-4.0.46-v30.sql");
const UPGRADED_TABLES: &str = include_str!("../fixtures/upgraded-v30-tables.sql");

fn release_at_port(port: u16) -> rusqlite::Result<Connection> {
    let sql = RELEASE.replace(
        "listen_port INTEGER NOT NULL DEFAULT 15721",
        &format!("listen_port INTEGER NOT NULL DEFAULT {port}"),
    );
    let db = Connection::open_in_memory()?;
    db.execute_batch(&sql)?;
    Ok(db)
}

#[test]
fn schema_compat_accepts_release_and_crs_port_shapes() -> anyhow::Result<()> {
    for (port, id) in [(15721, V30_IDS[0]), (15722, V30_IDS[1])] {
        let db = release_at_port(port)?;
        assert_eq!(schema_id(&db)?, id);
        assert_eq!(
            classify_snapshot(&db)?,
            SchemaDisposition::Compatible(SchemaAdapter::AntigravityProxyV1)
        );
        db.execute_batch("INSERT INTO proxy_config(app_type,listen_port,max_retries,default_cost_multiplier,enabled) VALUES ('agy',15888,14,'2.2',1);
            INSERT INTO settings VALUES ('test-receipt','synthetic'); ANALYZE;")?;
        Database::apply_schema_migrations_on_conn(&db)?;
        assert_eq!(schema_id(&db)?, id);
        assert_eq!(Database::get_user_version(&db)?, 30);

        db.execute_batch(UPGRADED_TABLES)?;
        assert_ne!(schema_id(&db)?, id);
        assert_eq!(
            classify_snapshot(&db)?,
            SchemaDisposition::Compatible(SchemaAdapter::AntigravityProxyV1)
        );
    }
    Ok(())
}

#[test]
#[serial_test::serial]
fn schema_compat_opens_and_preserves_upgraded_v30() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
    let dir = crate::config::get_app_config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("cc-switch.db");
    let writer = Connection::open(&path)?;
    writer.execute_batch(RELEASE)?;
    writer.execute_batch(UPGRADED_TABLES)?;
    writer.execute_batch(
        "ALTER TABLE proxy_request_logs ADD COLUMN \"request_compression\" TEXT;
         PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         INSERT INTO settings(key,value) VALUES ('upgrade-marker','keep me');
         INSERT INTO skills(id,name,directory,enabled_codex,enabled_zcode)
             VALUES ('test-skill','Test skill','test-skill',1,1);
         INSERT INTO proxy_request_logs(request_id,provider_id,app_type,model,latency_ms,
             status_code,created_at,request_compression)
             VALUES ('test-log','test-provider','codex','test-model',10,200,1,'zstd');",
    )?;
    let original_id = schema_id(&writer)?;
    assert!(!V30_IDS.contains(&original_id.as_str()));

    let database = Database::init()?;
    assert_eq!(
        database.get_setting("upgrade-marker")?.as_deref(),
        Some("keep me")
    );
    drop(writer);
    database.set_setting("after-upgrade", "persisted")?;
    let sql = database.export_sql_string()?;
    database.import_sql_string(&sql)?;
    drop(database);

    let reopened = Database::init()?;
    assert_eq!(
        reopened.get_setting("after-upgrade")?.as_deref(),
        Some("persisted")
    );
    let snapshots = home.path().join(".cr-switch/schema-compat/snapshots");
    let original = std::fs::read_dir(snapshots)?
        .find_map(|entry| {
            let conn = Connection::open_with_flags(
                entry.ok()?.path(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .ok()?;
            let marker: String = conn
                .query_row(
                    "SELECT value FROM settings WHERE key='upgrade-marker'",
                    [],
                    |row| row.get(0),
                )
                .ok()?;
            (marker == "keep me").then_some(conn)
        })
        .expect("pre-write snapshot with the committed WAL row");
    let current = reopened.conn.lock().unwrap();
    for conn in [&original, &current] {
        assert_eq!(Database::get_user_version(conn)?, 30);
        assert_eq!(schema_id(conn)?, original_id);
        assert!(conn.query_row(
            "SELECT enabled_codex AND enabled_zcode FROM skills WHERE id='test-skill'",
            [],
            |row| row.get::<_, bool>(0),
        )?);
        assert_eq!(
            conn.query_row(
                "SELECT request_compression FROM proxy_request_logs WHERE request_id='test-log'",
                [],
                |row| row.get::<_, String>(0),
            )?,
            "zstd"
        );
    }
    Ok(())
}

#[test]
fn schema_compat_rejects_unverified_shapes() -> anyhow::Result<()> {
    for change in [
        "ALTER TABLE settings ADD COLUMN surprising TEXT",
        "ALTER TABLE skills ADD COLUMN surprising TEXT",
        "ALTER TABLE proxy_request_logs ADD COLUMN request_compression TEXT NOT NULL DEFAULT ''",
        "CREATE TABLE surprise (id INTEGER)",
        "CREATE INDEX more ON settings(value)",
        "DROP INDEX idx_providers_failover; CREATE INDEX idx_providers_failover ON providers(app_type DESC)",
        "DROP INDEX idx_providers_failover; CREATE INDEX idx_providers_failover ON providers(lower(app_type))",
        "CREATE TRIGGER more AFTER DELETE ON providers BEGIN SELECT 1; END",
        "CREATE VIEW more AS SELECT * FROM settings",
        "PRAGMA user_version=31",
    ] {
        let db = release_at_port(15721)?;
        db.execute_batch(change)?;
        let before = (schema_id(&db)?, Database::get_user_version(&db)?);
        assert_eq!(classify_snapshot(&db)?, SchemaDisposition::Unsupported, "{change}");
        assert!(Database::apply_schema_migrations_on_conn(&db).is_err());
        assert_eq!(before,(schema_id(&db)?, Database::get_user_version(&db)?));
    }
    for sql in [
        RELEASE.replace(",'agy'", ""),
        RELEASE.replace(
            "listen_port INTEGER NOT NULL DEFAULT 15721",
            "listen_port INTEGER NOT NULL DEFAULT 15723",
        ),
    ] {
        let db = Connection::open_in_memory()?;
        db.execute_batch(&sql)?;
        assert_eq!(classify_snapshot(&db)?, SchemaDisposition::Unsupported);
    }
    Ok(())
}

#[test]
fn schema_compat_keeps_native_migrations_at_29() -> Result<(), AppError> {
    let db = Connection::open_in_memory()?;
    Database::create_tables_on_conn(&db)?;
    Database::apply_schema_migrations_on_conn(&db)?;
    assert_eq!(Database::get_user_version(&db)?, 29);
    Database::set_user_version(&db, 28)?;
    Database::apply_schema_migrations_on_conn(&db)?;
    assert_eq!(Database::get_user_version(&db)?, 29);
    let db = release_at_port(15721)?;
    Database::create_tables_on_conn(&db)?;
    assert_eq!(schema_id(&db)?, V30_IDS[0]);
    Ok(())
}

#[test]
fn schema_compat_signed_rules_only_allow_plain_query_indexes() -> anyhow::Result<()> {
    for (change, expected) in [
        ("", true),
        ("CREATE INDEX signed_index ON settings(value DESC)", true),
        ("DROP INDEX idx_model_pricing_nocase", true),
        ("CREATE UNIQUE INDEX signed_index ON settings(value)", false),
        (
            "CREATE INDEX signed_index ON settings(value) WHERE value IS NOT NULL",
            false,
        ),
        ("CREATE INDEX signed_index ON settings(lower(value))", false),
        ("CREATE VIEW signed_view AS SELECT * FROM settings", false),
        (
            "CREATE TRIGGER signed_trigger AFTER DELETE ON settings BEGIN SELECT 1; END",
            false,
        ),
        ("ALTER TABLE settings ADD COLUMN signed_column TEXT", false),
    ] {
        let db = release_at_port(15721)?;
        db.execute_batch("PRAGMA user_version=31;")?;
        db.execute_batch(change)?;
        let rules = super::super::compat_catalog::for_test(31, &schema_id(&db)?);
        assert_eq!(
            matches!(
                classify_snapshot_with_rules(&db, &rules)?,
                SchemaDisposition::Compatible(_)
            ),
            expected,
            "{change}"
        );
    }
    Ok(())
}

#[test]
#[serial_test::serial]
fn schema_compat_catalog_source_roundtrips() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let _env = crate::test_support::EnvVars::new().set("CC_SWITCH_TEST_HOME", home.path());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../deploy/cr-switch-download/catalog.json");
    let catalog: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    let mut verified = std::collections::BTreeSet::new();
    for port in [15721, 15722] {
        let db = Database::memory()?;
        let src = release_at_port(port)?;
        src.execute(
            "INSERT INTO proxy_config(app_type,listen_port,max_retries) VALUES ('agy',15888,14)",
            [],
        )?;
        let identifier = schema_id(&src)?;
        let sql = Database::dump_sql(&src, &[])?;
        // Exercise the normal staging path and actual DAO reads and writes.
        db.import_sql_string(&sql)?;
        db.set_setting("catalog-read-write", "fixture")?;
        assert_eq!(
            db.get_setting("catalog-read-write")?.as_deref(),
            Some("fixture")
        );
        assert_eq!(schema_id(&db.conn.lock().unwrap())?, identifier);
        let app = crate::app_config::AppType::Agy;
        let mut proxy = futures::executor::block_on(db.get_proxy_config_for_app(&app))?;
        assert_eq!(proxy.max_retries, 14);
        proxy.max_retries = 12;
        futures::executor::block_on(db.update_proxy_config_for_app(proxy))?;
        assert_eq!(
            db.conn.lock().unwrap().query_row(
                "SELECT listen_port, max_retries FROM proxy_config WHERE app_type='agy'",
                [],
                |r| Ok((r.get::<_, u16>(0)?, r.get::<_, u16>(1)?))
            )?,
            (15888, 12)
        );
        verified.insert((30, identifier, "AntigravityProxyV1".to_string()));
    }
    for rule in catalog["rules"].as_array().expect("catalog rules") {
        let descriptor = (
            rule["userVersion"].as_i64().expect("version"),
            rule["schemaId"].as_str().expect("schema ID").to_owned(),
            rule["adapter"].as_str().expect("adapter").to_owned(),
        );
        assert!(
            verified.contains(&descriptor),
            "No passing DAO fixture for a catalog rule: {descriptor:?}"
        );
    }
    Ok(())
}

#[test]
fn schema_admission_retries_if_a_wal_appears_during_checkpointed_read() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("source.db");
    let db = Connection::open(&path)?;
    db.execute_batch(RELEASE)?;
    db.execute_batch("PRAGMA journal_mode=WAL; INSERT INTO settings VALUES ('marker','before')")?;
    drop(db);
    let loc = crate::database::admission::DbLocation::existing(&path);
    let mut writer = None;
    let mut attempts = 0;
    let result = source_snapshot::read(&path, &loc, |reader| {
        let value = reader
            .query_row("SELECT value FROM settings WHERE key='marker'", [], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| loc.sqlite(&path, "open_failed", e))?;
        attempts += 1;
        if writer.is_none() {
            let db = Connection::open(&path).map_err(|e| loc.sqlite(&path, "open_failed", e))?;
            db.execute_batch(
                "PRAGMA wal_autocheckpoint=0; UPDATE settings SET value='after' WHERE key='marker'",
            )
            .map_err(|e| loc.sqlite(&path, "open_failed", e))?;
            writer = Some(db);
        }
        Ok(value)
    })?;
    assert_eq!(result, "after");
    assert_eq!(attempts, 2);
    Ok(())
}
