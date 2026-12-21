use crate::{random_id, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chrono::{DateTime, Utc};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
const CLIENT: &str = "app_fnr0pYvVwwFDocDumLG3H2Bp";
const TOKEN: &str = "https://auth.openai.com/oauth/token?unified=true";
const DEVICE: &str = "https://auth.openai.com/basispoints/deviceauth/callback";
pub const DEVICE_PAGE:&str="https://auth.openai.com/api/accounts/deviceauth/authorize?client_id=app_fnr0pYvVwwFDocDumLG3H2Bp";
pub const REDIRECT:&str="https://bps.openai.com/basispoints/extension/360590d7-f8f9-4d88-bf75-0edfe0a4b9f3/auth/callback";
const INVALID: &str = "invalid_oauth";

#[derive(Clone)]
pub struct Credentials {
    pub token: String,
    pub identity: Option<String>,
    pub expires: Option<i64>,
    pub refresh_at: Option<i64>,
}
fn required<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(INVALID)
}
fn timestamp(v: &Value) -> Result<i64> {
    v.as_i64()
        .or_else(|| {
            DateTime::parse_from_rfc3339(v.as_str()?)
                .ok()
                .map(|d| d.timestamp())
        })
        .filter(|n| *n > 0)
        .ok_or(INVALID)
}
fn token_claims(token: &str) -> Value {
    token
        .split('.')
        .nth(1)
        .and_then(|s| B64.decode(s).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

// These claims are display hints only. Never use them for routing or deduplication.
pub fn account_email(grant: &Value) -> Option<String> {
    let id = token_claims(grant["id_token"].as_str().unwrap_or_default());
    let access = token_claims(grant["access_token"].as_str().unwrap_or_default());
    let email = [&id, &access, grant]
        .into_iter()
        .flat_map(|v| [&v["email"], &v["https://api.openai.com/profile"]["email"]])
        .filter_map(Value::as_str)
        .map(str::trim)
        .find(|s| {
            s.len() <= 254
                && !s.chars().any(|c| c.is_whitespace() || c.is_control())
                && s.split_once('@').is_some_and(|(local, domain)| {
                    !local.is_empty() && !domain.is_empty() && !domain.contains('@')
                })
        })
        .map(str::to_owned);
    email
}

#[test]
fn full_email_prefers_id_token_then_access_profile() {
    let jwt = |v: Value| format!("header.{}.sig", B64.encode(v.to_string()));
    let mut grant = json!({
        "id_token":jwt(json!({"email":"Name+work@example.org"})),
        "access_token":jwt(json!({"https://api.openai.com/profile":{"email":"other@example.org"}}))
    });
    assert_eq!(
        account_email(&grant).as_deref(),
        Some("Name+work@example.org")
    );
    grant["id_token"] = json!("opaque");
    assert_eq!(account_email(&grant).as_deref(), Some("other@example.org"));
    assert_eq!(account_email(&json!({"email":"bad @example.org"})), None);
}

pub fn credentials(v: &Value) -> Result<Credentials> {
    if !v.is_object()
        || v.get("tokens").is_some()
        || v.get("auth_mode").is_some()
        || v.get("client_id").is_some_and(|id| id != CLIENT)
        || !v["OPENAI_API_KEY"].is_null()
    {
        return Err(INVALID);
    }
    if v.get("token_type").is_some() && !required(v, "token_type")?.eq_ignore_ascii_case("bearer") {
        return Err(INVALID);
    }
    let token = required(v, "access_token")?;
    if token.starts_with("REPLACE_")
        || token.len() > 32768
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._~-".contains(&c))
    {
        return Err(INVALID);
    }
    let claims = token_claims(token);
    if claims.get("client_id").is_some_and(|id| id != CLIENT) {
        return Err(INVALID);
    }
    let mut expires = claims["exp"].as_i64();
    let declared = if !v["expires_at"].is_null() {
        Some(timestamp(&v["expires_at"])?)
    } else if !v["expires_in"].is_null() {
        let duration = v["expires_in"]
            .as_i64()
            .filter(|x| (1..=31536000).contains(x))
            .ok_or(INVALID)?;
        if v["obtained_at"].is_null() && expires.is_some() {
            None
        } else {
            Some(
                timestamp(&v["obtained_at"])?
                    .checked_add(duration)
                    .ok_or(INVALID)?,
            )
        }
    } else {
        None
    };
    expires = expires.into_iter().chain(declared).min();
    let refresh_at = expires.and_then(|end| {
        if v["client_id"] != CLIENT && claims["client_id"] != CLIENT {
            return None;
        }
        required(v, "refresh_token").ok()?;
        let lead = (v["expires_in"].as_i64().unwrap_or(3600) / 2).clamp(0, 300);
        let due = end.saturating_sub(lead);
        match &v["earliest_refresh_at"] {
            Value::Null => Some(due),
            earliest => Some(due.max(timestamp(earliest).ok()?)),
        }
    });
    let account = claims["https://api.openai.com/auth"]["chatgpt_account_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| v["account_id"].as_str().filter(|s| !s.is_empty()));
    // Workspace members share an account ID. A token rotation preserves the subject.
    let subject = claims["sub"].as_str().filter(|s| !s.is_empty());
    let identity = (account.is_some() || subject.is_some()).then(|| {
        format!(
            "{:x}",
            Sha256::digest(json!([account, subject]).to_string())
        )
    });
    Ok(Credentials {
        token: token.into(),
        identity,
        expires,
        refresh_at,
    })
}
pub struct Browser {
    pub url: Url,
    state: String,
    verifier: String,
}
impl Default for Browser {
    fn default() -> Self {
        Self::new()
    }
}
impl Browser {
    pub fn new() -> Self {
        let state = random_id();
        let verifier = random_id();
        let mut url = Url::parse("https://auth.openai.com/oauth/authorize").unwrap();
        url.query_pairs_mut().extend_pairs([
            ("client_id", CLIENT),
            ("redirect_uri", REDIRECT),
            ("response_type", "code"),
            (
                "scope",
                "openid offline_access email profile organization.read",
            ),
            ("state", &state),
            ("code_challenge", &B64.encode(Sha256::digest(&verifier))),
            ("code_challenge_method", "S256"),
        ]);
        Self {
            url,
            state,
            verifier,
        }
    }
    pub fn code(&self, callback: &str) -> Result<String> {
        if callback.len() > 16384
            || !callback.starts_with(&format!("{REDIRECT}?"))
            || callback.contains('#')
        {
            return Err(INVALID);
        }
        let url = Url::parse(callback).map_err(|_| INVALID)?;
        let (mut state, mut code) = (None, None);
        for (k, v) in url.query_pairs() {
            match k.as_ref() {
                "state" if state.is_none() => state = Some(v),
                "code" if code.is_none() => code = Some(v),
                "state" | "code" | "error" => return Err(INVALID),
                _ => (),
            }
        }
        if state.as_deref() != Some(&self.state) {
            return Err(INVALID);
        }
        code.filter(|s| !s.trim().is_empty())
            .map(|s| s.into_owned())
            .ok_or(INVALID)
    }
    pub async fn finish(&self, c: &Client, callback: &str) -> Result<Value> {
        exchange(c, &self.code(callback)?, &self.verifier, REDIRECT).await
    }
}
async fn read(r: reqwest::Response, rejected: &'static str) -> Result<Value> {
    if !r.status().is_success() {
        return Err(rejected);
    }
    r.json().await.map_err(|_| INVALID)
}
fn oauth_post(c: &Client, url: &str) -> reqwest::RequestBuilder {
    c.post(url)
        .header("Accept", "application/json")
        .timeout(std::time::Duration::from_secs(30))
}
async fn exchange(c: &Client, code: &str, verifier: &str, redirect: &str) -> Result<Value> {
    let r = oauth_post(c, TOKEN)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", CLIENT),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|_| "oauth_network")?;
    let mut v = read(r, "oauth_rejected").await?;
    if !v.is_object() || v.get("expires_in").is_none() {
        return Err(INVALID);
    }
    v["obtained_at"] = json!(Utc::now().to_rfc3339());
    v["client_id"] = json!(CLIENT);
    credentials(&v)?;
    Ok(v)
}

pub async fn refresh(c: &Client, grant: &Value) -> Result<Value> {
    refresh_at_url(c, grant, TOKEN).await
}

async fn refresh_at_url(c: &Client, grant: &Value, url: &str) -> Result<Value> {
    let old = credentials(grant)?;
    if old.refresh_at.is_none_or(|at| at > Utc::now().timestamp()) {
        return Err("refresh_not_due");
    }
    let response = c
        .post(url)
        .timeout(std::time::Duration::from_secs(20))
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT),
            ("refresh_token", required(grant, "refresh_token")?),
        ])
        .send()
        .await
        .map_err(|e| {
            if e.is_connect() {
                "oauth_network"
            } else {
                "refresh_failed"
            }
        })?;
    let mut next = read(response, "oauth_rejected").await?;
    if next.get("expires_in").is_none() {
        return Err(INVALID);
    }
    for key in ["refresh_token", "id_token", "scope", "account_id"] {
        if next[key].is_null() && !grant[key].is_null() {
            next[key] = grant[key].clone();
        }
    }
    if next["client_id"].is_null() {
        next["client_id"] = json!(CLIENT);
    }
    next["obtained_at"] = json!(Utc::now().to_rfc3339());
    let new = credentials(&next)?;
    if new.refresh_at.is_none()
        || new.expires.is_none_or(|end| end <= Utc::now().timestamp())
        || (old.identity.is_some() && new.identity != old.identity)
    {
        return Err(INVALID);
    }
    Ok(next)
}
pub async fn device(c: &Client, show: impl FnOnce(&str, &str) -> Result<()>) -> Result<Value> {
    device_at(c, "https://auth.openai.com/api/accounts/deviceauth", show).await
}

