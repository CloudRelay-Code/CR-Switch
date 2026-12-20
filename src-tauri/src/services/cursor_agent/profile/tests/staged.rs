use super::*;
use crate::services::cursor_agent::{launch, peer, pipe, status, Progress, Status, STATUS};
use axum::{
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use std::{
    env,
    net::{SocketAddr, TcpListener},
    process::{Command, Stdio},
    time::Duration,
};
use tokio::runtime::Builder;

const TEST: &str = "services::cursor_agent::profile::tests::desktop_staged_helper_probe";
const ARGS: [&str; 4] = [TEST, "--exact", "--ignored", "--nocapture"];
const CHILD: &str = "CRS_TEST_AGENT_CLIENT";
const PICK: &str = "CRS_TEST_AGENT_PICK";
const SUPERVISOR: &str = "CRS_TEST_AGENT_SUPERVISOR";
const PRIMARY_A: &str = "SYNTHETIC-PRIMARY-A";
const SPARE_A: &str = "SYNTHETIC-SPARE-A";
const PRIMARY_B: &str = "SYNTHETIC-PRIMARY-B";
const SSE: &str = concat!(
    "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"SYNTHETIC-OUTPUT\"},\"finish_reason\":\"stop\"}],",
    "\"usage\":{\"prompt_tokens\":91,\"completion_tokens\":7,\"total_tokens\":98}}\n\n",
    "data: [DONE]\n\n"
);
type Calls = Arc<Mutex<Vec<&'static str>>>;

pub(super) fn run() {
    if env::var_os(SUPERVISOR).is_none() {
        // Isolate even constructors that consult the device directory. Do not pass
        // the desktop environment, proxy settings or login credentials to children.
        let temp = tempfile::tempdir().unwrap();
        let mut supervisor = Command::new(env::current_exe().unwrap());
        supervisor.env_clear();
        for name in ["SystemRoot", "WINDIR", "PATH", "DYLD_LIBRARY_PATH"] {
            if let Some(value) = env::var_os(name) {
                supervisor.env(name, value);
            }
        }
        for name in [
            "CC_SWITCH_TEST_HOME",
            "HOME",
            "USERPROFILE",
            "TMP",
            "TEMP",
            "TMPDIR",
        ] {
            supervisor.env(name, temp.path());
        }
        let result = supervisor
            .args(ARGS)
            .env(SUPERVISOR, "1")
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed")
        );
        return;
    }

    assert!(journal::path().starts_with(env::var_os("CC_SWITCH_TEST_HOME").unwrap()));
    if let Ok(port) = env::var(CHILD) {
        Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(client(port.parse().unwrap(), &env::var(PICK).unwrap()));
        return;
    }
    cursor::with_test_credentials(supervise);
}

