use super::*;
use crate::live::engine::lock_app;
use crate::live::patch::WholeFile;
use std::path::Path;

fn interrupt_claim(
    store: &DeviceStore,
    guard: &AppWriteGuard,
    paths: &[&Path],
    point: &str,
    commit: CommitTarget<'_>,
) {
    let patch = WholeFile::Write(b"CRS route".to_vec());
    let files = paths
        .iter()
        .map(|path| FileChange {
            file: LiveFile::private(*path),
            patch: &patch,
        })
        .collect::<Vec<_>>();
    let target = PendingTarget {
        claim_route: true,
        ..Default::default()
    };
    failpoint::crash_at(Some(point));
    let interrupted = run(store, guard, state::op::ENTER, &files, target, commit);
    failpoint::crash_at(None);
    assert!(interrupted.is_err());
}

#[test]
fn claim_rollback_restores_published_files_and_preserves_the_clients_edit() {
    for (before, after) in [
        (
            Some(b"CC endpoint".as_slice()),
            Some(b"CRS endpoint".as_slice()),
        ),
        (None, Some(b"CRS endpoint".as_slice())),
        (Some(b"CC login".as_slice()), None),
        (Some(b"".as_slice()), None),
    ] {
        let home = tempfile::tempdir().unwrap();
        let store = DeviceStore::at(home.path().join("device"));
        let guard = lock_app("gemini");
        let first = home.path().join(".env");
        let second = home.path().join("settings.json");
        if let Some(bytes) = before {
            fs::write(&first, bytes).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&first, fs::Permissions::from_mode(0o640)).unwrap();
            }
        }
        fs::write(&second, b"CC settings").unwrap();
        // A device-wide backup can predate this profile and the last CC edit.
        ensure_first_write_backup(&store, &first, Some(b"older profile")).unwrap();
        let patch = after.map_or(WholeFile::Delete, |bytes| WholeFile::Write(bytes.to_vec()));
        let settings = WholeFile::Write(b"CRS settings".to_vec());
        let changes = [
            FileChange {
                file: LiveFile::private(&first),
                patch: &patch,
            },
            FileChange {
                file: LiveFile::private(&second),
                patch: &settings,
            },
        ];
        let target = PendingTarget {
            claim_route: true,
            ..PendingTarget::default()
        };
        failpoint::crash_at(Some("published:0"));
        let interrupted = run(&store, &guard, state::op::ENTER, &changes, target, &|_| {
            Ok(())
        });
        failpoint::crash_at(None);
        assert!(interrupted.is_err());
        assert_eq!(read_current(&first).unwrap().as_deref(), after);
        #[cfg(unix)]
        if before.is_some() {
            use std::os::unix::fs::PermissionsExt;
            let pending = state::pending(&store, guard.app()).unwrap().unwrap();
            let record = pending.target.claim_recovery.unwrap();
            let copy = record.originals[&0].as_ref().unwrap();
            assert_eq!(
                fs::metadata(&copy.path).unwrap().permissions().mode() & 0o777,
                if after.is_some() { 0o600 } else { 0o640 }
            );
        }
        fs::write(&second, b"client changed settings").unwrap();
        let outcome = recover(&store, &guard, &|_| panic!("must not claim the route")).unwrap();
        assert_eq!(
            outcome,
            Some(RecoveryOutcome::ClaimDeferred {
                paths: vec![second.clone()]
            })
        );
        assert_eq!(read_current(&first).unwrap().as_deref(), before);
        #[cfg(unix)]
        if before.is_some() {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&first).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        assert_eq!(fs::read(&second).unwrap(), b"client changed settings");
        assert!(state::pending(&store, guard.app()).unwrap().is_none());
    }
}