async fn device_at(
    c: &Client,
    base: &str,
    show: impl FnOnce(&str, &str) -> Result<()>,
) -> Result<Value> {
    let start = read(
        oauth_post(c, &format!("{base}/usercode"))
            .json(&json!({"client_id":CLIENT}))
            .send()
            .await
            .map_err(|_| "oauth_network")?,
        "device_code_rejected",
    )
    .await?;
    let id = required(&start, "device_auth_id")?;
    let code = required(&start, "user_code")?;
    let mut wait = start["interval"]
        .as_u64()
        .or_else(|| start["interval"].as_str()?.parse().ok())
        .unwrap_or(5)
        .clamp(1, 300);
    show(DEVICE_PAGE, code)?;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let r = oauth_post(c, &format!("{base}/token"))
            .json(&json!({"client_id":CLIENT,"device_auth_id":id,"user_code":code}))
            .send()
            .await
            .map_err(|_| "oauth_network")?;
        let ok = r.status().is_success();
        let g: Value = r.json().await.map_err(|_| INVALID)?;
        if !ok {
            match g["error"].as_str().or(g["error"]["code"].as_str()) {
                Some("authorization_pending" | "deviceauth_authorization_pending") => continue,
                Some("slow_down") => {
                    wait += 5;
                    continue;
                }
                _ => return Err("oauth_rejected"),
            }
        }
        let verifier = required(&g, "code_verifier")?;
        if !(43..=128).contains(&verifier.len())
            || B64.encode(Sha256::digest(verifier)) != required(&g, "code_challenge")?
        {
            return Err(INVALID);
        }
        return exchange(c, required(&g, "authorization_code")?, verifier, DEVICE).await;
    }
}

