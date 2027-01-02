use super::*;
use serde_json::json;

#[test]
fn rejects_logs_containing_private_or_display_fields() {
    let mut attempt = json!({"channelId":"p","slotId":"primary","result":"failed",
        "durationMs":10,"errorCode":"upstream_auth","body":"SENTINEL-PRIVATE"});
    assert!(serde_json::from_value::<journal::Attempt>(attempt.clone()).is_err());
    attempt.as_object_mut().unwrap().remove("body");
    assert!(serde_json::from_value::<journal::Attempt>(attempt.clone()).is_ok());
    attempt["channelLabel"] = json!("SENTINEL-PRIVATE");
    assert!(serde_json::from_value::<journal::Attempt>(attempt).is_err());
}

#[test]
fn journal_keeps_only_500_unique_local_requests_and_filters_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let mut data = Vec::new();
    let mut next = json!({"turn":uuid::Uuid::new_v4().to_string(),"requestId":"","atMs":0,"result":"failed","errorCode":"payload-sentinel","attempts":[]});
    for i in 0..501 {
        next["requestId"] = json!(uuid::Uuid::new_v4().to_string());
        next["atMs"] = json!(i);
        data.push(next.clone());
    }
    std::fs::write(&path, serde_json::to_vec(&data[..500]).unwrap()).unwrap();
    let row = serde_json::from_value::<journal::Record>(next.clone()).unwrap();
    journal::append(&path, row).unwrap();
    let saved = journal::read(&path).unwrap();
    assert_eq!(saved.len(), 500);
    assert_eq!(saved[0].at_ms, 1);
    assert!(!std::fs::read_to_string(&path)
        .unwrap()
        .contains("payload-sentinel"));
    assert!(journal::append(&path, serde_json::from_value(next).unwrap()).is_err());
    std::fs::write(&path, r#"[{"turn":"private"}]"#).unwrap();
    assert!(journal::read(&path).is_err());
    journal::clear_at(&path).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), "[]");
}

#[cfg(unix)]
#[test]
fn journal_will_not_follow_a_link() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.json");
    let target = dir.path().join("other");
    std::fs::write(&target, "[]").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(journal::read(&path).is_err());
    assert!(journal::clear_at(&path).is_err());
    assert!(std::fs::symlink_metadata(path).unwrap().is_symlink());
}
#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn stopping_twice_is_safe() {
    shutdown().await;
    shutdown().await;
    assert_eq!(status().phase, "stopped");
}

