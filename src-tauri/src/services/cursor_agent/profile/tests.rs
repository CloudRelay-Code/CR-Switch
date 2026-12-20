use super::*;
use crate::{database::Database, services::cursor, AppState, AppType};
use serde_json::json;
use std::sync::Arc;

fn card(state: &AppState, id: &str, host: &str, key: &str, edit: bool) {
    cursor::save_provider(
        state,
        serde_json::from_value(json!({
            "id":id, "name":format!("Provider {id}"), "settingsConfig":{
                "baseUrl":host,"upstreamProtocol":"responses","model":"same","apiKey":key
            }
        }))
        .unwrap(),
        edit.then_some(id),
    )
    .unwrap();
}

fn fixture() -> (AppState, Profile) {
    let state = AppState::new(Arc::new(Database::memory().unwrap()));
    card(
        &state,
        "a",
        "https://a.invalid/v1",
        "SYNTHETIC-KEY-A",
        false,
    );
    card(
        &state,
        "b",
        "https://b.invalid/v1",
        "SYNTHETIC-KEY-B",
        false,
    );
    let backup = cursor::add_backup(&state.db, "a", "Spare", "SYNTHETIC-KEY-2").unwrap();
    let profile = serde_json::from_value(json!({
        "revision":0,"strategy":"manual","retries":5,"control":"native",
        "rows":[
            {"id":"","providerId":"a","model":"same","slotIds":[backup,"primary"],"auto":true},
            {"id":"","providerId":"b","model":"same","slotIds":["primary"],"auto":true}
        ]
    }))
    .unwrap();
    (state, profile)
}

fn request(profile: &Profile, picked: &str) -> Authorization {
    Authorization {
        protocol: Rpc::Inference,
        turn: uuid::Uuid::new_v4().to_string(),
        revision: profile.revision,
        selection: picked.to_owned(),
        channel_ids: if picked == "auto" {
            profile
                .rows
                .iter()
                .filter(|r| r.auto)
                .map(|r| r.id.clone())
                .collect()
        } else {
            vec![picked.to_owned()]
        },
        locked: String::new(),
    }
}

#[test]
fn quick_pick_is_exclusive_preserves_advanced_and_switches_without_relaunch() {
    cursor::with_test_credentials(|| {
        let (state, mut p) = fixture();
        p.control = "auto".into();
        let advanced = save(&state, p).unwrap();
        let mut pick = advanced.clone();
        pick.rows.clear();
        pick.quick = Some(QuickPick {
            id: advanced.rows[0].id.clone(),
            provider_id: "a".into(),
            ..Default::default()
        });
        let mut a = save(&state, pick.clone()).unwrap();
        assert!(save(&state, pick).is_err());
        let id = a.quick.as_ref().unwrap().id.clone();
        assert_ne!(id, advanced.rows[0].id);
        let menu = catalog(&state).unwrap();
        assert_eq!(menu["control"], id);
        assert_eq!(menu["rows"].as_array().unwrap().len(), 1);
        assert_eq!(menu["rows"][0]["label"], "CRS · same");
        assert_eq!(menu["rows"][0]["auto"], false);
        let mut turns = Grants::default();
        assert!(turns.authorize(&state, &request(&a, "auto")).is_err());
        assert!(turns
            .authorize(&state, &request(&a, &advanced.rows[0].id))
            .is_err());
        let initial = request(&a, &id);
        let first = turns.authorize(&state, &initial).unwrap();
        assert_eq!(first["routes"][0]["slots"].as_array().unwrap().len(), 1);
        assert_eq!(first["routes"][0]["slots"][0]["key"], "SYNTHETIC-KEY-A");
        a.quick.as_mut().unwrap().provider_id = "b".into();
        let mut b = save(&state, a.clone()).unwrap();
        let other = b.quick.as_ref().unwrap().id.clone();
        assert_ne!(other, id);
        assert_eq!(catalog(&state).unwrap()["control"], other);
        assert!(!turns.confirm(&state, &initial.turn, &format!("{id}/primary")));
        assert!(turns.authorize(&state, &request(&a, &id)).is_err());
        assert!(turns.authorize(&state, &request(&b, &id)).is_err());
        let second = turns.authorize(&state, &request(&b, &other)).unwrap();
        assert_eq!(second["routes"][0]["slots"][0]["key"], "SYNTHETIC-KEY-B");
        assert_eq!(b.control, "auto");
        assert_eq!(b.rows[0].slot_ids, advanced.rows[0].slot_ids);
        b.quick = None;
        save(&state, b).unwrap();
        assert_eq!(
            catalog(&state).unwrap()["rows"].as_array().unwrap().len(),
            2
        );
    });
}

