use super::storage::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn failed_config_commit_restores_startup_and_secrets() {
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    let enabled = std::cell::Cell::new(false);
    s.save_secrets(&Secrets::default()).unwrap();
    let previous_config = s.get("config").unwrap();
    let before = std::fs::read(dir.path().join("secrets.json")).unwrap();
    s.db.execute_batch(
        "CREATE TABLE guard(id INTEGER PRIMARY KEY);
        CREATE TABLE deferred(id INTEGER REFERENCES guard(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER fail_commit AFTER INSERT ON settings WHEN NEW.key='config'
        BEGIN INSERT INTO deferred VALUES(1); END;",
    )
    .unwrap();
    let next = Secrets {
        key: "changed".into(),
        ..Default::default()
    };
    use std::os::windows::fs::OpenOptionsExt;
    let mut lock = None;
    let result = s.save_settings(
        &next,
        "{}",
        |_| {
            enabled.set(true);
            lock = Some(
                std::fs::OpenOptions::new()
                    .read(true)
                    .share_mode(3)
                    .open(dir.path().join("secrets.json"))
                    .unwrap(),
            );
            Ok(())
        },
        |_, committed| {
            assert!(!committed);
            enabled.set(false);
            Ok(())
        },
    );
    assert!(result.is_err());
    assert!(!enabled.get());
    assert!(s.settings_recovery_pending());
    drop(lock);
    assert!(s.secrets().unwrap().key.is_empty());
    assert!(!s.settings_recovery_pending());
    assert_eq!(
        std::fs::read(dir.path().join("secrets.json")).unwrap(),
        before
    );
    assert!(s.get("key_required").unwrap().is_none());
    assert_eq!(s.get("config").unwrap(), previous_config);
}

#[test]
fn failed_startup_change_preserves_missing_secrets_file() {
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    let next = Secrets {
        key: "changed".into(),
        ..Default::default()
    };
    let result = s.save_settings(&next, "{}", |_| Err("autostart"), |_, _| Ok(()));
    assert_eq!(result, Err("autostart"));
    assert!(!dir.path().join("secrets.json").exists());
    assert!(s.get("config").unwrap().is_none());
}

#[test]
fn oversized_settings_cannot_break_restart() {
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    let secrets = Secrets {
        proxy: "x".repeat(2 * 1024 * 1024),
        ..Default::default()
    };
    assert!(s.save_secrets(&secrets).is_err());
    drop(s);
    assert!(Store::open(dir.path().into()).is_ok());
}

#[test]
fn account_label_matches_html_utf16_limit() {
    let dir = tempdir().unwrap();
    let mut s = Store::open(dir.path().into()).unwrap();
    let id = s.add(json!({"access_token":"abc"}), None).unwrap();
    s.edit(&id, &"名".repeat(254), true, 1).unwrap();
    assert!(s.edit(&id, &"😀".repeat(128), true, 1).is_err());
}

#[test]
fn different_tokens_for_one_identity_share_capacity() {
    let dir = tempdir().unwrap();
    let mut s = Store::open(dir.path().into()).unwrap();
    s.add(json!({"access_token":"a","account_id":"same"}), None)
        .unwrap();
    let second = s.add(json!({"access_token":"b"}), None).unwrap();
    write_grant(
        &s.file(&second).unwrap(),
        &json!({"access_token":"b","account_id":"same"}),
    )
    .unwrap();
    let d = super::Desktop::new(s, true).unwrap();
    assert_eq!(d.pool.status().len(), 1);
}

#[test]
fn atomic_replacement_preserves_protected_file_permissions() {
    use std::process::Command;
    let dir = tempdir().unwrap();
    let file = dir.path().join("external.json");
    std::fs::write(&file, b"old").unwrap();
    let acl = |script: &str| {
        let out = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("SG_TEST_FILE", &file)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let before = acl("$ErrorActionPreference='Stop'; $p=$env:SG_TEST_FILE; $a=[IO.File]::GetAccessControl($p); $a.SetAccessRuleProtection($true,$true); [IO.File]::SetAccessControl($p,$a); [IO.File]::GetAccessControl($p).AreAccessRulesProtected");
    assert_eq!(String::from_utf8_lossy(&before).trim(), "True");
    atomic(&file, b"new").unwrap();
    assert_eq!(
        acl("[IO.File]::GetAccessControl($env:SG_TEST_FILE).AreAccessRulesProtected"),
        before
    );
}

#[test]
fn export_preserves_latest_grant_and_replacement_preserves_label() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().join("data")).unwrap();
    let email = "Long.account.name+workspace-1234567890@example.org";
    let old = json!({"access_token":"first","account_id":"one","email":email});
    let id = store.add(old, None).unwrap();
    assert_eq!(store.accounts().unwrap()[0].label, email);
    store.edit(&id, "Personal", true, 1).unwrap();
    let current = json!({"access_token":"second","account_id":"one","refresh_token":"private-rt","email":"new@example.org"});
    store.add(current.clone(), Some(&id)).unwrap();
    assert_eq!(store.accounts().unwrap()[0].label, "Personal");
    let dest = dir.path().join("oauth.json");
    store.export_account(&id, &dest).unwrap();
    let exported = read_json(&dest).unwrap();
    assert!(exported == current);
    assert_eq!(store.duplicate(&exported).unwrap(), Some(id.clone()));
    for bad in [
        store.file(&id).unwrap(),
        dir.path().join("AUTH.json"),
        dir.path().join("file.txt"),
    ] {
        assert_eq!(store.export_account(&id, &bad), Err("invalid_export_path"));
    }
    assert!(store.export_account("../bad", &dest).is_err());
    store.remove(&id).unwrap();
    assert!(store.export_account(&id, &dest).is_err());
}

#[test]
fn upstream_proxy_defaults_to_10808_and_preserves_saved_choices() {
    let dir = tempdir().unwrap();
    let open = || Store::open(dir.path().into()).unwrap();
    let mut secrets = open().secrets().unwrap();
    assert_eq!(secrets.proxy, "http://127.0.0.1:10808");
    assert_eq!(open().config().unwrap().port, 8790);
    for proxy in ["socks5://127.0.0.1:10809", ""] {
        secrets.proxy = proxy.into();
        open().save_secrets(&secrets).unwrap();
        assert_eq!(open().secrets().unwrap().proxy, proxy);
    }
}

#[test]
fn expired_import_requires_a_refreshable_bps_grant() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let mut grant = json!({"access_token":"expired","expires_at":1,"refresh_token":"private-rt"});
    assert_eq!(store.add(grant.clone(), None), Err("expired"));
    grant["client_id"] = json!("app_fnr0pYvVwwFDocDumLG3H2Bp");
    store.add(grant, None).unwrap();
    let public = serde_json::to_string(&store.accounts().unwrap()).unwrap();
    assert!(!public.contains("private-rt"));
    assert!(!public.contains("expired"));
    let desktop = super::Desktop::new(store, true).unwrap();
    assert_eq!(desktop.pool.reserve(None, &[], 1).err(), Some(503));
}
#[test]
fn credential_writes_respect_the_reader_size_limit() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let mut grant = json!({"access_token":"old","padding":""});
    let limit = 2 * 1024 * 1024;
    grant["padding"] = json!("x".repeat(limit - grant.to_string().len()));
    assert_eq!(grant.to_string().len(), limit);
    let id = store.add(grant.clone(), None).unwrap();
    let file = store.file(&id).unwrap();
    assert!(read_json(&file).unwrap() == grant);
    let mut next = grant.clone();
    next["access_token"] = json!("longer");
    assert_eq!(store.save_refresh(&id, &grant, &next), Err("invalid_oauth"));
    assert!(read_json(&file).unwrap() == grant);
}

