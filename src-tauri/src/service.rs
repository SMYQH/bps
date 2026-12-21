use super::{
    storage::{Store, IO},
    *,
};
use bridge::{
    scheduler::{Pool, Route},
    Bridge, Model, Summary,
};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri_plugin_autostart::ManagerExt;
use tokio_util::sync::CancellationToken;
mod refresh;

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub port: u16,
    pub limit: usize,
    pub language: String,
    pub models: Vec<Model>,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            port: 8790,
            limit: 4,
            language: "system".into(),
            models: ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6-luna"]
                .map(|id| Model {
                    id: id.into(),
                    effort: "medium".into(),
                    accounts: vec![],
                })
                .to_vec(),
        }
    }
}
impl Config {
    fn validate(&self) -> Result<()> {
        if self.port == 0
            || !(1..=128).contains(&self.limit)
            || !matches!(self.language.as_str(), "system" | "en" | "zh")
            || self.models.is_empty()
        {
            return Err("invalid_settings");
        }
        let mut ids = std::collections::HashSet::new();
        for m in &self.models {
            if !ids.insert(&m.id)
                || m.id.is_empty()
                || m.id.len() > 120
                || !m
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
                || !matches!(
                    m.effort.as_str(),
                    "low" | "medium" | "high" | "xhigh" | "max"
                )
            {
                return Err("invalid_model");
            }
        }
        Ok(())
    }
}
impl Store {
    fn upgrade_default_models(&self) -> Result<()> {
        if self.get("luna_defaults")?.is_some() {
            return Ok(());
        }
        let mut cfg = self.config()?;
        if cfg
            .models
            .iter()
            .map(|m| m.id.as_str())
            .eq(["gpt-6.2-sol", "gpt-6.2-astra"])
            && cfg
                .models
                .iter()
                .all(|m| m.effort == "medium" && m.accounts.is_empty())
        {
            cfg.models = Config::default().models;
            self.set("config", &serde_json::to_string(&cfg).map_err(|_| IO)?)?;
        }
        self.set("luna_defaults", "1")
    }

