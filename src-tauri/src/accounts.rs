use super::*;
use bridge::auth::{self, Browser};
use std::{sync::Mutex, time::Duration};
use tauri::{WebviewUrl, WebviewWindowBuilder};
use tokio_util::sync::CancellationToken;

#[tauri::command]
pub fn edit_account(
    d: State<Desktop>,
    id: String,
    label: String,
    enabled: bool,
    weight: i32,
) -> Result<()> {
    d.store.lock().unwrap().edit(&id, &label, enabled, weight)?;
    d.reload()
}
#[tauri::command]
pub fn remove_account(d: State<Desktop>, id: String) -> Result<()> {
    d.store.lock().unwrap().remove(&id)?;
    d.reload()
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
#[tauri::command]
pub fn cancel_login(d: State<Desktop>) {
    if let Some(t) = d.login.lock().unwrap().as_ref() {
        t.cancel()
    }
}
#[tauri::command]
pub async fn login(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    method: String,
) -> Result<Option<String>> {
    let token = CancellationToken::new();
    {
        let mut slot = d.login.lock().unwrap();
        if slot.is_some() || d.pending.lock().unwrap().is_some() {
            return Err("busy");
        }
        *slot = Some(token.clone())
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
        let proxy = d.store.lock().unwrap().secrets()?.proxy;
        let client = bridge::client(&proxy)?;
        match method.as_str() {
            "device" => {
                auth::device(&client, |code| {
                    let _ = app.emit_to("main", "device-code", code);
                })
                .await
            }
            "browser" => browser(&app, &proxy, &client).await,
            _ => Err("invalid_oauth"),
        }
    };
    let result = tokio::select! {_=token.cancelled()=>Err("cancelled"),r=tokio::time::timeout(Duration::from_secs(900),flow)=>r.unwrap_or(Err("oauth_timeout"))};
    let mut slot = d.login.lock().unwrap();
    *slot = None;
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
