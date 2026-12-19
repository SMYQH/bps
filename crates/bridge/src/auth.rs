use crate::{random_id, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use chrono::{DateTime, Utc};
use reqwest::{Client, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
const CLIENT: &str = "app_fnr0pYvVwwFDocDumLG3H2Bp";
const DEVICE: &str = "https://auth.openai.com/basispoints/deviceauth/callback";
pub const DEVICE_PAGE:&str="https://auth.openai.com/api/accounts/deviceauth/authorize?client_id=app_fnr0pYvVwwFDocDumLG3H2Bp";
pub const REDIRECT:&str="https://bps.openai.com/basispoints/extension/360590d7-f8f9-4d88-bf75-0edfe0a4b9f3/auth/callback";
const INVALID: &str = "invalid_oauth";

#[derive(Clone)]
pub struct Credentials {
    pub token: String,
    pub identity: String,
    pub expires: Option<i64>,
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
pub fn credentials(v: &Value) -> Result<Credentials> {
    if !v.is_object()
        || (v.get("tokens").is_some() && v.get("access_token").is_some())
        || !v["OPENAI_API_KEY"].is_null()
    {
        return Err(INVALID);
    }
    let t = v.get("tokens").unwrap_or(v);
    if v.get("token_type").is_some() && !required(v, "token_type")?.eq_ignore_ascii_case("bearer") {
        return Err(INVALID);
    }
    let token = required(t, "access_token")?;
    if token.starts_with("REPLACE_")
        || token.len() > 32768
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._~-".contains(&c))
    {
        return Err(INVALID);
    }
    let claims: Value = token
        .split('.')
        .nth(1)
        .and_then(|s| B64.decode(s).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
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
    let id = claims["https://api.openai.com/auth"]["chatgpt_account_id"]
        .as_str()
        .or(t["account_id"].as_str())
        .or(claims["sub"].as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(token);
    Ok(Credentials {
        token: token.into(),
        identity: format!("{:x}", Sha256::digest(id)),
        expires,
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
async fn read(r: reqwest::Response) -> Result<Value> {
    if !r.status().is_success() {
        return Err("oauth_rejected");
    }
    r.json().await.map_err(|_| INVALID)
}
async fn exchange(c: &Client, code: &str, verifier: &str, redirect: &str) -> Result<Value> {
    let r = c
        .post("https://auth.openai.com/oauth/token?unified=true")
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
    let mut v = read(r).await?;
    if !v.is_object() || v.get("expires_in").is_none() {
        return Err(INVALID);
    }
    v["obtained_at"] = json!(Utc::now().to_rfc3339());
    v["client_id"] = json!(CLIENT);
    credentials(&v)?;
    Ok(v)
}
pub async fn device(c: &Client, show: impl FnOnce(&str)) -> Result<Value> {
    let start = read(
        c.post("https://auth.openai.com/api/accounts/deviceauth/usercode")
            .json(&json!({"client_id":CLIENT}))
            .send()
            .await
            .map_err(|_| "oauth_network")?,
    )
    .await?;
    let id = required(&start, "device_auth_id")?;
    let code = required(&start, "user_code")?;
    let mut wait = start["interval"]
        .as_u64()
        .or_else(|| start["interval"].as_str()?.parse().ok())
        .unwrap_or(5)
        .clamp(1, 300);
    show(code);
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
        let r = c
            .post("https://auth.openai.com/api/accounts/deviceauth/token")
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