    pub fn config(&self) -> Result<Config> {
        let cfg: Config = self
            .get("config")?
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|_| IO)?
            .unwrap_or_default();
        cfg.validate()?;
        Ok(cfg)
    }
    pub fn record(&self, s: &Summary) -> Result<()> {
        self.db
            .execute(
                "INSERT OR IGNORE INTO requests
                 (id,at,account,model,outcome,ms,first_ms,input,output,test,cached_input)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                rusqlite::params![
                    s.id,
                    s.at,
                    s.account,
                    s.model,
                    s.outcome,
                    s.ms,
                    s.first_ms,
                    s.input,
                    s.output,
                    s.test,
                    s.cached_input
                ],
            )
            .map_err(|_| IO)?;
        self.prune()
    }
    pub fn prune(&self) -> Result<()> {
        self.db
            .execute(
                "DELETE FROM requests WHERE at<?",
                [chrono::Utc::now().timestamp_millis() - 604800000],
            )
            .map_err(|_| IO)?;
        Ok(())
    }
}
pub struct Server {
    stop: CancellationToken,
    cancel: CancellationToken,
    task: tauri::async_runtime::JoinHandle<std::io::Result<()>>,
    renewal: Option<tauri::async_runtime::JoinHandle<()>>,
}
#[derive(Default)]
pub struct Service {
    server: Option<Server>,
}
impl Service {
    pub fn running(&self) -> bool {
        self.server.is_some()
    }
}
pub struct Desktop {
    pub store: Arc<Mutex<Store>>,
    pub pool: Pool,
    pub service: tokio::sync::Mutex<Service>,
    pub portable: bool,
    pub test_id: String,
    pub testing: Mutex<Option<CancellationToken>>,
    pub login: Mutex<Option<accounts::Login>>,
    pub pending: Mutex<Option<(Value, String)>>,
}
impl Desktop {
    pub fn new(store: Store, portable: bool) -> Result<Self> {
        store.prune()?;
        store.upgrade_default_models()?;
        let d = Self {
            store: Arc::new(Mutex::new(store)),
            pool: Pool::default(),
            service: Default::default(),
            portable,
            test_id: bridge::random_id(),
            testing: Mutex::new(None),
            login: Mutex::new(None),
            pending: Mutex::new(None),
        };
        d.reload()?;
        Ok(d)
    }
    pub fn reload(&self) -> Result<()> {
        self.reload_with(|routes| self.pool.replace(routes))
    }
    fn reload_with(&self, publish: impl FnOnce(Vec<Route>)) -> Result<()> {
        // Serialize the snapshot and publication so an older reload cannot restore a removed grant.
        let store = self.store.lock().unwrap();
        publish(store.routes()?);
        Ok(())
    }
    pub async fn start(&self, app: tauri::AppHandle, consent: bool) -> Result<()> {
        self.start_with(consent, Some(app)).await
    }
    async fn start_with(&self, consent: bool, app: Option<tauri::AppHandle>) -> Result<()> {
        let mut service = self.service.lock().await;
        if service.running() {
            return Ok(());
        }
        let (cfg, secrets) = {
            let store = self.store.lock().unwrap();
            let secrets = store.secrets()?;
            if secrets.key.is_empty() && store.get("unlocked")?.is_none() {
                if !consent {
                    return Err("confirm_local");
                }
                store.set("unlocked", "yes")?;
            }
            (store.config()?, secrets)
        };
        self.reload()?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", cfg.port))
            .await
            .map_err(|_| "port_busy")?;
        let cancel = CancellationToken::new();
        let stop = CancellationToken::new();
        let signal = stop.clone();
        let logs = self.store.clone();
        let events = app.clone();
        let b = Bridge {
            client: bridge::client(&secrets.proxy)?,
            key: secrets.key,
            endpoint: "https://bps.openai.com/basispoints/api/responses".into(),
            pool: self.pool.clone(),
            limit: cfg.limit,
            models: cfg.models,
            cancel: cancel.clone(),
            test_id: self.test_id.clone(),
            report: Arc::new(move |row| {
                let saved = logs.lock().unwrap().record(&row);
                if let Some(app) = &events {
                    if let Err(error) = saved {
                        let _ = app.emit_to("main", "notice", error);
                    }
                    let _ = app.emit_to("main", "request-finished", ());
                }
            }),
        };
        // Headless tests control exchanges explicitly so temporary stores never consume a live RT.
        let renewal = app.map(|app| {
            let store = self.store.clone();
            let pool = self.pool.clone();
            let client = b.client.clone();
            let stop = stop.clone();
            tauri::async_runtime::spawn(async move {
                refresh::run(
                    store,
                    pool,
                    stop,
                    async move |v| bridge::auth::refresh(&client, v).await,
                    move |error| {
                        let _ = app.emit_to("main", "notice", error);
                    },
                )
                .await
            })
        });
        let task = tauri::async_runtime::spawn(async move {
            axum::serve(listener, b.router())
                .with_graceful_shutdown(signal.cancelled_owned())
                .await
        });
        service.server = Some(Server {
            stop,
            cancel,
            task,
            renewal,
        });
        Ok(())
    }
    pub async fn stop(&self, force: bool) -> Result<()> {
        let mut service = self.service.lock().await;
        if let Some(server) = service.server.take() {
            server.stop.cancel();
            if force {
                server.cancel.cancel();
            }
            let mut task = server.task;
            let grace = if force || self.pool.active() == 0 {
                3
            } else {
                180
            };
            if tokio::time::timeout(Duration::from_secs(grace), &mut task)
                .await
                .is_err()
            {
                server.cancel.cancel();
                task.abort();
                let _ = task.await;
            }
            server.cancel.cancel();
            // Let an in-flight exchange persist its rotated token before exit.
            if let Some(renewal) = server.renewal {
                let _ = renewal.await;
            }
        }
        Ok(())
    }
}