#[cfg(test)]
mod login_tests {
    use super::*;
    use axum::{http::HeaderMap, routing::post, Json, Router};
    use std::collections::HashMap;

    #[test]
    fn browser_link_matches_bps_and_binds_a_fresh_verifier() {
        let flow = Browser::new();
        let other = Browser::new();
        let params: HashMap<_, _> = flow.url.query_pairs().collect();
        assert_eq!(
            flow.url.origin().ascii_serialization(),
            "https://auth.openai.com"
        );
        assert_eq!(flow.url.path(), "/oauth/authorize");
        assert_eq!(params.len(), 7);
        assert_eq!(params["client_id"], "app_fnr0pYvVwwFDocDumLG3H2Bp");
        assert_eq!(params["redirect_uri"], "https://bps.openai.com/basispoints/extension/360590d7-f8f9-4d88-bf75-0edfe0a4b9f3/auth/callback");
        assert_eq!(params["response_type"], "code");
        assert_eq!(
            params["scope"],
            "openid offline_access email profile organization.read"
        );
        assert_eq!(params["code_challenge_method"], "S256");
        assert_eq!(
            params["code_challenge"],
            B64.encode(Sha256::digest(&flow.verifier))
        );
        assert_eq!(params["state"], flow.state);
        assert_ne!(flow.state, other.state);
        assert_ne!(flow.verifier, other.verifier);
        assert!(!flow.url.as_str().contains(&flow.verifier));
    }

