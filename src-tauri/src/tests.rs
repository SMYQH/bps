use super::*;
#[test]
fn cleared_messages_do_not_remain_in_database_pages() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage::Store::open(dir.path().into()).unwrap();
    let marker = "test-only-private-content";
    s.record(&bridge::Summary {
        id: "one".into(),
        at: chrono::Utc::now().timestamp_millis(),
        upstream_error: Some(marker.repeat(4096)),
        ..Default::default()
    })
    .unwrap();
    let contains = || {
        std::fs::read(dir.path().join("smarter-gpt.db"))
            .unwrap()
            .windows(marker.len())
            .any(|v| v == marker.as_bytes())
    };
    assert!(contains());
    s.db.execute("DELETE FROM requests", []).unwrap();
    assert!(!contains());
}
#[test]
fn upgrade_only_adds_luna_to_untouched_defaults_once() {
    for customized in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let store = storage::Store::open(dir.path().into()).unwrap();
        let mut cfg = store.config().unwrap();
        assert_eq!(cfg.models.pop().unwrap().id, "gpt-6-luna");
        cfg.port = 8791;
        if customized {
            cfg.models[0].accounts.push("limited".into());
        }
        let old = serde_json::to_string(&cfg).unwrap();
        store.set("config", &old).unwrap();
        let d = Desktop::new(store, true).unwrap();
        let updated = d.store.lock().unwrap().config().unwrap();
        assert_eq!(updated.port, 8791);
        assert_eq!(updated.models.len(), if customized { 2 } else { 3 });
        d.store.lock().unwrap().set("config", &old).unwrap();
        drop(d);
        let d = Desktop::new(storage::Store::open(dir.path().into()).unwrap(), true).unwrap();
        assert_eq!(d.store.lock().unwrap().config().unwrap().models.len(), 2);
    }
}
#[test]
fn history_is_bounded_and_ordered() {
    let dir = tempfile::tempdir().unwrap();
    let store = storage::Store::open(dir.path().into()).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    for i in 0..105 {
        store
            .record(&bridge::Summary {
                id: i.to_string(),
                at: now - i,
                ..Default::default()
            })
            .unwrap();
    }
    let rows = store.metrics(&metrics::Query::default()).unwrap().rows;
    assert_eq!(rows.len(), 100);
    assert_eq!(rows[0].id, "0");
}
#[test]
fn only_twenty_newest_successes_keep_bodies_across_restart() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage::Store::open(dir.path().into()).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    for i in 0..22 {
        s.record(&bridge::Summary {
            id: i.to_string(),
            at: if i == 21 { now - 100 } else { now },
            account: (i % 2).to_string(),
            outcome: "ok".into(),
            test: i % 2 == 0,
            success: Some(bridge::Exchange {
                request: format!(r#"{{"input":{i}}}"#),
                response: format!(r#"{{"output":{i}}}"#),
            }),
            upstream_error: (i == 0).then(|| "retry".into()),
            ..Default::default()
        })
        .unwrap();
    }
    s.record(&bridge::Summary {
        id: "failure".into(),
        at: now,
        outcome: "HTTP 401".into(),
        upstream_error: Some("failed".into()),
        ..Default::default()
    })
    .unwrap();
    drop(s);
    let s = storage::Store::open(dir.path().into()).unwrap();
    let rows = s.metrics(&metrics::Query::default()).unwrap().rows;
    assert_eq!(rows.len(), 23);
    assert_eq!(rows.iter().filter(|r| r.has_success).count(), 20);
    assert!(rows.iter().all(|r| r.success.is_none()));
    assert!(s.success_detail("0").is_err());
    assert!(s.success_detail("21").is_err());
    assert_eq!(s.upstream_error("0").unwrap(), "retry");
    assert_eq!(s.upstream_error("failure").unwrap(), "failed");
    let detail = s.success_detail("20").unwrap();
    assert_eq!(detail.request, r#"{"input":20}"#);
    assert_eq!(detail.response, r#"{"output":20}"#);
    s.db.execute("UPDATE requests SET at=0 WHERE id='20'", [])
        .unwrap();
    s.prune().unwrap();
    assert!(s.success_detail("20").is_err());
    assert!(s.success_detail("1").is_ok());
    s.db.execute("DELETE FROM requests", []).unwrap();
    assert!(s.success_detail("1").is_err());
}
#[test]
fn raw_upstream_error_survives_restart_and_expires_with_request() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage::Store::open(dir.path().into()).unwrap();
    let raw = "  {\"message\": \"private <secret> 请求\"}\n";
    for (id, age) in [("recent", 0), ("expired", 604800001)] {
        s.record(&bridge::Summary {
            id: id.into(),
            at: chrono::Utc::now().timestamp_millis() - age,
            upstream_error: Some(raw.into()),
            ..Default::default()
        })
        .unwrap();
    }
    drop(s);
    let s = storage::Store::open(dir.path().into()).unwrap();
    let rows = s.metrics(&metrics::Query::default()).unwrap().rows;
    assert!(rows[0].has_upstream_error);
    assert!(rows[0].upstream_error.is_none());
    assert_eq!(s.upstream_error("recent").unwrap(), raw);
    assert!(s.upstream_error("expired").is_err());
    s.db.execute("DELETE FROM requests", []).unwrap();
    assert!(s.upstream_error("recent").is_err());
}
#[test]
fn starts_stopped() {
    assert!(!Service::default().running());
}
#[test]
fn close_hides_window() {
    assert!(hide_on_close("main"));
    assert!(!hide_on_close("login"));
}
#[test]
fn count_final_event_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage::Store::open(dir.path().into()).unwrap();
    let item = bridge::Summary {
        id: "a".into(),
        at: chrono::Utc::now().timestamp_millis(),
        model: "test".into(),
        outcome: "ok".into(),
        ..Default::default()
    };
    s.record(&item).unwrap();
    s.record(&item).unwrap();
    drop(s);
    let s = storage::Store::open(dir.path().into()).unwrap();
    let rows = s.metrics(&metrics::Query::default()).unwrap().rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].input.is_none());
}
#[test]
fn reject_stale_preview() {
    let original = "# existing\nmodel = 'm'\n[projects.demo]\ntrust_level = 'trusted'\n";
    let (text, removed_auth) = integrations::render(original, 8790, "gpt-6.2-sol", true).unwrap();
    assert!(!removed_auth);
    assert!(text.contains("[projects.demo]"));
    assert!(text.contains("# existing"));
    assert!(text.contains("SMARTER_GPT_API_KEY"));
    assert_eq!(
        integrations::render(&text, 8790, "gpt-6.2-sol", true)
            .unwrap()
            .0,
        text
    );
    assert!(integrations::ensure_revision(Some(original), Some(&text), "wrong").is_err());
}
#[test]
fn cc_switch_owns_selection() {
    let u = integrations::link(8790, "gpt-6.2-sol");
    assert!(u.contains("enabled=false"));
    assert!(u.contains("app=codex"));
    assert!(u.contains("apiKey=local-placeholder"));
}
#[test]
fn signed_updates_require_an_installed_build_with_a_key() {
    assert!(!updater::uses_signed_updates(true, Some("key")));
    assert!(!updater::uses_signed_updates(false, None));
    assert!(updater::uses_signed_updates(false, Some("key")));
}