#[test]
fn group_selection_builds_the_menu_once_without_trusting_renderer_model_ids() {
    cursor::with_test_credentials(|| {
        let (state, mut input) = fixture();
        let version =
            serde_json::to_value(cursor_tools::set_auto_disable(&state, "a", false).unwrap())
                .unwrap();
        cursor_tools::save_model(
            &state,
            "a",
            version["version"].as_str().unwrap(),
            "another",
            0,
        )
        .unwrap();
        input.quick = Some(QuickPick {
            provider_id: "a".into(),
            group_id: Some("not-my-group".into()),
            model_ids: BTreeMap::from([("injected".into(), Uuid::new_v4().to_string())]),
            ..Default::default()
        });
        assert!(save(&state, input.clone()).is_err());
        input.quick.as_mut().unwrap().group_id = None;
        let saved = save(&state, input).unwrap();
        let menu = catalog(&state).unwrap();
        let rows = menu["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["label"], "CRS · same");
        assert_eq!(rows[1]["label"], "CRS · another");
        assert_eq!(menu["control"], rows[0]["id"]);
        let mut turns = Grants::default();
        for row in rows {
            let id = row["id"].as_str().unwrap();
            let snap = turns.authorize(&state, &request(&saved, id)).unwrap();
            assert_eq!(snap["routes"][0]["upstreamModel"], row["model"]);
            assert_eq!(snap["routes"][0]["slots"].as_array().unwrap().len(), 1);
        }
        save(&state, saved).unwrap();
        assert_eq!(catalog(&state).unwrap()["rows"], menu["rows"]);
    });
}

#[test]
fn quick_pick_validates_the_saved_model_before_the_first_write() {
    cursor::with_test_credentials(|| {
        let (state, mut p) = fixture();
        p.quick = Some(QuickPick {
            id: String::new(),
            provider_id: "a".into(),
            model: "missing".into(),
            ..Default::default()
        });
        assert!(save(&state, p.clone()).is_err());
        assert!(load(&state).unwrap().is_none());
        p.quick.as_mut().unwrap().model = "same".into();
        let saved = save(&state, p).unwrap();
        assert!(saved.rows.is_empty());
        validate(&state, saved.revision).unwrap();
        assert_eq!(load(&state).unwrap().unwrap().quick.unwrap().model, "same");
    });
}

#[test]
fn strict_input_refuses_secrets_forged_ids_duplicates_and_unsaved_models() {
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        let mut body = serde_json::to_value(&p).unwrap();
        body["rows"][0]["key"] = json!("sentinel");
        assert!(serde_json::from_value::<Profile>(body).is_err());
        let mut duplicate = p.clone();
        duplicate.rows.push(duplicate.rows[0].clone());
        assert!(save(&state, duplicate).is_err());
        let mut forged = p.clone();
        forged.rows[0].id = uuid::Uuid::new_v4().to_string();
        assert!(save(&state, forged).is_err());
        let mut unknown = p.clone();
        unknown.rows[0].model = "unlisted".to_owned();
        assert!(save(&state, unknown).is_err());
        let mut slots = p.clone();
        slots.rows[0].slot_ids.push("primary".into());
        assert!(save(&state, slots).is_err());
        let mut none = p;
        none.control = "auto".into();
        for r in &mut none.rows {
            r.auto = false;
        }
        assert!(save(&state, none).is_err());
        assert!(load(&state).unwrap().is_none());
    });
}