#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn registration_is_exclusive_and_shutdown_waits_for_cleanup() {
    let started = register(|progress, stop| async move {
        progress.publish("waiting", None, None);
        let _ = stop.await;
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(started.phase, "waiting");
    assert!(matches!(register(|_,_|async { Ok(()) }).await,Err(code) if code=="cursorAgentBusy"));
    let ((), ()) = tokio::join!(shutdown(), shutdown());
    assert_eq!(status().phase, "stopped");
    assert!(
        register(|_, _| async { Err("cursorHelperUnavailable".into()) })
            .await
            .is_err()
    );
    assert_eq!(status().phase, "failed");
    shutdown().await;
}

#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn existing_editor_waits_for_normal_exit_and_can_be_canceled() {
    let start = register(|progress, mut stop| async move {
        tokio::select! {
            _ = &mut stop => Ok(()),
            _ = wait_for_exit(&progress, || Ok(true)) => panic!("still running"),
        }
    })
    .await
    .unwrap();
    assert_eq!(start.phase, "waitingForExit");
    shutdown().await;
    assert_eq!(status().phase, "stopped");

    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
    let start = register(|progress, stop| async move {
        let waited = wait_for_exit(&progress, || {
            Ok(RUNNING.swap(false, std::sync::atomic::Ordering::SeqCst))
        })
        .await?;
        assert!(waited);
        progress.publish("waiting", None, None);
        let _ = stop.await;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(start.phase, "waitingForExit");
    tokio::time::timeout(Duration::from_secs(5), async {
        while status().phase != "waiting" {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    shutdown().await;
}

#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn catalog_and_rejection_do_not_confirm_model_usage() {
    shutdown().await;
    let (tx, rx) = tokio::sync::oneshot::channel();
    register(|progress, stop| async move {
        progress.publish("waiting", None, None);
        let _ = tx.send(progress.clone());
        let _ = stop.await;
        Ok(())
    })
    .await
    .unwrap();
    let progress = rx.await.unwrap();
    progress.catalog_requested();
    assert_eq!(status().phase, "waiting");
    assert!(status().catalog_requested);
    assert_eq!(status().protocol, None);
    progress.update("connected", Some("classic"), None, Some("old".into()));
    progress.catalog_requested();
    assert_eq!(status().phase, "connected");
    progress.rejected("cursorAgentSelection");
    assert_eq!(status().phase, "waiting");
    assert_eq!(status().code.as_deref(), Some("cursorAgentSelection"));
    assert!(status().last_request_id.is_none());
    progress.binding_error();
    progress.rejected("cursorAgentHistory");
    assert_eq!(status().code.as_deref(), Some("cursorAgentBinding"));
    drop(progress);
    shutdown().await;
}

#[tokio::test]
async fn control_frames_are_bounded_and_reject_unknown_payload_fields() {
    for reason in ["selection", "history", "untrusted-text"] {
        let data = format!("{{\"kind\":\"rejected\",\"data\":{{\"reason\":\"{reason}\"}}}}\n")
            .into_bytes();
        let frame = pipe::read_frame(&mut data.as_slice(), &mut Vec::new()).await;
        assert_eq!(frame.is_ok(), reason != "untrusted-text");
    }
    let mut bytes=br#"{"kind":"seen","data":{"protocol":"inference","method":"RunInference","body":"SENTINEL"}}
"#.as_slice();
    assert!(pipe::read_frame(&mut bytes, &mut Vec::new()).await.is_err());
    let mut data = vec![b' '; (4 << 20) + 10];
    data.extend_from_slice(b"{\"kind\":\"stopped\"}\n");
    assert!(pipe::read_frame(&mut data.as_slice(), &mut Vec::new())
        .await
        .is_err());
    let mut data = b"{\"kind\":\"stopped\"}".as_slice();
    assert!(pipe::read_frame(&mut data, &mut Vec::new()).await.is_err());
}

#[tokio::test]
async fn authorization_requires_a_known_agent_protocol() {
    let mut frame = json!({"kind":"authorize","id":9,"data":{
        "turn": Uuid::new_v4().to_string(), "revision": 1, "selection":"auto",
        "channelIds": [Uuid::new_v4().to_string()], "locked":""
    }});
    let parse = |value: &serde_json::Value| format!("{value}\n").into_bytes();
    assert!(
        pipe::read_frame(&mut parse(&frame).as_slice(), &mut Vec::new())
            .await
            .is_err()
    );
    for (protocol, valid) in [
        ("classic", true),
        ("inference", true),
        ("catalog", false),
        ("upload", false),
        ("SENTINEL", false),
    ] {
        frame["data"]["protocol"] = json!(protocol);
        let line = parse(&frame);
        let decoded = pipe::read_frame(&mut line.as_slice(), &mut Vec::new()).await;
        assert_eq!(matches!(decoded, Ok(pipe::Frame::Authorize { .. })), valid);
    }
}

#[cfg(unix)]
fn synthetic_helper(dir: &std::path::Path, action: &str) -> std::path::PathBuf {
    scripted_helper(dir, "check", action)
}

#[cfg(unix)]
pub(super) fn scripted_helper(
    dir: &std::path::Path,
    mode: &str,
    action: &str,
) -> std::path::PathBuf {
    use std::{fs, os::unix::fs::PermissionsExt};
    let path = dir.join("helper");
    let data = json!({"kind":"ready","data":{"port":4242,"certPem":crate::proxy::upstream_pool::test_support::TLS_TEST_CERT_PEM}});
    fs::write(
        &path,
        format!(
            r#"#!/bin/sh
[ "$1" = agent ] || exit 1
IFS= read -r start
[ "$start" = '{{"kind":"{mode}"}}' ] || exit 2
printf '%s\n' '{data}'
{action}
"#
        ),
    )
    .unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    path
}

#[cfg(unix)]
#[tokio::test]
async fn helper_pipe_handshake_shutdown_and_unexpected_eof() {
    let dir = tempfile::tempdir().unwrap();
    let script = synthetic_helper(
        dir.path(),
        r#"
IFS= read -r stop
[ "$stop" = '{"kind":"stop"}' ] || exit 3
printf '%s\n' '{"kind":"stopped"}'
"#,
    );
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    assert_eq!(
        helper.ready(pipe::Mode::CheckCatalog).await.unwrap().port,
        4242
    );
    assert!(helper.close().await);
    let script = synthetic_helper(dir.path(), "exit 0");
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    assert_eq!(
        helper.ready(pipe::Mode::CheckAgent).await.unwrap().port,
        4242
    );
    assert!(helper.next().await.is_err());
    assert!(pipe::Helper::spawn(&dir.path().join("missing")).is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn a_check_only_helper_must_not_request_credentials_even_during_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let auth = json!({"kind":"authorize","id":3,"data":{
        "turn":Uuid::new_v4().to_string(), "revision":1, "selection":"auto",
        "protocol":"inference","channelIds":[Uuid::new_v4().to_string()], "locked":""
    }});
    let script = synthetic_helper(
        dir.path(),
        &format!(
            r#"
IFS= read -r stop
printf '%s\n' '{auth}' '{{"kind":"stopped"}}'
"#
        ),
    );
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    helper.ready(pipe::Mode::CheckAgent).await.unwrap();
    assert!(!helper.close().await);
}

#[cfg(unix)]
#[tokio::test]
async fn closing_without_a_grant_rejects_queued_observations() {
    let dir = tempfile::tempdir().unwrap();
    let unknown = json!({"kind":"observation", "data":{
        "turn":Uuid::new_v4().to_string(), "requestId":Uuid::new_v4().to_string(), "atMs":1,
        "result":"canceled", "errorCode":"canceled", "attempts":[]
    }});
    let script = scripted_helper(
        dir.path(),
        "start",
        &format!(
            r#"
IFS= read -r stop
printf '%s\n' '{unknown}' '{{"kind":"stopped"}}'
"#
        ),
    );
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    helper.ready(pipe::Mode::Start).await.unwrap();
    assert!(!helper.close().await);
}

#[cfg(unix)]
#[tokio::test]
async fn a_hung_helper_cannot_hold_up_shutdown() {
    let dir = tempfile::tempdir().unwrap();
    let script = scripted_helper(dir.path(), "start", "IFS= read -r stop\nexec /bin/sleep 30");
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    helper.ready(pipe::Mode::Start).await.unwrap();
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    let closed = tokio::time::timeout(Duration::from_secs(3), helper.close())
        .await
        .unwrap();
    assert!(!closed);
    assert!(start.elapsed() < Duration::from_millis(2100));
}

#[cfg(unix)]
#[tokio::test]
async fn a_control_pipe_closing_does_not_kill_the_client() {
    let dir = tempfile::tempdir().unwrap();
    let script = synthetic_helper(dir.path(), "exit 0");
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    helper.ready(pipe::Mode::CheckCatalog).await.unwrap();
    let mut client = tokio::process::Command::new("/bin/sleep")
        .arg("2")
        .spawn()
        .unwrap();
    // No peer frames arrive. Keep this lifecycle check independent of native owner APIs.
    let root = peer::Root {
        pid: client.id().unwrap(),
        birth: "synthetic".into(),
        exe: "/bin/sleep".into(),
    };
    let result = pipe::serve(&mut helper, &mut client, root, 4242, None, None).await;
    assert!(matches!(result,Err(code) if code=="cursorHelperPipe"));
    assert!(client.try_wait().unwrap().is_none());
    client.wait().await.unwrap();
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn check_only_probe_separates_catalog_and_agent_evidence_on_a_verified_socket() {
    let catalog = ("catalog", "AvailableModels");
    let classic = ("classic", "RunSSE");
    let inference = ("inference", "RunInference");
    let upload = ("upload", "BidiAppend");
    assert_probe(pipe::Mode::CheckCatalog, &[classic, catalog], catalog).await;
    assert_probe(
        pipe::Mode::CheckAgent,
        &[catalog, upload, inference],
        inference,
    )
    .await;
    assert_probe(pipe::Mode::CheckAgent, &[classic], classic).await;
}

#[cfg(target_os = "macos")]
async fn assert_probe(mode: pipe::Mode, events: &[(&str, &str)], expected: (&str, &str)) {
    use std::{
        net::{TcpListener, TcpStream},
        process::Stdio,
    };
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let conn = TcpStream::connect(server.local_addr().unwrap()).unwrap();
    let _accepted = server.accept().unwrap();
    let client_port = conn.local_addr().unwrap().port();
    let dir = tempfile::tempdir().unwrap();
    let msg = json!({"kind":"peer","id":7,"data":{"clientPort": client_port,"proxyPort":port}});
    let seen = events
        .iter()
        .map(|(protocol, method)| {
            json!({"kind":"seen","data":{"protocol":protocol,"method":method}}).to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let script = synthetic_helper(
        dir.path(),
        &format!(
            r#"
printf '%s\n' '{msg}'
IFS= read -r reply
[ "$reply" = '{{"kind":"reply","id":7,"data":{{"allow":true}}}}' ] || exit 4
printf '%s\n' '{seen}'
IFS= read -r stop
printf '%s\n' '{{"kind":"stopped"}}'
"#
        ),
    );
    let mut helper = pipe::Helper::spawn(&script).unwrap();
    helper.ready(mode).await.unwrap();
    let mut child = tokio::process::Command::new("/bin/sh")
        .args(["-c", "read line"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let keep_alive = child.stdin.take();
    let root = peer::identify(std::process::id(), &std::env::current_exe().unwrap()).unwrap();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        pipe::serve(&mut helper, &mut child, root, port, None, None),
    )
    .await
    .unwrap();
    let seen = result.unwrap();
    assert_eq!((seen.protocol.as_str(), seen.method.as_str()), expected);
    assert!(helper.close().await);
    assert!(child.try_wait().unwrap().is_none());
    drop(keep_alive);
    child.wait().await.unwrap();
}