#[test]
fn stale_import_cannot_replace_a_renewed_account() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let old = json!({"access_token":"old","expires_at":1,"refresh_token":"used",
        "client_id":"app_fnr0pYvVwwFDocDumLG3H2Bp","account_id":"one"});
    let current = json!({"access_token":"current","account_id":"one"});
    let id = store.add(current.clone(), None).unwrap();
    assert_eq!(store.duplicate(&old).unwrap(), Some(id.clone()));
    for state in ["pending", "rotated", "failed"] {
        store.set(&refresh_key(&old), state).unwrap();
        assert_eq!(store.duplicate(&old), Err("refresh_failed"));
        assert_eq!(store.add(old.clone(), Some(&id)), Err("refresh_failed"));
        assert_eq!(read_json(&store.file(&id).unwrap()).unwrap(), current);
    }
}

#[test]
fn first_installed_start_keeps_state_outside_the_nsis_program_folder() {
    let local = tempdir().unwrap();
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    let program = local.path().join(config["productName"].as_str().unwrap());
    std::fs::create_dir(&program).unwrap();
    for name in ["smarter-gpt.exe", "uninstall.exe"] {
        std::fs::write(program.join(name), b"installed").unwrap();
    }
    let data = root(&program, local.path(), false);
    let store = Store::open(data.clone()).unwrap();
    let desktop = super::Desktop::new(store, false).unwrap();
    assert_eq!(std::fs::read_dir(&program).unwrap().count(), 2);
    assert!(data.starts_with(local.path().join(config["identifier"].as_str().unwrap())));
    assert!(data.join("smarter-gpt.db").is_file());
    drop(desktop);
    Store::open(data).unwrap();
}

