use super::*;
use bridge::auth::{self, Browser};
use std::{sync::Mutex, time::Duration};
use tauri::{WebviewUrl, WebviewWindowBuilder};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

#[tauri::command]
pub fn edit_account(
    d: State<Desktop>,
    id: String,
    label: Option<String>,
    enabled: Option<bool>,
    weight: Option<i32>,
) -> Result<()> {
    d.store
        .lock()
        .unwrap()
        .patch_account(&id, label.as_deref(), enabled, weight)?;
    d.reload()
}
#[tauri::command]
pub async fn export_account(d: State<'_, Desktop>, id: String) -> Result<()> {
    let dest = rfd::AsyncFileDialog::new()
        .add_filter("BPS OAuth", &["json"])
        .set_file_name("oauth.json")
        .save_file()
        .await
        .ok_or("cancelled")?;
    d.store.lock().unwrap().export_account(&id, dest.path())
}

#[tauri::command]
pub fn remove_account(d: State<Desktop>, id: String) -> Result<()> {
    let removed = d.store.lock().unwrap().remove(&id);
    let refreshed = d.reload();
    removed.and(refreshed)
}

struct IsolatedWindow(tauri::WebviewWindow);
impl Drop for IsolatedWindow {
    fn drop(&mut self) {
        let _ = self.0.destroy();
    }
}
async fn browser(app: &tauri::AppHandle, proxy: &str, client: &reqwest::Client) -> Result<Value> {
    let flow = Browser::new();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Mutex::new(Some(tx));
    let label = format!("login-{}", uuid::Uuid::new_v4().simple());
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::External(flow.url.clone()))
        .title("Smarter GPT · OAuth")
        .inner_size(570., 740.)
        .center()
        .incognito(true)
        .devtools(false)
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_navigation(move |u| {
            if u.as_str().starts_with(auth::REDIRECT) {
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(u.to_string());
                }
                return false;
            }
            u.scheme() == "https" && u.host_str() != Some("tauri.localhost")
        });
    if !proxy.is_empty() {
        let url = reqwest::Url::parse(proxy).map_err(|_| "invalid_proxy")?;
        if !url.username().is_empty()
            || url.password().is_some()
            || !matches!(url.scheme(), "http" | "socks5")
        {
            return Err("browser_proxy");
        }
        builder = builder.proxy_url(url)
    }
    let window = IsolatedWindow(builder.build().map_err(|_| "browser_failed")?);
    let closed = CancellationToken::new();
    let signal = closed.clone();
    window.0.on_window_event(move |e| {
        if matches!(e, tauri::WindowEvent::Destroyed) {
            signal.cancel()
        }
    });
    let callback = tokio::select! {r=rx=>r.map_err(|_|"cancelled")?,_=closed.cancelled()=>return Err("cancelled")};
    drop(window);
    flow.finish(client, &callback).await
}
type BrowserReturn = (Browser, String);

#[derive(Default)]
pub struct Login {
    token: CancellationToken,
    link: Option<(Browser, oneshot::Sender<BrowserReturn>)>,
}
impl Login {
    fn with_link() -> (Self, oneshot::Receiver<BrowserReturn>) {
        let (tx, rx) = oneshot::channel();
        (
            Self {
                link: Some((Browser::new(), tx)),
                ..Self::default()
            },
            rx,
        )
    }

    fn link_url(&self) -> Result<&reqwest::Url> {
        self.link
            .as_ref()
            .map(|(flow, _)| &flow.url)
            .ok_or("link_expired")
    }

    fn submit(&mut self, callback: String) -> Result<()> {
        let returned = callback.trim();
        let (flow, _) = self.link.as_ref().ok_or("link_expired")?;
        // Invalid input leaves the current link available for another paste.
        flow.code(returned).map_err(|_| "invalid_callback")?;
        let (flow, tx) = self.link.take().ok_or("link_expired")?;
        tx.send((flow, returned.to_owned()))
            .map_err(|_| "link_expired")
    }

    fn cancel(&mut self) {
        self.token.cancel();
        self.link = None;
    }
}

#[tauri::command]
pub fn open_login_link(d: State<Desktop>) -> Result<()> {
    let slot = d.login.lock().unwrap();
    let url = slot.as_ref().ok_or("link_expired")?.link_url()?;
    integrations::open_url(url.as_str()).map_err(|_| "open_browser_failed")
}

#[tauri::command]
pub fn submit_login_link(d: State<Desktop>, callback: String) -> Result<()> {
    d.login
        .lock()
        .unwrap()
        .as_mut()
        .ok_or("link_expired")?
        .submit(callback)
}