#[test]
fn grants_only_the_selected_card_in_primary_first_order_and_keeps_secrets_out_of_storage() {
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        let saved = save(&state, p.clone()).unwrap();
        assert!(save(&state, p).is_err());
        assert_eq!(saved.revision, 1);
        let id = &saved.rows[0].id;
        assert_ne!(id, &saved.rows[1].id);
        assert!(uuid::Uuid::parse_str(id).is_ok());
        let text = state
            .db
            .get_setting("cursor.agent.profile.v1")
            .unwrap()
            .unwrap();
        assert!(!text.contains("SYNTHETIC") && !text.contains("https://"));
        let menu = catalog(&state).unwrap();
        assert_eq!(menu["rows"].as_array().unwrap().len(), 2);
        assert_eq!(menu["rows"][0]["label"], "Provider a · same");
        assert!(!menu.to_string().contains("SYNTHETIC") && !menu.to_string().contains("primary"));
        let mut turns = Grants::default();
        let req = request(&saved, id);
        let snap = turns.authorize(&state, &req).unwrap();
        assert_eq!(snap["routes"].as_array().unwrap().len(), 1);
        let r = &snap["routes"][0];
        assert_eq!(r["id"], *id);
        assert_eq!(r["model"], "agent");
        assert_eq!(r["upstreamModel"], "same");
        assert_eq!(
            r["slots"][0],
            json!({"id":"primary","key":"SYNTHETIC-KEY-A"})
        );
        assert_eq!(r["slots"][1]["key"], "SYNTHETIC-KEY-2");
        assert!(turns.authorize(&state, &req).is_err());
        let mut forged = request(&saved, id);
        forged.channel_ids.push(saved.rows[1].id.clone());
        assert!(turns.authorize(&state, &forged).is_err());
        let mut auto = request(&saved, "auto");
        auto.channel_ids.reverse();
        assert!(turns.authorize(&state, &auto).is_err());
        let mut old = request(&saved, id);
        old.revision = 0;
        assert!(turns.authorize(&state, &old).is_err());
    });
}

#[test]
fn queued_attempt_rechecks_the_current_authorization_and_original_fingerprint() {
    cursor::with_test_credentials(|| {
        for change in ["uncheck", "rebind", "remove-backup", "rotate", "reorder"] {
            let (state, p) = fixture();
            let mut saved = save(&state, p).unwrap();
            let mut turns = Grants::default();
            let req = request(&saved, "auto");
            turns.authorize(&state, &req).unwrap();
            let first = format!("{}/primary", saved.rows[0].id);
            let mut next = format!("{}/primary", saved.rows[1].id);
            assert!(turns.confirm(&state, &req.turn, &first));
            match change {
                "uncheck" => saved.rows[1].auto = false,
                "rebind" => card(&state, "b", "https://other.invalid/v1", "", true),
                "remove-backup" => {
                    next = format!("{}/{}", saved.rows[0].id, saved.rows[0].slot_ids[0]);
                    saved.rows[0].slot_ids.remove(0);
                }
                "rotate" => card(&state, "b", "https://b.invalid/v1", "ROTATED", true),
                _ => saved.rows.reverse(),
            }
            save(&state, saved).unwrap();
            assert_eq!(
                turns.confirm(&state, &req.turn, &next),
                change == "reorder",
                "{change}"
            );
            assert!(!turns.confirm(&state, &req.turn, &first));
        }
    })
}

#[test]
fn changed_binding_or_disabled_model_invalidates_grants() {
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        let mut saved = save(&state, p).unwrap();
        let mut turns = Grants::default();
        card(&state, "a", "https://new.invalid/v1", "", true);
        assert!(turns.authorize(&state, &request(&saved, "auto")).is_err());
        saved = save(&state, saved).unwrap();
        card(&state, "a", "https://new.invalid/v1", "ROTATED", true);
        assert!(turns.authorize(&state, &request(&saved, "auto")).is_err());
        saved = save(&state, saved).unwrap();
        cursor::remove_backup(
            &state.db,
            "a",
            saved.rows[0]
                .slot_ids
                .iter()
                .find(|s| s.as_str() != "primary")
                .unwrap(),
        )
        .unwrap();
        assert!(turns.authorize(&state, &request(&saved, "auto")).is_err());
        state
            .db
            .set_setting(
                "cursor_model_tools_v1:b",
                r#"{"availability":{"same":{"manualDisabled":true}}}"#,
            )
            .unwrap();
        assert!(turns
            .authorize(&state, &request(&saved, &saved.rows[1].id))
            .is_err());
        assert!(state
            .db
            .get_provider_by_id("b", &AppType::Cursor)
            .unwrap()
            .is_some());
    })
}

#[test]
fn remote_http_rejected_and_explicit_loopback_allowed() {
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        card(&state, "a", "http://a.invalid/v1", "", true);
        assert!(save(&state, p.clone()).is_err());
        card(&state, "a", "http://127.0.0.1:12345/v1", "", true);
        assert!(save(&state, p).is_ok());
    });
}

