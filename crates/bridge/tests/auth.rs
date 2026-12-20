use bridge::auth::*;
use serde_json::json;

#[test]
fn workspace_members_keep_distinct_identities_across_renewals() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let identity = |account: &str, sub: &str, nonce: &str| {
        let claims = json!({"sub":sub,"nonce":nonce,
            "https://api.openai.com/auth":{"chatgpt_account_id":account}});
        let token = format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.to_string()));
        credentials(&json!({"access_token":token}))
            .unwrap()
            .identity
            .unwrap()
    };
    let first = identity("team", "alice", "a");
    assert_eq!(first, identity("team", "alice", "b"));
    assert_ne!(first, identity("team", "bob", "a"));
    assert_ne!(first, identity("other", "alice", "a"));
    let opaque = credentials(&json!({"access_token":"opaque","account_id":"team"})).unwrap();
    assert_eq!(Some(identity("team", "", "a")), opaque.identity);
}
#[test]
fn renamed_codex_state_and_foreign_clients_are_rejected() {
    for v in [
        json!({"auth_mode":"chatgpt","OPENAI_API_KEY":null,"tokens":{"access_token":"x"}}),
        json!({"tokens":{"access_token":"x","id_token":"y"},"last_refresh":"2026-01-01T00:00:00Z"}),
        json!({"access_token":"x","auth_mode":"chatgpt"}),
        json!({"access_token":"x","client_id":"other"}),
        json!({"access_token":"x.eyJjbGllbnRfaWQiOiJvdGhlciJ9.y"}),
    ] {
        assert_eq!(credentials(&v).err(), Some("invalid_oauth"));
    }
    assert!(
        credentials(&json!({"access_token":"x","client_id":"app_fnr0pYvVwwFDocDumLG3H2Bp"}))
            .is_ok()
    );
    assert!(credentials(&json!({"access_token":"opaque","account_id":"a"})).is_ok());
}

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