#[tauri::command]
pub fn cancel_login(d: State<Desktop>) {
    if let Some(login) = d.login.lock().unwrap().as_mut() {
        login.cancel()
    }
}
#[tauri::command]
pub async fn login(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    method: String,
    prompt: tauri::ipc::Channel<Value>,
) -> Result<Option<String>> {
    let (active, link) = if matches!(method.as_str(), "default" | "link") {
        let (active, rx) = Login::with_link();
        let url = active.link_url()?.to_string();
        (active, Some((url, rx)))
    } else {
        (Login::default(), None)
    };
    let token = active.token.clone();
    {
        let mut slot = d.login.lock().unwrap();
        if slot.is_some() || d.pending.lock().unwrap().is_some() {
            return Err("busy");
        }
        *slot = Some(active)
    }
    let flow = async {
        if method == "import" {
            let f = rfd::AsyncFileDialog::new()
                .add_filter("BPS OAuth", &["json"])
                .pick_file()
                .await
                .ok_or("cancelled")?;
            let path = f.path();
            if path
                .file_name()
                .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("auth.json"))
            {
                return Err("invalid_oauth");
            }
            return storage::read_json(path);
        }
        let show = |url: &str, code: Option<&str>| {
            prompt
                .send(json!({ "url": url, "code": code }))
                .map_err(|_| "prompt_failed")
        };
        if let Some((url, rx)) = link {
            show(&url, None)?;
            if method == "default" && integrations::open_url(&url).is_err() {
                let _ = app.emit_to("main", "notice", "open_browser_failed");
            }
            let (flow, callback) = rx.await.map_err(|_| "cancelled")?;
            let client = bridge::client(&d.store.lock().unwrap().secrets()?.proxy)?;
            return flow.finish(&client, &callback).await;
        }
        let proxy = d.store.lock().unwrap().secrets()?.proxy;
        let client = bridge::client(&proxy)?;
        match method.as_str() {
            "device" => auth::device(&client, |url, code| show(url, Some(code))).await,
            "browser" => browser(&app, &proxy, &client).await,
            _ => Err("invalid_oauth"),
        }
    };
    let result = tokio::select! {
        biased;
        _ = token.cancelled() => Err("cancelled"),
        r = tokio::time::timeout(Duration::from_secs(900),flow) => r.unwrap_or(Err("oauth_timeout"))
    };
    let mut slot = d.login.lock().unwrap();
    *slot = None;
    if token.is_cancelled() {
        return Err("cancelled");
    }
    let value = result?;
    let duplicate = d.store.lock().unwrap().duplicate(&value)?;
    if let Some(id) = &duplicate {
        *d.pending.lock().unwrap() = Some((value, id.clone()));
    } else {
        d.store.lock().unwrap().add(value, None)?;
        d.reload()?
    }
    Ok(duplicate)
}
#[tauri::command]
pub fn confirm_login(d: State<Desktop>, replace: bool) -> Result<()> {
    let (v, id) = d.pending.lock().unwrap().take().ok_or("cancelled")?;
    if replace {
        d.store.lock().unwrap().add(v, Some(&id))?;
        d.reload()?
    }
    Ok(())
}

#[cfg(test)]
mod link_tests {
    use super::*;
    fn callback(url: &reqwest::Url) -> String {
        let state = url.query_pairs().find(|(key, _)| key == "state").unwrap().1;
        format!("{}?code=synthetic&state={state}", auth::REDIRECT)
    }
    #[test]
    fn browser_link_is_bound_to_one_login_and_one_submission() {
        let (mut login, rx) = Login::with_link();
        let url = login.link_url().unwrap().clone();
        assert_eq!(url.host_str(), Some("auth.openai.com"));
        assert!(url
            .query_pairs()
            .any(|(k, v)| k == "code_challenge_method" && v == "S256"));
        assert!(!url.query_pairs().any(|(k, _)| k == "code_verifier"));
        let other = Browser::new();
        assert_ne!(url, other.url);
        assert_eq!(login.submit(callback(&other.url)), Err("invalid_callback"));
        let valid = callback(&url);
        assert_eq!(
            login.submit(format!("{valid}&code=two")),
            Err("invalid_callback")
        );
        assert_eq!(
            login.submit(format!("{valid}#secret")),
            Err("invalid_callback")
        );
        assert_eq!(login.submit(format!("  {valid}  ")), Ok(()));
        assert!(login.link_url().is_err());
        assert!(login.submit(valid).is_err());
        let (flow, returned) = rx.blocking_recv().unwrap();
        assert_eq!(flow.code(&returned).unwrap(), "synthetic");
    }
    #[test]
    fn cancelling_browser_link_prevents_exchange() {
        let (mut login, mut rx) = Login::with_link();
        let returned = callback(login.link_url().unwrap());
        login.cancel();
        assert!(login.link_url().is_err());
        assert!(login.submit(returned).is_err());
        assert!(matches!(
            rx.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Closed)
        ));
    }
}