fn supervise() {
    assert!(!journal::path().exists());
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    let a = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let b = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    for (id, socket, key) in [("a", &a, PRIMARY_A), ("b", &b, PRIMARY_B)] {
        let card = json!({
            "id":id, "name":format!("Provider {id}"), "settingsConfig":{
                "baseUrl":format!("http://{}/v1", socket.local_addr().unwrap()),
                "upstreamProtocol":"chat_completions", "model":"same", "apiKey":key
            }
        });
        cursor::save_provider(&state, serde_json::from_value(card).unwrap(), None).unwrap();
    }
    let backup = cursor::add_backup(&state.db, "a", "Spare", SPARE_A).unwrap();
    let profile = serde_json::from_value(json!({
        "revision":0,"strategy":"manual","retries":5,"control":"native",
        "rows":[
            {"id":"","providerId":"a","model":"same","slotIds":[backup,"primary"],"auto":true},
            {"id":"","providerId":"b","model":"same","slotIds":["primary"],"auto":true}
        ]
    }))
    .unwrap();
    let saved = save(&state, profile).unwrap();

    // The pipe resolves credentials on spawn_blocking workers, after setup.
    let mut builder = Builder::new_current_thread();
    cursor::inherit_test_credentials(&mut builder);
    builder.enable_all().build().unwrap().block_on(async {
        let calls = Calls::default();
        provider(a, "a", calls.clone());
        provider(b, "b", calls.clone());
        for (pick, expected) in [
            ("auto", &["a-primary", "a-spare", "b-primary"][..]),
            ("a", &["a-primary", "a-spare"][..]),
            ("b", &["b-primary"][..]),
        ] {
            let count = journal::recent().unwrap().len();
            session(&state, pick).await;
            assert_eq!(calls.lock().unwrap().as_slice(), expected, "{pick}");
            calls.lock().unwrap().clear();
            let rows = journal::recent().unwrap();
            assert_eq!(rows.len(), count + 1);
            let record = serde_json::to_value(rows.last().unwrap()).unwrap();
            assert!(!record.to_string().contains("SYNTHETIC"));
            assert_eq!(
                record["result"],
                if pick == "a" { "failed" } else { "succeeded" }
            );
            let attempts = record["attempts"].as_array().unwrap();
            assert_eq!(attempts.len(), expected.len());
            assert_eq!(record["errorCode"], attempts.last().unwrap()["errorCode"]);
            for (attempt, &call) in attempts.iter().zip(expected) {
                let success = call == "b-primary";
                let spare = call == "a-spare";
                assert_eq!(attempt["channelId"], saved.rows[usize::from(success)].id);
                assert_eq!(
                    attempt["channelLabel"],
                    if success { "Provider b" } else { "Provider a" }
                );
                assert_eq!(attempt["model"], "same");
                assert_eq!(attempt["slotId"], if spare { &backup } else { "primary" });
                assert_eq!(
                    attempt["slotLabel"],
                    if spare { "Spare" } else { "Primary" }
                );
                if success {
                    assert_eq!(attempt["result"], "succeeded");
                    assert!(attempt["errorCode"].is_null());
                    assert_eq!(attempt["inputTokens"], 91);
                    assert_eq!(attempt["outputTokens"], 7);
                } else {
                    assert_eq!(attempt["result"], "failed");
                    assert_eq!(attempt["errorCode"], "upstream_unavailable");
                }
            }
        }

        // Use the real staged helper with Auto selected in the simulated IDE.
        // The single-card choice must never borrow the advanced Auto pool.
        let version =
            serde_json::to_value(cursor_tools::set_auto_disable(&state, "b", false).unwrap())
                .unwrap();
        cursor_tools::save_model(&state, "b", version["version"].as_str().unwrap(), "next", 0)
            .unwrap();
        let mut profile = saved;
        for (id, result) in [("a", "failed"), ("b", "succeeded")] {
            profile.quick = Some(QuickPick {
                provider_id: id.into(),
                ..Default::default()
            });
            profile = save(&state, profile).unwrap();
            session(&state, &format!("quick-{id}")).await;
            let expected = if id == "a" {
                &["a-primary"][..]
            } else {
                &["b-primary", "b-next"][..]
            };
            assert_eq!(calls.lock().unwrap().as_slice(), expected);
            calls.lock().unwrap().clear();
            let rows = journal::recent().unwrap();
            let record = serde_json::to_value(rows.last().unwrap()).unwrap();
            assert_eq!(record["result"], result);
            assert_eq!(
                record["attempts"][0]["channelLabel"],
                format!("Provider {id}")
            );
            assert_eq!(record["attempts"][0]["slotId"], "primary");
            assert_eq!(
                record["attempts"][0]["model"],
                if id == "b" { "next" } else { "same" }
            );
        }
    });
}