#[tauri::command]
pub async fn get_status(app: tauri::AppHandle, d: State<'_, Desktop>) -> Result<Value> {
    let running = d.service.lock().await.running();
    let store = d.store.lock().unwrap();
    let secrets = store.secrets()?;
    Ok(
        json!({"running":running,"active":d.pool.active(),"status":d.pool.status(),"config":store.config()?,"accounts":store.accounts()?,"portable":d.portable,"key":!secrets.key.is_empty(),"proxy":!secrets.proxy.is_empty(),"defaultProxy":secrets.proxy==storage::DEFAULT_PROXY,"autostart":app.autolaunch().is_enabled().unwrap_or(false),"cc":integrations::detected(),"mode":store.get("mode")?.unwrap_or_else(||"direct".into()),"sent":store.get("sent")?,"backup":integrations::has_backup(&store)?,"version":app.package_info().version.to_string(),"dir":store.dir}),
    )
}
#[tauri::command]
pub async fn start_bridge(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    consent: bool,
) -> Result<()> {
    d.start(app, consent).await
}
#[tauri::command]
pub async fn stop_bridge(d: State<'_, Desktop>, force: bool) -> Result<()> {
    d.stop(force).await
}
#[tauri::command]
pub async fn save(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    config: Config,
    key: Option<String>,
    proxy: Option<String>,
    autostart: bool,
) -> Result<()> {
    let service = d.service.lock().await;
    if service.running() {
        return Err("stop_first");
    }
    config.validate()?;
    let store = d.store.lock().unwrap();
    let mut secrets = store.secrets()?;
    if let Some(key) = key {
        if key.len() > 512 || !key.bytes().all(|c| c.is_ascii_graphic()) {
            return Err("invalid_key");
        }
        secrets.key = key;
    }
    if let Some(proxy) = proxy {
        bridge::client(&proxy)?;
        secrets.proxy = proxy;
    }
    let auto = app.autolaunch();
    if auto.is_enabled().map_err(|_| "autostart")? != autostart {
        (if autostart {
            auto.enable()
        } else {
            auto.disable()
        })
        .map_err(|_| "autostart")?;
    }
    store.save_secrets(&secrets)?;
    store.set("config", &serde_json::to_string(&config).map_err(|_| IO)?)
}
#[tauri::command]
pub fn clear_logs(d: State<Desktop>) -> Result<()> {
    d.store
        .lock()
        .unwrap()
        .db
        .execute("DELETE FROM requests", [])
        .map_err(|_| IO)?;
    Ok(())
}
#[tauri::command]
pub fn cancel_test(d: State<Desktop>) {
    if let Some(t) = d.testing.lock().unwrap().as_ref() {
        t.cancel()
    }
}
#[tauri::command]
pub async fn playground(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    model: String,
    prompt: String,
) -> Result<()> {
    if !d.service.lock().await.running() {
        return Err("start_first");
    }
    let token = CancellationToken::new();
    {
        let mut slot = d.testing.lock().unwrap();
        if slot.is_some() {
            return Err("busy");
        }
        *slot = Some(token.clone());
    }
    let run = async {
        let (port, key) = {
            let s = d.store.lock().unwrap();
            (s.config()?.port, s.secrets()?.key)
        };
        let mut r = bridge::client("")?
            .post(format!("http://127.0.0.1:{port}/v1/responses"))
            .header("x-smarter-test", &d.test_id);
        if !key.is_empty() {
            r = r.bearer_auth(key)
        }
        let mut res = r
            .json(&json!({"model":model,"input":prompt,"stream":true}))
            .send()
            .await
            .map_err(|_| "test_failed")?;
        if !res.status().is_success() {
            return Err("test_failed");
        }
        let mut pending = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| "test_failed")? {
            pending.extend_from_slice(&chunk);
            while let Some(end) = pending.iter().position(|x| *x == b'\n') {
                let line: Vec<_> = pending.drain(..=end).collect();
                if let Some(raw) = line.strip_prefix(b"data: ") {
                    let v: Value = serde_json::from_slice(raw).map_err(|_| "test_failed")?;
                    if v["type"] == "response.output_text.delta" {
                        let _ = app.emit_to("main", "delta", &v["delta"]);
                    }
                    if v["type"] == "response.completed" {
                        return Ok(());
                    }
                }
            }
        }
        Err("test_failed")
    };
    let result = tokio::select! {_=token.cancelled()=>Ok(()),r=run=>r};
    *d.testing.lock().unwrap() = None;
    result
}

#[cfg(test)]
mod live_tests;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_edits_cannot_overtake_route_publication() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        let id = store.add(json!({"access_token":"active"}), None).unwrap();
        let d = Desktop::new(store, true).unwrap();
        d.reload_with(|routes| {
            assert!(matches!(
                d.store.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
            d.pool.replace(routes);
        })
        .unwrap();
        d.store.lock().unwrap().remove(&id).unwrap();
        d.reload().unwrap();
        assert!(d.pool.status().is_empty());
    }
    #[tokio::test]
    async fn starting_after_oauth_deletion_excludes_the_grant() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        let id = store.add(json!({"access_token":"old"}), None).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = Config {
            port: listener.local_addr().unwrap().port(),
            ..Config::default()
        };
        store
            .set("config", &serde_json::to_string(&cfg).unwrap())
            .unwrap();
        let d = Desktop::new(store, true).unwrap();
        std::fs::remove_file(dir.path().join("accounts").join(format!("{id}.json"))).unwrap();
        drop(listener);
        d.start_with(true, None).await.unwrap();
        let available = d.pool.status();
        d.stop(true).await.unwrap();
        assert!(available.is_empty());
    }
    #[tokio::test]
    async fn stalled_shutdown_without_leases_is_bounded() {
        use tokio::time::{timeout, Duration};
        let dir = tempfile::tempdir().unwrap();
        let d = Desktop::new(storage::Store::open(dir.path().into()).unwrap(), true).unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let signal = cancel.clone();
        d.service.lock().await.server = Some(Server {
            stop: Default::default(),
            cancel,
            renewal: None,
            task: tauri::async_runtime::spawn(async move {
                signal.cancelled().await;
                Ok(())
            }),
        });
        timeout(Duration::from_secs(5), d.stop(false))
            .await
            .unwrap()
            .unwrap();
        assert!(!d.service.lock().await.running());
    }
}