#[test]
fn different_labels_for_the_same_token_cannot_create_another_route() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let id = store
        .add(json!({"access_token":"opaque","account_id":"one"}), None)
        .unwrap();
    let alias = json!({"access_token":"opaque","account_id":"two"});
    assert_eq!(store.duplicate(&alias).unwrap().as_ref(), Some(&id));
    assert_eq!(store.add(alias.clone(), None), Err("duplicate"));
    store.add(alias, Some(&id)).unwrap();
    assert_eq!(store.accounts().unwrap().len(), 1);
}

#[test]
fn copied_oauth_files_do_not_multiply_capacity_after_restart() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let first = store.add(json!({"access_token":"first"}), None).unwrap();
    let second = store.add(json!({"access_token":"second"}), None).unwrap();
    let accounts = dir.path().join("accounts");
    std::fs::copy(
        accounts.join(format!("{first}.json")),
        accounts.join(format!("{second}.json")),
    )
    .unwrap();
    drop(store);
    let desktop = super::Desktop::new(Store::open(dir.path().into()).unwrap(), true).unwrap();
    let lease = desktop.pool.reserve(None, &[], 1).unwrap();
    assert_eq!(lease.id, first);
    assert_eq!(desktop.pool.reserve(None, &[], 1).err(), Some(429));
    let rows = desktop.store.lock().unwrap().accounts().unwrap();
    assert_eq!(serde_json::to_value(&rows[1]).unwrap()["duplicate"], true);
    assert!(accounts.join(format!("{second}.json")).exists());
}

#[test]
fn conflicting_token_and_account_matches_never_overwrite_either() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let first = store
        .add(json!({"access_token":"first","account_id":"a"}), None)
        .unwrap();
    store
        .add(json!({"access_token":"second","account_id":"b"}), None)
        .unwrap();
    let conflict = json!({"access_token":"second","account_id":"a"});
    assert_eq!(store.add(conflict, Some(&first)), Err("duplicate"));
    assert_eq!(
        store.accounts().unwrap()[0].auth.as_ref().unwrap().token,
        "first"
    );
}

#[test]
fn unrelated_portable_directory_remains_untouched() {
    let dir = tempdir().unwrap();
    let data = root(dir.path(), dir.path(), true);
    std::fs::create_dir(&data).unwrap();
    std::fs::write(data.join("other.txt"), "unrelated").unwrap();
    assert!(Store::open(data.clone()).is_err());
    assert_eq!(std::fs::read_dir(data).unwrap().count(), 1);
}