#[test]
#[cfg(unix)]
fn claim_rollback_preserves_native_symlinks_for_writes_and_deletions() {
    use std::os::unix::fs::symlink;
    for delete in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let store = DeviceStore::at(home.path().join("device"));
        let guard = lock_app("codex");
        let auth = home.path().join("auth.json");
        let real_auth = home.path().join("profile.json");
        let config = home.path().join("config.toml");
        symlink("profile.json", &auth).unwrap();
        if delete {
            fs::write(&real_auth, b"CC login").unwrap();
        }
        fs::write(&config, b"CC route").unwrap();
        let patch = if delete {
            WholeFile::Delete
        } else {
            WholeFile::Write(b"CRS login".to_vec())
        };
        let settings = WholeFile::Write(b"CRS route".to_vec());
        let changes = [
            FileChange {
                file: LiveFile::private(&auth),
                patch: &patch,
            },
            FileChange {
                file: LiveFile::private(&config),
                patch: &settings,
            },
        ];
        failpoint::crash_at(Some("published:0"));
        let interrupted = run(
            &store,
            &guard,
            state::op::ENTER,
            &changes,
            PendingTarget {
                claim_route: true,
                ..Default::default()
            },
            &|_| Ok(()),
        );
        failpoint::crash_at(None);
        assert!(interrupted.is_err());
        fs::write(&config, b"client edit").unwrap();
        if delete {
            fs::write(&real_auth, b"refreshed login").unwrap();
        }
        recover(&store, &guard, &|_| panic!("must not claim the route")).unwrap();
        assert_eq!(fs::read_link(&auth).unwrap(), Path::new("profile.json"));
        assert_eq!(
            read_current(&real_auth).unwrap().as_deref(),
            delete.then_some(b"refreshed login".as_slice())
        );
    }
}

#[test]
fn claim_rollback_checks_contract_files_that_initially_needed_no_write() {
    let home = tempfile::tempdir().unwrap();
    let store = DeviceStore::at(home.path().join("device"));
    let guard = lock_app("gemini");
    let env = home.path().join(".env");
    let settings = home.path().join("settings.json");
    fs::write(&env, b"CRS route").unwrap();
    fs::write(&settings, b"CC settings").unwrap();
    let route = WholeFile::Write(b"CRS route".to_vec());
    let auth = WholeFile::Write(b"CRS settings".to_vec());
    let files = [
        FileChange {
            file: LiveFile::private(&env),
            patch: &route,
        },
        FileChange {
            file: LiveFile::private(&settings),
            patch: &auth,
        },
    ];
    let guard_file = env.clone();
    failpoint::on_before_publish(Some(Box::new(move |_, _| {
        fs::write(&guard_file, b"new CC route").unwrap();
    })));
    let claimed = std::cell::Cell::new(false);
    let result = run(
        &store,
        &guard,
        state::op::ENTER,
        &files,
        PendingTarget {
            claim_route: true,
            ..Default::default()
        },
        &|_| {
            claimed.set(true);
            Ok(())
        },
    );
    failpoint::on_before_publish(None);
    assert!(
        !claimed.get(),
        "the complete native contract must still match"
    );
    assert!(result.is_err());
    assert_eq!(fs::read(env).unwrap(), b"new CC route");
    assert_eq!(fs::read(settings).unwrap(), b"CC settings");
}

#[test]
fn claim_rollback_preserves_a_client_edit_to_an_already_published_file() {
    let home = tempfile::tempdir().unwrap();
    let store = DeviceStore::at(home.path().join("device"));
    let guard = lock_app("codex");
    let files = ["auth.json", "config.toml", "catalog.json"].map(|name| home.path().join(name));
    for file in &files {
        fs::write(file, b"CC route").unwrap();
    }
    interrupt_claim(
        &store,
        &guard,
        &files.each_ref().map(|p| p.as_path()),
        "published:1",
        &|_| Ok(()),
    );
    fs::write(&files[0], b"new CC login").unwrap();
    recover(&store, &guard, &|_| panic!("must not claim the route")).unwrap();
    assert_eq!(fs::read(&files[0]).unwrap(), b"new CC login");
    assert_eq!(fs::read(&files[1]).unwrap(), b"CC route");
    assert_eq!(fs::read(&files[2]).unwrap(), b"CC route");
    assert!(state::pending(&store, guard.app()).unwrap().is_none());
}