    #[tokio::test]
    async fn rejected_device_request_is_distinct_from_denied_consent() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().route(
            "/usercode",
            post(|| async { axum::http::StatusCode::FORBIDDEN }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let result = device_at(&crate::client("").unwrap(), &base, |_, _| {
            panic!("a rejected request has no device prompt")
        })
        .await;
        server.abort();
        assert_eq!(result, Err("device_code_rejected"));
    }

    #[tokio::test]
    async fn device_prompt_failure_stops_before_polling() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().route(
            "/usercode",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["accept"], "application/json");
                assert_eq!(body, json!({"client_id": "app_fnr0pYvVwwFDocDumLG3H2Bp"}));
                Json(json!({"device_auth_id":"private", "user_code":"CODE-123", "interval":"1"}))
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = crate::client("").unwrap();
        let result = device_at(&client, &url, |page, code| {
            assert_eq!(page, "https://auth.openai.com/api/accounts/deviceauth/authorize?client_id=app_fnr0pYvVwwFDocDumLG3H2Bp");
            assert_eq!(code, "CODE-123");
            Err("prompt_failed")
        }).await;
        server.abort();
        assert_eq!(result, Err("prompt_failed"));
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;
    use axum::{routing::post, Form, Json, Router};
    use std::collections::HashMap;

    fn grant() -> Value {
        json!({"client_id": CLIENT, "access_token":"old", "refresh_token":"rt",
            "expires_at":1, "account_id":"account", "scope":"openid"})
    }

    #[test]
    fn renewal_respects_bps_window_and_requires_client_and_rt() {
        let mut v = grant();
        v["expires_at"] = json!(1000);
        assert_eq!(credentials(&v).unwrap().refresh_at, Some(700));
        v["earliest_refresh_at"] = json!(900);
        assert_eq!(credentials(&v).unwrap().refresh_at, Some(900));
        for key in ["client_id", "refresh_token"] {
            let mut incomplete = v.clone();
            incomplete.as_object_mut().unwrap().remove(key);
            assert_eq!(credentials(&incomplete).unwrap().refresh_at, None);
        }
    }

    #[tokio::test]
    async fn refresh_posts_bps_form_and_validates_rotated_grant() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let app = Router::new().route(
            "/token",
            post(|Form(form): Form<HashMap<String, String>>| async move {
                assert_eq!(form.len(), 3);
                assert_eq!(form["client_id"], CLIENT);
                assert_eq!(form["grant_type"], "refresh_token");
                let mut reply =
                    json!({"access_token":"new","token_type":"Bearer","expires_in":3600});
                match form["refresh_token"].as_str() {
                    "rt" => reply["refresh_token"] = json!("rotated"),
                    "reuse" => (),
                    "changed" => reply["account_id"] = json!("other"),
                    "expired" => reply["expires_in"] = json!(0),
                    _ => panic!("unexpected RT"),
                }
                Json(reply)
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = crate::client("").unwrap();
        let mut v = grant();
        for (rt, expected) in [("rt", "rotated"), ("reuse", "reuse")] {
            v["refresh_token"] = json!(rt);
            let next = refresh_at_url(&client, &v, &url).await.unwrap();
            assert_eq!(next["access_token"], "new");
            assert_eq!(next["refresh_token"], expected);
            assert_eq!(next["scope"], "openid");
            assert!(credentials(&next).unwrap().expires.unwrap() > Utc::now().timestamp());
            assert_eq!(
                refresh_at_url(&client, &next, &url).await,
                Err("refresh_not_due")
            );
        }
        for rt in ["changed", "expired"] {
            v["refresh_token"] = json!(rt);
            assert_eq!(refresh_at_url(&client, &v, &url).await, Err(INVALID));
        }
        server.abort();
    }
}