fn observed(
    req: &Authorization,
    channel: &str,
    slot: &str,
    result: &str,
) -> super::super::journal::Observation {
    serde_json::from_value(
        json!({"turn":req.turn,"requestId":uuid::Uuid::new_v4().to_string(),"atMs":1000,
        "result":result,"errorCode":null,"attempts":[{
            "channelId":channel,"slotId":slot,"durationMs":5,"inputTokens":10,"outputTokens":null,
            "result":result,"errorCode":null
        }]}),
    )
    .unwrap()
}

#[test]
fn interleaved_agent_observations_keep_their_own_protocol_for_the_whole_turn() {
    cursor::with_test_credentials(|| {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("journal.json");
        let (state, p) = fixture();
        let saved = save(&state, p).unwrap();
        let channel = &saved.rows[0].id;
        let mut turns = Grants::default();
        let mut first = request(&saved, channel);
        first.protocol = Rpc::Classic;
        let second = request(&saved, channel);
        for req in [&first, &second] {
            turns.authorize(&state, req).unwrap();
            assert!(turns.confirm(&state, &req.turn, &format!("{channel}/primary")));
        }
        assert!(!file.exists());
        let record = |req| observed(req, channel, "primary", "succeeded");
        assert_eq!(turns.observe(record(&first), &file), Ok(Rpc::Classic));
        assert_eq!(turns.observe(record(&second), &file), Ok(Rpc::Inference));
        first.locked = format!("{channel}/primary");
        first.protocol = Rpc::Inference;
        assert!(turns.authorize(&state, &first).is_err());
    })
}

#[cfg(unix)]
#[tokio::test]
async fn stopping_drains_only_complete_previously_confirmed_attempts_before_stopped_or_eof() {
    use super::super::{pipe, session_tests::scripted_helper};
    for clean in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("journal.json");
        let (grants, req, channel) = cursor::with_test_credentials(|| {
            let (state, p) = fixture();
            let saved = save(&state, p).unwrap();
            let channel = saved.rows[0].id.clone();
            let req = request(&saved, &channel);
            let mut grants = Grants::default();
            grants.authorize(&state, &req).unwrap();
            assert!(grants.confirm(&state, &req.turn, &format!("{channel}/primary")));
            (grants, req, channel)
        });
        let queued = json!({"kind":"authorize","id":4,"data":{
            "turn":Uuid::new_v4().to_string(),"revision":1,"protocol":"inference",
            "selection":channel,"channelIds":[channel],"locked":""
        }});
        let canceled = json!({"kind":"observation","data":{
            "turn":req.turn,"requestId":Uuid::new_v4().to_string(),"atMs":1,
            "result":"canceled","errorCode":"canceled","attempts":[{
                "channelId":channel,"slotId":"primary","result":"canceled",
                "durationMs":10,"errorCode":"canceled"
            }]
        }});
        let tail = if clean {
            r#"{"kind":"stopped"}"#
        } else {
            r#"{"kind":"observation""#
        };
        let script = scripted_helper(
            tmp.path(),
            "start",
            &format!(
                r#"
IFS= read -r stop
[ "$stop" = '{{"kind":"stop"}}' ] || exit 4
printf '%s\n' '{queued}' '{canceled}'
printf '%s' '{tail}'
{newline}
"#,
                newline = if clean { "echo" } else { "" }
            ),
        );
        let mut helper = pipe::Helper::spawn(&script).unwrap();
        helper.ready(pipe::Mode::Start).await.unwrap();
        *helper.grants.lock_recover() = grants;
        assert_eq!(helper.close_at(&file).await, clean);
        let entries = journal::read(&file).unwrap();
        assert_eq!(entries.len(), 1);
        let record = serde_json::to_value(&entries[0]).unwrap();
        assert_eq!(record["result"], "canceled");
        assert_eq!(record["attempts"][0]["channelId"], channel);
    }
}