#[test]
fn claim_rollback_keeps_a_clients_deletion_before_the_first_publication() {
    let home = tempfile::tempdir().unwrap();
    let store = DeviceStore::at(home.path().join("device"));
    let guard = lock_app("codex");
    let auth = home.path().join("auth.json");
    let config = home.path().join("config.toml");
    fs::write(&auth, b"CC login").unwrap();
    fs::write(&config, b"CC route").unwrap();
    let settings = WholeFile::Write(b"CRS route".to_vec());
    let files = [
        FileChange {
            file: LiveFile::private(&auth),
            patch: &WholeFile::Delete,
        },
        FileChange {
            file: LiveFile::private(&config),
            patch: &settings,
        },
    ];
    failpoint::crash_at(Some("marked"));
    let interrupted = run(
        &store,
        &guard,
        state::op::ENTER,
        &files,
        PendingTarget {
            claim_route: true,
            ..Default::default()
        },
        &|_| Ok(()),
    );
    failpoint::crash_at(None);
    assert!(interrupted.is_err());
    assert!(auth.exists());
    fs::remove_file(&auth).unwrap();
    fs::write(&config, b"new CC route").unwrap();
    recover(&store, &guard, &|_| panic!("must not claim the route")).unwrap();
    assert!(
        !auth.exists(),
        "the client signed out before CRS published its deletion"
    );
    assert_eq!(fs::read(&config).unwrap(), b"new CC route");
}

#[test]
fn claim_rollback_resumes_after_a_second_interruption() {
    let home = tempfile::tempdir().unwrap();
    let store = DeviceStore::at(home.path().join("device"));
    let guard = lock_app("codex");
    let names = ["auth.json", "config.toml", "catalog.json"];
    let files = names.map(|name| home.path().join(name));
    for file in &files {
        fs::write(file, b"CC route").unwrap();
    }
    interrupt_claim(
        &store,
        &guard,
        &files.each_ref().map(|p| p.as_path()),
        "published:1",
        &|_| Ok(()),
    );
    fs::write(&files[2], b"external change").unwrap();

    failpoint::crash_at(Some("claim:rollback-file"));
    let first = recover(&store, &guard, &|_| panic!("must not claim the route"));
    failpoint::crash_at(None);
    assert!(first.is_err());
    assert_eq!(fs::read(&files[1]).unwrap(), b"CC route");
    assert!(state::pending(&store, guard.app()).unwrap().is_some());
    // The conflict that triggered rollback has disappeared. Recovery still finishes the undo.
    fs::write(&files[2], b"CC route").unwrap();
    recover(&store, &guard, &|_| panic!("must not claim the route")).unwrap();
    for file in &files {
        assert_eq!(fs::read(file).unwrap(), b"CC route");
    }
    assert!(state::pending(&store, guard.app()).unwrap().is_none());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), files.len() + 1);
}

#[test]
fn claim_rollback_keeps_post_commit_client_edits_after_interrupted_cleanup() {
    let home = tempfile::tempdir().unwrap();
    let store = DeviceStore::at(home.path().join("device"));
    let guard = lock_app("codex");
    let auth = home.path().join("auth.json");
    let config = home.path().join("config.toml");
    for path in [&auth, &config] {
        fs::write(path, b"CC route").unwrap();
    }
    interrupt_claim(&store, &guard, &[&auth, &config], "target", &|_| {
        state::update(&store, |live| {
            live.apps
                .entry(guard.app().to_owned())
                .or_default()
                .route_claimed = true
        })
    });
    fs::write(&auth, b"refreshed login").unwrap();
    assert_eq!(
        recover(&store, &guard, &|_| panic!("claim already committed")).unwrap(),
        Some(RecoveryOutcome::RolledForward)
    );
    assert_eq!(fs::read(&auth).unwrap(), b"refreshed login");
    assert_eq!(fs::read(&config).unwrap(), b"CRS route");
    assert!(state::pending(&store, guard.app()).unwrap().is_none());
    assert_eq!(fs::read_dir(home.path()).unwrap().count(), 3);
}