#[test]
fn lost_local_key_cannot_reuse_open_consent() {
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    s.set("unlocked", "yes").unwrap();
    s.save_secrets(&Secrets {
        key: "test".into(),
        proxy: String::new(),
    })
    .unwrap();
    std::fs::remove_file(dir.path().join("secrets.json")).unwrap();
    assert!(s.secrets().is_err());
    drop(s);
    assert!(Store::open(dir.path().into()).is_err());
}

#[test]
fn locked_key_write_keeps_previous_authentication_mode() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    let path = dir.path().join("secrets.json");
    s.save_secrets(&Secrets {
        key: "required".into(),
        proxy: String::new(),
    })
    .unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(s.save_secrets(&Secrets::default()).is_err());
    drop(lock);
    assert_eq!(s.secrets().unwrap().key, "required");
    std::fs::write(path, r#"{"key":"","proxy":""}"#).unwrap();
    assert!(s.secrets().is_err());
}

#[test]
fn existing_store_adopts_marker_and_key_requirement() {
    let dir = tempdir().unwrap();
    drop(Store::open(dir.path().into()).unwrap());
    std::fs::remove_file(dir.path().join(".smarter-gpt")).unwrap();
    let path = dir.path().join("secrets.json");
    std::fs::write(&path, r#"{"key":"required","proxy":""}"#).unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    assert_eq!(store.secrets().unwrap().key, "required");
    std::fs::remove_file(path).unwrap();
    assert!(store.secrets().is_err());
}

#[test]
fn disabling_local_key_requires_fresh_consent() {
    let dir = tempdir().unwrap();
    let s = Store::open(dir.path().into()).unwrap();
    s.set("unlocked", "yes").unwrap();
    s.save_secrets(&Secrets {
        key: "test".into(),
        proxy: String::new(),
    })
    .unwrap();
    s.save_secrets(&Secrets::default()).unwrap();
    assert!(s.secrets().unwrap().key.is_empty());
    assert!(s.get("unlocked").unwrap().is_none());
}
#[test]
fn portable_never_falls_back() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    std::fs::write(path.join("data"), "blocked").unwrap();
    assert!(Store::open(root(path, path, true)).is_err());
    assert!(!root(path, path, false).exists());
}
#[test]
fn failed_write_preserves_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("demo");
    atomic(&path, b"original").unwrap();
    let lock =
        std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1)
            .open(&path)
            .unwrap();
    assert!(atomic(&path, b"next").is_err());
    drop(lock);
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}
#[test]
fn duplicate_requires_confirmation() {
    let dir = tempdir().unwrap();
    let mut s = Store::open(dir.path().to_owned()).unwrap();
    let v = json!({"access_token":"synthetic-token","account_id":"unique"});
    let id = s.add(v.clone(), None).unwrap();
    assert!(s.add(v.clone(), None).is_err());
    assert_eq!(s.add(v, Some(&id)).unwrap(), id);
    assert_eq!(s.accounts().unwrap().len(), 1);
    assert!(!serde_json::to_string(&s.accounts().unwrap())
        .unwrap()
        .contains("synthetic-token"));
    drop(s);
    assert!(
        !String::from_utf8_lossy(&std::fs::read(dir.path().join("smarter-gpt.db")).unwrap())
            .contains("synthetic-token")
    );
}

#[test]
fn interrupted_import_recovers_disabled_without_touching_bad_data() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    let id = uuid::Uuid::new_v4();
    drop(Store::open(path.into()).unwrap());
    let file = path.join("accounts").join(format!("{id}.json"));
    std::fs::write(&file, r#"{"access_token":"synthetic"}"#).unwrap();
    let s = Store::open(path.to_owned()).unwrap();
    let rows = s.accounts().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].enabled);
    std::fs::write(&file, "broken").unwrap();
    assert!(s.accounts().unwrap()[0].invalid);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "broken")
}
#[test]
fn broken_database_never_replaced() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("smarter-gpt.db");
    std::fs::write(&path, b"bad data").unwrap();
    assert!(Store::open(dir.path().into()).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"bad data");
}

