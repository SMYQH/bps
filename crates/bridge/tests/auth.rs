use bridge::auth::*;
use serde_json::json;
#[test]
fn expiry_and_ambiguity() {
    assert!(credentials(&json!({"access_token":"x","expires_in":300})).is_err());
    assert!(credentials(&json!({"access_token":"x","tokens":{"access_token":"y"}})).is_err());
    assert_eq!(
        credentials(
            &json!({"access_token":"x","obtained_at":"2020-01-01T00:00:00Z","expires_in":60})
        )
        .unwrap()
        .expires,
        Some(1577836860)
    );
}
#[test]
fn browser_callback_checks_state() {
    let flow = Browser::new();
    assert!(flow
        .code(&format!("{REDIRECT}?state=wrong&code=test"))
        .is_err());
    assert!(flow.code("https://elsewhere.test/").is_err());
    let state = flow
        .url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1;
    assert_eq!(
        flow.code(&format!("{REDIRECT}?code=ok&state={state}"))
            .unwrap(),
        "ok"
    );
}