fn provider(socket: TcpListener, id: &'static str, calls: Calls) {
    socket.set_nonblocking(true).unwrap();
    let listener = tokio::net::TcpListener::from_std(socket).unwrap();
    let chat = post(
        move |headers: HeaderMap, Json(body): Json<Value>| async move {
            let auth = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "));
            let slot = match (id, auth) {
                ("a", Some(PRIMARY_A)) => "a-primary",
                ("a", Some(SPARE_A)) => "a-spare",
                ("b", Some(PRIMARY_B)) => "b-primary",
                _ => "invalid credential",
            };
            let switched = body["model"] == "next" && slot == "b-primary";
            let valid = !headers.contains_key("cookie")
                && body["stream"] == true
                && (body["model"] == "same" || switched)
                && body["messages"][0]["content"] == "SYNTHETIC-PROMPT";
            // Neither loading the menu nor authorizing an attempt proves a connection.
            let progress = status();
            calls
                .lock()
                .unwrap()
                .push(if switched && valid && progress.phase == "connected" {
                    "b-next"
                } else if progress.phase != "waiting"
                    || progress.protocol.is_some()
                    || progress.code.is_some()
                {
                    "premature status"
                } else if valid {
                    slot
                } else {
                    "invalid request"
                });
            if slot != "b-primary" {
                return (StatusCode::SERVICE_UNAVAILABLE, "SYNTHETIC-UPSTREAM-ERROR")
                    .into_response();
            }
            ([("Content-Type", "text/event-stream")], SSE).into_response()
        },
    );
    let app = Router::new().route("/v1/chat/completions", chat);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
}

async fn session(state: &AppState, pick: &str) {
    // Use a fresh helper so previous failures cannot cool down the next case.
    let mut helper = pipe::Helper::spawn(&cursor_tools::helper_binary(None).unwrap()).unwrap();
    let ready = helper.ready(pipe::Mode::Start).await.unwrap();
    let trust = launch::trust(&crate::config::device_dir(), &ready.cert_pem, None).unwrap();
    let exe = env::current_exe().unwrap();
    let mut child = tokio::process::Command::new(&exe)
        .args(ARGS)
        .env(CHILD, ready.port.to_string())
        .env(PICK, pick)
        .env("NODE_EXTRA_CA_CERTS", trust.path())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let root = peer::identify(child.id().unwrap(), &exe).unwrap();
    let generation = Uuid::new_v4();
    *STATUS.write().unwrap() = (generation, Status::new("waiting"));
    let (tx, rx) = tokio::sync::watch::channel(status());
    let progress = Progress {
        generation,
        state: tx,
    };
    let serve = pipe::serve(
        &mut helper,
        &mut child,
        root,
        ready.port,
        Some(state),
        Some(&progress),
    );
    let result = tokio::time::timeout(Duration::from_secs(20), serve)
        .await
        .unwrap();
    assert!(helper.close().await);
    assert!(matches!(result, Err(code) if code == "cursorAgentClientExited"));
    assert!(child.wait().await.unwrap().success(), "{pick}");
    assert!(TcpListener::bind(("127.0.0.1", ready.port)).is_ok());
    assert_eq!(rx.borrow().phase, "connected");
    assert_eq!(rx.borrow().protocol, Some("inference"));
    let records = journal::recent().unwrap();
    assert_eq!(
        rx.borrow().last_request_id.as_ref(),
        Some(&records.last().unwrap().request_id)
    );
    assert!(rx.borrow().code.is_none());
}