#[test]
fn account_deletion_recovers_on_failed_commit_and_interruption() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let grant = json!({"access_token":"original"});
    let id = store.add(grant.clone(), None).unwrap();
    let file = store.file(&id).unwrap();
    let pending = file.with_extension("deleting");
    let rotating = file.with_extension("renewing");
    std::fs::write(&rotating, b"pending renewal").unwrap();
    store
        .db
        .execute_batch(
            "CREATE TABLE guard(id INTEGER PRIMARY KEY);
        CREATE TABLE deferred(id INTEGER REFERENCES guard(id) DEFERRABLE INITIALLY DEFERRED);
        CREATE TRIGGER fail_delete AFTER DELETE ON accounts
        BEGIN INSERT INTO deferred VALUES(1); END;",
        )
        .unwrap();
    assert_eq!(store.remove(&id), Err(IO));
    assert!(rotating.exists());
    assert_eq!(read_json(&file).unwrap(), grant);
    std::fs::rename(&file, &pending).unwrap();
    drop(store);
    let store = Store::open(dir.path().into()).unwrap();
    assert_eq!(read_json(&file).unwrap(), grant);
    assert!(!pending.exists());
    store
        .db
        .execute_batch("DROP TRIGGER fail_delete; DELETE FROM accounts")
        .unwrap();
    std::fs::rename(&file, &pending).unwrap();
    drop(store);
    let store = Store::open(dir.path().into()).unwrap();
    assert!(store.accounts().unwrap().is_empty());
    assert!(!pending.exists());
    assert!(!rotating.exists());
}

#[test]
fn interrupted_key_removal_restores_required_key() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    store
        .save_secrets(&Secrets {
            key: "required".into(),
            ..Default::default()
        })
        .unwrap();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.save_settings(
            &Secrets::default(),
            "{}",
            |_| panic!("interrupted"),
            |_, _| Ok(()),
        );
    }));
    assert!(interrupted.is_err());
    drop(store);
    let store = Store::open(dir.path().into()).unwrap();
    assert_eq!(store.secrets().unwrap().key, "required");
    store.save_secrets(&Secrets::default()).unwrap();
    drop(store);
    let store = Store::open(dir.path().into()).unwrap();
    assert!(store.secrets().unwrap().key.is_empty());
    assert!(!dir.path().join("secrets.rollback").exists());
}

#[test]
fn restored_duplicate_prefers_enabled_unexpired_route() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let first = store
        .add(json!({"access_token":"first","account_id":"same"}), None)
        .unwrap();
    let second = store.add(json!({"access_token":"other"}), None).unwrap();
    write_grant(
        &store.file(&second).unwrap(),
        &json!({"access_token":"other","account_id":"same"}),
    )
    .unwrap();
    let d = super::Desktop::new(store, true).unwrap();
    let active = d.pool.reserve(None, &[], 1).unwrap();
    d.store
        .lock()
        .unwrap()
        .edit(&first, "first", false, 1)
        .unwrap();
    d.reload().unwrap();
    assert_eq!(d.pool.reserve(None, &[], 1).err(), Some(429));
    drop(active);
    assert_eq!(d.pool.reserve(None, &[], 1).unwrap().id, second);
    {
        let store = d.store.lock().unwrap();
        store.edit(&first, "first", true, 1).unwrap();
        write_grant(
            &store.file(&first).unwrap(),
            &json!({"access_token":"first","account_id":"same","expires_at":1}),
        )
        .unwrap();
    }
    d.reload().unwrap();
    assert_eq!(d.pool.reserve(None, &[], 1).unwrap().id, second);
}