#[test]
fn winner_survives_new_order_but_may_never_be_replaced_or_replayed() {
    cursor::with_test_credentials(|| {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("journal.json");
        let (state, p) = fixture();
        let mut saved = save(&state, p).unwrap();
        let mut turns = Grants::default();
        let mut req = request(&saved, "auto");
        let snap = turns.authorize(&state, &req).unwrap();
        assert_eq!(snap["routes"].as_array().unwrap().len(), 2);
        let winner = saved.rows[0].id.clone();
        let slot = snap["routes"][0]["slots"][1]["id"].as_str().unwrap();
        assert!(turns.confirm(&state, &req.turn, &format!("{winner}/{slot}")));
        turns
            .observe(observed(&req, &winner, slot, "succeeded"), &file)
            .unwrap();
        let data = std::fs::read_to_string(&file).unwrap();
        assert!(data.contains("Provider a") && data.contains("Spare"));
        assert!(!data.contains("SYNTHETIC"));
        saved.rows.reverse();
        saved.control = saved.rows[0].id.clone();
        let mut saved = save(&state, saved).unwrap();
        req.locked = format!("{winner}/{slot}");
        let snap = turns.authorize(&state, &req).unwrap();
        assert_eq!(snap["revision"], 1);
        assert_eq!(snap["routes"].as_array().unwrap().len(), 1);
        assert_eq!(
            snap["routes"][0]["slots"],
            json!([{"id":slot,"key":"SYNTHETIC-KEY-2"}])
        );
        assert!(turns.confirm(&state, &req.turn, &req.locked));
        turns
            .observe(observed(&req, &winner, slot, "succeeded"), &file)
            .unwrap();
        saved.rows[1].slot_ids.retain(|s| s != slot);
        save(&state, saved).unwrap();
        assert!(turns.authorize(&state, &req).is_err());
        turns.end(&req.turn);
        req.locked.clear();
        assert!(turns.authorize(&state, &req).is_err());
    })
}

#[test]
fn no_continuation_after_failure_or_attempted_winner_change() {
    cursor::with_test_credentials(|| {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("journal.json");
        let (state, p) = fixture();
        let saved = save(&state, p).unwrap();
        let mut turns = Grants::default();
        for result in ["failed", "interrupted", "canceled", "succeeded"] {
            let mut req = request(&saved, "auto");
            turns.authorize(&state, &req).unwrap();
            assert!(turns.confirm(&state, &req.turn, &format!("{}/primary", saved.rows[0].id)));
            turns
                .observe(observed(&req, &saved.rows[0].id, "primary", result), &file)
                .unwrap();
            let index = usize::from(result == "succeeded");
            req.locked = format!("{}/primary", saved.rows[index].id);
            assert!(turns.authorize(&state, &req).is_err());
        }
        let req = request(&saved, &saved.rows[0].id);
        turns.authorize(&state, &req).unwrap();
        assert!(turns
            .observe(
                observed(&req, &saved.rows[1].id, "primary", "succeeded"),
                &file
            )
            .is_err());
    })
}

#[test]
fn explicit_single_control_does_not_expand_to_auto_and_menu_hides_sensitive_labels() {
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        let mut saved = save(&state, p).unwrap();
        saved.control = saved.rows[0].id.clone();
        let saved = save(&state, saved).unwrap();
        let mut turns = Grants::default();
        assert!(turns.authorize(&state, &request(&saved, "auto")).is_err());
        // A genuine explicit native choice can still override the local fallback.
        turns
            .authorize(&state, &request(&saved, &saved.rows[1].id))
            .unwrap();
        let mut provider = state
            .db
            .get_provider_by_id("a", &AppType::Cursor)
            .unwrap()
            .unwrap();
        provider.name = "sk-SENSITIVE-LABEL".into();
        state.db.save_provider(&AppType::Cursor, &provider).unwrap();
        let menu = catalog(&state).unwrap();
        assert!(!menu.to_string().contains("SENSITIVE"));
    });
}

#[tokio::test]
#[serial_test::serial(cursor_agent_session)]
async fn a_successful_resave_clears_a_stale_binding_error() {
    use crate::services::cursor_agent as agent;
    let result = agent::register(|_, _| async { Err("cursorAgentBinding".into()) }).await;
    assert!(result.is_err());
    assert_eq!(agent::status().phase, "failed");
    cursor::with_test_credentials(|| {
        let (state, p) = fixture();
        agent::save(&state, p).unwrap();
    });
    assert_eq!(agent::status().phase, "stopped");
    assert!(agent::status().code.is_none());
    agent::shutdown().await;
}

#[cfg(any(target_os = "macos", windows))]
mod staged;

/// Run the real helper, pipe, TLS client and loopback providers with synthetic credentials.
#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "requires a locally staged crs-cursor agent binary"]
fn desktop_staged_helper_probe() {
    staged::run();
}