async fn client(port: u16, pick: &str) {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let pem = std::fs::read(env::var_os("NODE_EXTRA_CA_CERTS").unwrap()).unwrap();
    let cert = reqwest::Certificate::from_pem(&pem).unwrap();
    // The dedicated Agent origin has no official passthrough routes. Both CONNECT
    // and any direct resolution are confined to the helper's loopback socket.
    let client = reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(format!("http://{addr}")).unwrap())
        .resolve("agent.api5.cursor.sh", addr)
        .redirect(reqwest::redirect::Policy::none())
        .use_rustls_tls()
        .tls_built_in_root_certs(false)
        .add_root_certificate(cert)
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let count = journal::recent().unwrap().len();
    let response = client
        .post("https://agent.api5.cursor.sh/aiserver.v1.AiService/AvailableModels")
        .header("Connect-Protocol-Version", "1")
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let menu: Value = response.json().await.unwrap();
    assert!(!menu.to_string().contains("SYNTHETIC"));
    let rows = menu["models"].as_array().unwrap();
    if pick.starts_with("quick-") {
        assert_eq!(rows.len(), if pick == "quick-b" { 2 } else { 1 });
        assert_eq!(rows[0]["clientDisplayName"], "CRS · same");
    } else {
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["clientDisplayName"], "Provider a · same");
        assert_eq!(rows[1]["clientDisplayName"], "Provider b · same");
        assert_ne!(rows[0]["name"], rows[1]["name"]);
    }
    assert!(rows
        .iter()
        .all(|r| r["name"].as_str().is_some_and(journal::uuid)));
    assert_eq!(journal::recent().unwrap().len(), count);

    let model = match pick {
        "auto" | "quick-a" | "quick-b" => "auto",
        "a" => rows[0]["name"].as_str().unwrap(),
        "b" => rows[1]["name"].as_str().unwrap(),
        _ => unreachable!(),
    };
    send_turn(&client, model, !matches!(pick, "a" | "quick-a"), count).await;
    if pick == "quick-b" {
        // The second model comes from the same menu without another profile save.
        assert_eq!(rows[1]["clientDisplayName"], "CRS · next");
        assert_ne!(rows[0]["name"], rows[1]["name"]);
        send_turn(&client, rows[1]["name"].as_str().unwrap(), true, count + 1).await;
    }
}

async fn send_turn(client: &reqwest::Client, model: &str, success: bool, count: usize) {
    let message = serde_json::to_vec(&json!({
        "modelId": model,
        "messages":[{"role":"INFERENCE_MESSAGE_ROLE_USER","text":"SYNTHETIC-PROMPT"}]
    }))
    .unwrap();
    let mut frame = vec![0];
    frame.extend_from_slice(&(message.len() as u32).to_be_bytes());
    frame.extend(message);
    let response = client
        .post("https://agent.api5.cursor.sh/aiserver.v1.InferenceService/Stream")
        .header("Connect-Protocol-Version", "1")
        .header("Content-Type", "application/connect+json")
        .header("Cookie", "session=SYNTHETIC-COOKIE")
        .body(frame)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    check_stream(&response.bytes().await.unwrap(), success);
    // The parent stops serving when this client exits. Wait for its journal write.
    tokio::time::timeout(Duration::from_secs(4), async {
        while journal::recent().unwrap().len() == count {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
}

fn check_stream(mut bytes: &[u8], success: bool) {
    let mut output = String::new();
    let mut final_text = false;
    let mut usage = false;
    loop {
        let flags = bytes[0];
        let len = u32::from_be_bytes(bytes[1..5].try_into().unwrap()) as usize;
        let (payload, rest) = bytes[5..].split_at(len);
        bytes = rest;
        let data: Value = serde_json::from_slice(payload).unwrap();
        let text = data.to_string();
        for private in [PRIMARY_A, SPARE_A, PRIMARY_B, "SYNTHETIC-UPSTREAM-ERROR"] {
            assert!(!text.contains(private));
        }
        if flags == 2 {
            assert!(bytes.is_empty());
            assert_eq!(usage, success);
            if success {
                assert!(data.get("error").is_none());
                assert!(final_text && output == "SYNTHETIC-OUTPUT");
            } else {
                assert!(output.is_empty() && !final_text);
                assert!(data["error"]["code"] == "unavailable");
                assert!(data["error"]["message"] == "provider_error");
            }
            break;
        }
        assert_eq!(flags, 0);
        usage |= data["usage"]["totalTokens"] == 98;
        if let Some(part) = data.get("textPart") {
            output.push_str(part["text"].as_str().unwrap_or_default());
            final_text |= part["isFinal"] == true;
        }
    }
}