#[test]
fn interrupted_settings_restore_key_proxy_and_config_together() {
    let dir = tempdir().unwrap();
    let store = Store::open(dir.path().into()).unwrap();
    let previous = Secrets {
        key: "original".into(),
        proxy: "old".into(),
    };
    store.save_secrets(&previous).unwrap();
    let config = store.get("config").unwrap();
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = store.save_settings(
            &Secrets {
                key: "new".into(),
                proxy: "changed".into(),
            },
            "{}",
            |_| panic!("interrupted"),
            |_, _| Ok(()),
        );
    }));
    assert!(interrupted.is_err());
    drop(store);
    let store = Store::open(dir.path().into()).unwrap();
    let restored = store.secrets().unwrap();
    assert_eq!(
        (restored.key, restored.proxy),
        (previous.key, previous.proxy)
    );
    assert_eq!(store.get("config").unwrap(), config);
}

#[test]
fn editing_account_details_cannot_reenable_a_disabled_account() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let id = store.add(json!({"access_token":"one"}), None).unwrap();
    store.patch_account(&id, None, Some(false), None).unwrap();
    store
        .patch_account(&id, Some("renamed"), None, Some(8))
        .unwrap();
    let row = store.accounts().unwrap().remove(0);
    assert_eq!(
        (row.label.as_str(), row.weight, row.enabled),
        ("renamed", 8, false)
    );
}

#[cfg(windows)]
#[test]
fn locked_settings_recover_before_read_and_keep_committed_success() {
    use std::os::windows::fs::OpenOptionsExt;
    for committed in [true, false] {
        let dir = tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let secrets = |key: &str| Secrets {
            key: key.into(),
            ..Default::default()
        };
        store.save_secrets(&secrets("original")).unwrap();
        let mut lock = None;
        let result = store.save_settings(
            &secrets("changed"),
            "{}",
            |_| {
                let file = if committed {
                    "secrets.rollback"
                } else {
                    "secrets.json"
                };
                lock = Some(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(if committed { 0 } else { 3 })
                        .open(dir.path().join(file))
                        .unwrap(),
                );
                if committed {
                    Ok(())
                } else {
                    Err("autostart")
                }
            },
            |_, _| Ok(()),
        );
        assert_eq!(result.is_ok(), committed, "{result:?}");
        if committed {
            assert_eq!(store.secrets().unwrap().key, "changed");
            drop(store);
            let reopened = Store::open(dir.path().into()).unwrap();
            assert_eq!(reopened.secrets().unwrap().key, "changed");
            assert!(reopened.settings_recovery_pending());
            assert!(reopened.save_secrets(&secrets("third")).is_err());
            drop(lock);
            assert_eq!(reopened.secrets().unwrap().key, "changed");
            assert!(!reopened.settings_recovery_pending());
            continue;
        } else {
            assert!(store.secrets().is_err());
        }
        drop(lock);
        assert_eq!(
            store.secrets().unwrap().key,
            if committed { "changed" } else { "original" }
        );
        assert!(!dir.path().join("secrets.rollback").exists());
    }
}

#[test]
fn shared_refresh_capacity_survives_route_switch() {
    let dir = tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let first = store
        .add(
            json!({"access_token":"first","refresh_token":"shared"}),
            None,
        )
        .unwrap();
    let second = store.add(json!({"access_token":"second"}), None).unwrap();
    write_grant(
        &store.file(&second).unwrap(),
        &json!({"access_token":"second","refresh_token":"shared"}),
    )
    .unwrap();
    let d = super::Desktop::new(store, true).unwrap();
    let lease = d.pool.reserve(None, &[], 1).unwrap();
    assert_eq!(d.pool.reserve(None, &[], 1).err(), Some(429));
    d.store
        .lock()
        .unwrap()
        .edit(&first, "first", false, 1)
        .unwrap();
    d.reload().unwrap();
    assert_eq!(d.pool.reserve(None, &[], 1).err(), Some(429));
    drop(lease);
    assert_eq!(d.pool.reserve(None, &[], 1).unwrap().id, second);
}
