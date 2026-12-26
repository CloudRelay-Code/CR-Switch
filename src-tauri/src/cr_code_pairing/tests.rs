use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use reqwest::{Client, StatusCode};
use ring::signature::KeyPair;
use serde::Deserialize;
use serde_json::{json, Value};
use serial_test::serial;
use tempfile::tempdir;
use tokio::process::Command;

use super::bridge::{Bridge, Desktop};
use super::{gateway, MobileControl};
use crate::test_support::{EnvVars, TestHome};
use crate::{AppState, AppType, Database, Provider, ProviderService};

fn fixture() -> AppState {
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let claude = Provider::with_id(
        "fixture".into(),
        "Fixture".into(),
        json!({"env":{"ANTHROPIC_BASE_URL":"https://fixture.invalid","ANTHROPIC_AUTH_TOKEN":"fixture-only"}}),
        None,
    );
    state.db.save_provider(&AppType::Claude, &claude).unwrap();
    state
}

fn client() -> Client {
    Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(3))
        .build()
        .unwrap()
}

fn check_snapshot(value: &Value) {
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(value["proxy_running"], false);
    let apps = value["apps"].as_array().unwrap();
    assert_eq!(apps.len(), 2);
    for (app, id) in apps.iter().zip(["claude", "codex"]) {
        assert_eq!(app.as_object().unwrap().len(), 3);
        assert_eq!(app["id"], id);
        assert!(app.get("current_provider_id").is_some());
        for provider in app["providers"].as_array().unwrap() {
            assert_eq!(provider.as_object().unwrap().len(), 2);
            assert!(provider["id"].is_string() && provider["name"].is_string());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
async fn bridge_requires_bearer_and_exposes_only_mobile_operations() {
    let _home = TestHome::new();
    let state = fixture();
    let mut bridge = Bridge::bind(Desktop::isolated(state.clone()))
        .await
        .unwrap();
    let url = format!("{}/cr-switch/status", bridge.url);
    let activate = format!("{}/cr-switch/providers/activate", bridge.url);
    let http = client();
    for request in [
        http.get(&url),
        http.get(&url).bearer_auth("wrong"),
        http.get(&url).query(&[("token", "wrong")]),
        http.post(&activate).body("bad json"),
    ] {
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let token = bridge.token().to_owned();
    assert_eq!(
        http.head(&url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        http.get(format!("{}/gateway/config", bridge.url))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    for (body, expected) in [
        (
            json!({"app":"gemini", "provider_id":"fixture"}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"app":"claude", "provider_id":"missing"}),
            StatusCode::NOT_FOUND,
        ),
    ] {
        assert_eq!(
            http.post(&activate)
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            expected
        );
    }
    assert!(http
        .post(&activate)
        .bearer_auth(&token)
        .json(&json!({"app":"claude","provider_id":"fixture","path":"anything"}))
        .send()
        .await
        .unwrap()
        .status()
        .is_client_error());
    let snapshot: Value = http
        .post(&activate)
        .bearer_auth(&token)
        .json(&json!({"app":"claude","provider_id":"fixture"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    check_snapshot(&snapshot);
    assert_eq!(snapshot["apps"][0]["current_provider_id"], "fixture");
    assert_eq!(
        ProviderService::current(&state, AppType::Claude).unwrap(),
        "fixture"
    );
    bridge.close().await;
    assert!(http.get(url).bearer_auth(token).send().await.is_err());
}

#[derive(Deserialize)]
struct LocalInfo {
    listen: String,
    pid: u32,
    instance_id: String,
    local_token: String,
}

fn local_info(home: &Path) -> LocalInfo {
    serde_json::from_slice(&std::fs::read(home.join("gateway.local.json")).unwrap()).unwrap()
}

#[test]
#[serial]
fn pairing_home_follows_the_existing_test_home_override() {
    let production = tempdir().unwrap();
    let testing = tempdir().unwrap();
    let unset = EnvVars::new().remove("CC_SWITCH_TEST_HOME");
    assert_eq!(
        gateway::runtime_home(|| Ok(production.path().into())).unwrap(),
        production.path().join("mobile-control/cr-code")
    );
    let _override = unset.set("CC_SWITCH_TEST_HOME", testing.path());
    assert_eq!(
        gateway::runtime_home(|| panic!("looked up real application data during a test")).unwrap(),
        testing.path().join("mobile-control/cr-code")
    );
}

#[tokio::test(flavor = "multi_thread")]
#[serial]
#[ignore = "set CR_CODE_GATEWAY_BIN to an absolute path to a built CR-Code"]
async fn real_gateway_pair_forward_restart_and_leave_standalone_running() {
    let bin = PathBuf::from(std::env::var_os("CR_CODE_GATEWAY_BIN").unwrap());
    assert!(bin.is_absolute());
    let _home = TestHome::new();
    let state = fixture();
    let app = Desktop::isolated(state);
    let home = gateway::runtime_home(|| panic!("real user profile accessed")).unwrap();
    let control = MobileControl::default();
    assert!(control
        .start(home.join("missing"), home.clone(), app.clone())
        .await
        .is_err());
    let start = || control.start(bin.clone(), home.clone(), app.clone());
    let (first, duplicate) = tokio::join!(start(), start());
    assert!(first.unwrap().running && duplicate.unwrap().running);
    let info = local_info(&home);
    assert!(start().await.unwrap().running);
    assert_eq!(local_info(&home).instance_id, info.instance_id);

    let http = client();
    let url = format!("http://{}/cr-switch/status", info.listen);
    assert!(http
        .get(&url)
        .send()
        .await
        .unwrap()
        .status()
        .is_client_error());
    let snapshot: Value = http
        .get(&url)
        .header("x-niuma-local-token", &info.local_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    check_snapshot(&snapshot);
    let switched: Value = http
        .post(format!(
            "http://{}/cr-switch/providers/activate",
            info.listen
        ))
        .header("x-niuma-local-token", &info.local_token)
        .json(&json!({"app":"claude","provider_id":"fixture"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(switched["apps"][0]["current_provider_id"], "fixture");
    // Exercise the real admin API locally without publishing a pairing code to rendezvous.
    let pair = || async {
        control
            .session
            .lock()
            .await
            .as_ref()
            .unwrap()
            .endpoint
            .pair()
            .await
    };
    let reply = serde_json::to_value(pair().await.unwrap()).unwrap();
    assert!(reply["token"].as_str().is_some_and(|s| !s.is_empty()));
    assert!(reply["expiresAt"].is_string() && reply["code"].is_null());
    let payload: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(reply["token"].as_str().unwrap())
            .unwrap(),
    )
    .unwrap();
    let rng = ring::rand::SystemRandom::new();
    let key = ring::signature::Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let keys = ring::signature::Ed25519KeyPair::from_pkcs8(key.as_ref()).unwrap();
    let complete = || {
        http.post(format!("http://{}/pairing/complete",info.listen))
        .json(&json!({
            "pairing_id":payload["pairing_id"],"pairing_code":payload["pairing_code"],"display_name":"Test mobile",
            "public_key_b64":STANDARD.encode(keys.public_key().as_ref()),"public_key_alg":"ed25519"
        })).send()
    };
    let endpoint = control
        .session
        .lock()
        .await
        .as_ref()
        .unwrap()
        .endpoint
        .clone();
    assert!(endpoint.devices().await.unwrap().is_empty());
    assert!(endpoint.revoke("../gateway").await.is_err());
    assert!(complete().await.unwrap().status().is_success());
    assert!(!complete().await.unwrap().status().is_success());
    let devices = serde_json::to_value(endpoint.devices().await.unwrap()).unwrap();
    assert_eq!(devices[0]["name"], "Test mobile");
    assert!(devices[0]["pairedAt"].is_string());
    assert_eq!(devices[0].as_object().unwrap().len(), 3);

    let independent = tempdir().unwrap();
    let mut other = Command::new(&bin)
        .args([
            "serve",
            "--adapter",
            "mock",
            "--listen",
            "127.0.0.1:0",
            "--no-relay",
            "--no-rendezvous",
            "--db",
        ])
        .arg(independent.path().join("gateway.sqlite"))
        .env("CR_CODE_HOME", independent.path())
        .env_remove("CR_SWITCH_BRIDGE_URL")
        .env_remove("CR_SWITCH_BRIDGE_TOKEN")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let foreign = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(bytes) = std::fs::read(independent.path().join("gateway.local.json")) {
                if let Ok(local) = serde_json::from_slice::<LocalInfo>(&bytes) {
                    if http
                        .get(format!("http://{}/health", local.listen))
                        .send()
                        .await
                        .is_ok()
                    {
                        break local;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    assert_ne!(info.pid, foreign.pid);
    assert_ne!(info.listen, foreign.listen);
    for name in ["gateway.local.json", "gateway.instance", "gateway.pid"] {
        std::fs::copy(independent.path().join(name), home.join(name)).unwrap();
    }
    assert!(pair().await.is_err());
    control.stop().await;
    control.stop().await;
    assert!(http.get(&url).send().await.is_err());
    assert!(http
        .get(format!("http://{}/health", foreign.listen))
        .send()
        .await
        .unwrap()
        .status()
        .is_success());

    assert!(start().await.unwrap().running);
    assert_ne!(info.instance_id, local_info(&home).instance_id);
    let endpoint = control
        .session
        .lock()
        .await
        .as_ref()
        .unwrap()
        .endpoint
        .clone();
    assert_eq!(endpoint.devices().await.unwrap().len(), 1);
    endpoint
        .revoke(devices[0]["id"].as_str().unwrap())
        .await
        .unwrap();
    assert!(endpoint.devices().await.unwrap().is_empty());
    control.closing.send_replace(true);
    control.stop().await;
    assert!(start().await.is_err());
    other.kill().await.unwrap();
}
