use super::{
    storage::{Store, IO},
    *,
};
use bridge::{
    scheduler::{Pool, Route},
    Bridge, Exchange, Model, Summary,
};
use serde::{Deserialize, Serialize};
use startup::Startup;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
mod logs;
mod refresh;
pub(crate) mod startup;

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
        let tx = self.db.unchecked_transaction().map_err(|_| IO)?;
        let inserted = tx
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
                    bridge::valid_usage(s.input),
                    bridge::valid_usage(s.output),
                    s.test,
                    s.cached_input
                        .filter(|&n| n >= 0
                            && bridge::valid_usage(s.input).is_some_and(|input| n <= input))
                ],
            )
            .map_err(|_| IO)?;
        if let (1, Some(detail)) = (inserted, &s.upstream_error) {
            tx.execute(
                "INSERT INTO request_errors(request_id,detail) VALUES(?,?)",
                [&s.id, detail],
            )
            .map_err(|_| IO)?;
        }
        if let (1, "ok", Some(detail)) = (inserted, s.outcome.as_str(), &s.success) {
            tx.execute(
                "INSERT INTO request_successes(request_id,request,response) VALUES(?,?,?)",
                [&s.id, &detail.request, &detail.response],
            )
            .map_err(|_| IO)?;
            // Match the log order even when an earlier request finishes late.
            tx.execute(
                "DELETE FROM request_successes WHERE request_id IN (
                    SELECT d.request_id FROM request_successes d
                    JOIN requests r ON r.id=d.request_id
                    ORDER BY r.at DESC, r.rowid DESC LIMIT -1 OFFSET 20
                )",
                [],
            )
            .map_err(|_| IO)?;
        }
        tx.commit().map_err(|_| IO)?;
        self.prune()
    }
    pub fn success_detail(&self, id: &str) -> Result<Exchange> {
        self.db
            .query_row(
                "SELECT request,response FROM request_successes WHERE request_id=?",
                [id],
                |r| {
                    Ok(Exchange {
                        request: r.get(0)?,
                        response: r.get(1)?,
                    })
                },
            )
            .map_err(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => "detail_expired",
                _ => IO,
            })
    }
    pub fn upstream_error(&self, id: &str) -> Result<String> {
        self.db
            .query_row(
                "SELECT detail FROM request_errors WHERE request_id=?",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| IO)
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
    logs: logs::Writer,
    pub pool: Pool,
    pub service: tokio::sync::Mutex<Service>,
    pub portable: bool,
    pub capture: bridge::TestCapture,
    pub testing: Mutex<playground::Tests>,
    draining: Mutex<Option<CancellationToken>>,
    pub login: Mutex<Option<accounts::Login>>,
    pub pending: Mutex<Option<(Value, String)>>,
}
impl Desktop {
    pub fn new(store: Store, portable: bool) -> Result<Self> {
        Self::with_prune_interval(store, portable, Duration::from_secs(60))
    }
    fn with_prune_interval(store: Store, portable: bool, interval: Duration) -> Result<Self> {
        store.prune()?;
        store.upgrade_default_models()?;
        let store = Arc::new(Mutex::new(store));
        let d = Self {
            logs: logs::Writer::start(&store, interval)?,
            store,
            pool: Pool::default(),
            service: Default::default(),
            portable,
            capture: Default::default(),
            testing: Default::default(),
            draining: Mutex::new(None),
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
        store.snapshot(publish)?;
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
        let logs = self.logs.clone();
        let events = app.clone();
        let b = Bridge {
            client: bridge::client(&secrets.proxy)?,
            key: secrets.key,
            endpoint: "https://bps.openai.com/basispoints/api/responses".into(),
            pool: self.pool.clone(),
            limit: cfg.limit,
            models: cfg.models,
            cancel: cancel.clone(),
            capture: self.capture.clone(),
            report: Arc::new(move |row| logs.record(row, events.clone())),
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
    fn abort_drain(&self) {
        if let Some(token) = self.draining.lock().unwrap().as_ref() {
            token.cancel();
        }
    }
    pub async fn stop(&self, force: bool) -> Result<()> {
        // A second caller must be able to interrupt a drain before taking the service lock.
        if force {
            self.abort_drain();
        }
        let mut service = self.service.lock().await;
        if let Some(server) = service.server.take() {
            *self.draining.lock().unwrap() = Some(server.cancel.clone());
            server.stop.cancel();
            if force {
                server.cancel.cancel();
            }
            let mut task = server.task;
            // Live streams have their own idle timeout. Limit stalled HTTP
            // connections only after the last lease drains or on force.
            loop {
                if tokio::time::timeout(Duration::from_secs(3), &mut task)
                    .await
                    .is_ok()
                {
                    break;
                }
                if server.cancel.is_cancelled() || self.pool.active() == 0 {
                    server.cancel.cancel();
                    task.abort();
                    let _ = task.await;
                    break;
                }
            }
            server.cancel.cancel();
            *self.draining.lock().unwrap() = None;
            // Let an in-flight exchange persist its rotated token before exit.
            if let Some(renewal) = server.renewal {
                let _ = renewal.await;
            }
        }
        let rotations = self.store.lock().unwrap().flush_rotations();
        let logs = self.logs.flush().await;
        rotations.and(logs)
    }
}

#[tauri::command]
pub async fn get_status(app: tauri::AppHandle, d: State<'_, Desktop>) -> Result<Value> {
    let running = d.service.lock().await.running();
    let store = d.store.lock().unwrap();
    let secrets = store.secrets()?;
    let accounts = store.snapshot(|routes| d.pool.replace(routes))?;
    let startup = Startup::read(d.portable).ok();
    Ok(json!({
        "running": running,
        "active": d.pool.active(),
        "status": d.pool.status(),
        "config": store.config()?,
        "accounts": accounts,
        "portable": d.portable,
        "key": !secrets.key.is_empty(),
        "proxy": !secrets.proxy.is_empty(),
        "defaultProxy": secrets.proxy == storage::DEFAULT_PROXY,
        "autostart": startup.as_ref().is_some_and(Startup::enabled),
        "otherAutostart":startup.as_ref().and_then(Startup::other_command),
        "settingsRecoveryPending":store.settings_recovery_pending(),
        "machineAutostart":startup.is_some_and(|v|v.machine_registered),
        "cc": integrations::detected(),
        "mode": store.get("mode")?.unwrap_or_else(||"direct".into()),
        "sent": store.get("sent")?,
        "backup": integrations::has_backup(&store)?,
        "version": app.package_info().version.to_string(),
        "dir": store.dir
    }))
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
pub fn drain_status(d: State<Desktop>, abort: bool) -> bool {
    if abort {
        d.abort_drain();
    }
    d.draining
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|token| !token.is_cancelled())
}

#[tauri::command]
pub fn remove_other_startup(d: State<Desktop>, expected: String) -> Result<()> {
    let _store = d.store.lock().unwrap();
    Startup::read(d.portable)?.remove_other(&expected)
}

#[tauri::command]
pub async fn save_models(d: State<'_, Desktop>, models: Vec<Model>) -> Result<()> {
    let service = d.service.lock().await;
    if service.running() {
        return Err("stop_first");
    }
    let store = d.store.lock().unwrap();
    let mut current = store.config()?;
    current.models = models;
    current.validate()?;
    store.set("config", &serde_json::to_string(&current).map_err(|_| IO)?)
}

#[derive(Deserialize)]
pub struct GeneralSettings {
    port: u16,
    limit: usize,
    language: String,
}

#[tauri::command]
pub async fn save(
    d: State<'_, Desktop>,
    config: GeneralSettings,
    key: Option<String>,
    proxy: Option<String>,
    autostart: Option<bool>,
) -> Result<()> {
    let service = d.service.lock().await;
    if service.running() {
        return Err("stop_first");
    }
    let store = d.store.lock().unwrap();
    let config = Config {
        port: config.port,
        limit: config.limit,
        language: config.language,
        ..store.config()?
    };
    config.validate()?;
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
    let config = serde_json::to_string(&config).map_err(|_| IO)?;
    store.save_settings(
        &secrets,
        &config,
        |id| match autostart {
            Some(enabled) => Startup::read(d.portable)?.apply(enabled, id),
            None => Ok(()),
        },
        startup::finish,
    )
}
#[tauri::command]
pub async fn success_detail(d: State<'_, Desktop>, id: String) -> Result<Exchange> {
    let store = d.store.lock().unwrap();
    store.prune()?;
    store.success_detail(&id)
}
#[tauri::command]
pub async fn upstream_error(d: State<'_, Desktop>, id: String) -> Result<String> {
    let store = d.store.lock().unwrap();
    store.prune()?;
    store.upstream_error(&id)
}
#[tauri::command]
pub async fn clear_logs(d: State<'_, Desktop>) -> Result<()> {
    d.logs.clear().await
}
#[tauri::command]
pub fn cancel_test(d: State<Desktop>, attempt: String) {
    d.testing.lock().unwrap().cancel(attempt)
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
    async fn clearing_logs_keeps_only_later_reports() {
        let dir = tempfile::tempdir().unwrap();
        let d = Desktop::new(Store::open(dir.path().into()).unwrap(), true).unwrap();
        let record = |id: &str| {
            d.logs.record(
                Summary {
                    id: id.into(),
                    at: chrono::Utc::now().timestamp_millis(),
                    ..Default::default()
                },
                None,
            )
        };
        record("before");
        d.logs.clear().await.unwrap();
        record("after");
        d.logs.flush().await.unwrap();
        let rows = d
            .store
            .lock()
            .unwrap()
            .metrics(&Default::default())
            .unwrap()
            .rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "after");
    }
    #[tokio::test]
    async fn idle_log_writer_prunes_without_requests_or_queries() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let d = Desktop::with_prune_interval(store, true, Duration::from_millis(50)).unwrap();
        {
            let store = d.store.lock().unwrap();
            store
                .record(&Summary {
                    id: "old".into(),
                    at: chrono::Utc::now().timestamp_millis(),
                    upstream_error: Some("old".into()),
                    ..Default::default()
                })
                .unwrap();
            store.db.execute("UPDATE requests SET at=0", []).unwrap();
        }
        tokio::time::timeout(Duration::from_secs(2), async {
            while d.store.lock().unwrap().upstream_error("old").is_ok() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }
    #[tokio::test]
    async fn reporting_does_not_wait_for_a_locked_store_and_stop_flushes() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cfg = Config {
            port,
            ..Default::default()
        };
        store
            .set("config", &serde_json::to_string(&cfg).unwrap())
            .unwrap();
        let d = Desktop::new(store, true).unwrap();
        drop(listener);
        d.start_with(true, None).await.unwrap();
        let store = d.store.clone();
        let (held, locked) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let holder = tokio::task::spawn_blocking(move || {
            let _lock = store.lock().unwrap();
            held.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        locked.await.unwrap();
        let response = tokio::time::timeout(
            Duration::from_secs(2),
            bridge::client("")
                .unwrap()
                .post(format!("http://127.0.0.1:{port}/v1/responses"))
                .json(&json!({"input":"test"}))
                .send(),
        )
        .await;
        release.send(()).unwrap();
        holder.await.unwrap();
        d.stop(true).await.unwrap();
        assert_eq!(response.unwrap().unwrap().status(), 503);
        assert_eq!(
            d.store
                .lock()
                .unwrap()
                .metrics(&Default::default())
                .unwrap()
                .rows
                .len(),
            1
        );
    }
    #[tokio::test(start_paused = true)]
    async fn graceful_stop_waits_for_active_requests_past_three_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        store.add(json!({"access_token":"active"}), None).unwrap();
        let d = Desktop::new(store, true).unwrap();
        let lease = d.pool.reserve(None, &[], 1).unwrap();
        let cancel = CancellationToken::new();
        let signal = cancel.clone();
        d.service.lock().await.server = Some(Server {
            stop: Default::default(),
            cancel: cancel.clone(),
            renewal: None,
            task: tauri::async_runtime::spawn(async move {
                signal.cancelled().await;
                Ok(())
            }),
        });
        let check = async {
            tokio::time::sleep(Duration::from_secs(181)).await;
            assert!(!cancel.is_cancelled());
            drop(lease);
        };
        let (result, ()) = tokio::join!(d.stop(false), check);
        result.unwrap();
    }
    #[tokio::test]
    async fn force_can_interrupt_a_graceful_drain() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        store.add(json!({"access_token":"active"}), None).unwrap();
        let d = Desktop::new(store, true).unwrap();
        let _lease = d.pool.reserve(None, &[], 1).unwrap();
        let cancel = CancellationToken::new();
        let signal = cancel.clone();
        let stopping = CancellationToken::new();
        d.service.lock().await.server = Some(Server {
            stop: stopping.clone(),
            cancel,
            renewal: None,
            task: tauri::async_runtime::spawn(async move {
                signal.cancelled().await;
                Ok(())
            }),
        });
        let forced = async {
            stopping.cancelled().await;
            d.stop(true).await
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::try_join!(d.stop(false), forced)
        })
        .await
        .unwrap()
        .unwrap();
        assert!(d.draining.lock().unwrap().is_none());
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