#[test]
#[ignore = "requires an isolated signed package under target/signing-test"]
fn tampered_update_rejected() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use minisign_verify::{PublicKey, Signature};
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/signing-test");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(folder.join("latest.json")).unwrap()).unwrap();
    let encoded = manifest["platforms"]["windows-x86_64"]["signature"]
        .as_str()
        .unwrap();
    let decode = |s: &str| String::from_utf8(STANDARD.decode(s.trim()).unwrap()).unwrap();
    let sig = Signature::decode(&decode(encoded)).unwrap();
    let key = PublicKey::decode(&decode(
        &std::env::var("SMARTER_GPT_UPDATE_PUBKEY").unwrap(),
    ))
    .unwrap();
    let mut bytes = std::fs::read(folder.join("Smarter-GPT-x64-setup.exe")).unwrap();
    key.verify(&bytes, &sig, true).unwrap();
    bytes[1] ^= 1;
    assert!(key.verify(&bytes, &sig, true).is_err())
}

#[test]
fn negative_usage_is_missing_in_new_and_legacy_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = storage::Store::open(dir.path().into()).unwrap();
    s.record(&bridge::Summary {
        id: "negative".into(),
        at: chrono::Utc::now().timestamp_millis(),
        input: Some(-1),
        cached_input: Some(0),
        output: Some(-3),
        ..Default::default()
    })
    .unwrap();
    let check = |s: &storage::Store| {
        let row = s.metrics(&Default::default()).unwrap().rows.remove(0);
        assert_eq!(
            (row.input, row.cached_input, row.output),
            (None, None, None)
        );
    };
    check(&s);
    s.db.execute("UPDATE requests SET input=-1,cached_input=0,output=-3", [])
        .unwrap();
    drop(s);
    check(&storage::Store::open(dir.path().into()).unwrap());
}
