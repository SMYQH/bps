use super::*;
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
    let rows = s.metrics().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].input.is_none());
}
#[test]
fn reject_stale_preview() {
    let original = "# existing\nmodel = 'm'\n[projects.demo]\ntrust_level = 'trusted'\n";
    let text = integrations::render(original, 8790, "gpt-6.2-sol", true).unwrap();
    assert!(text.contains("[projects.demo]"));
    assert!(text.contains("# existing"));
    assert!(text.contains("SMARTER_GPT_API_KEY"));
    assert_eq!(
        integrations::render(&text, 8790, "gpt-6.2-sol", true).unwrap(),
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
fn portable_download_only() {
    assert!(!updater::can_install(true, Some("key")));
    assert!(!updater::can_install(false, None));
}
