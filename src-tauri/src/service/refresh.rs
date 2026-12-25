use super::*;
use chrono::Utc;
use storage::{read_json, refresh_key};

impl storage::Account {
    fn due(&self) -> bool {
        self.enabled
            && !self.duplicate
            && self.refresh == "auto"
            && self
                .auth
                .as_ref()
                .and_then(|a| a.refresh_at)
                .is_some_and(|at| at <= Utc::now().timestamp())
    }
}

impl Store {
    pub(super) fn snapshot(
        &self,
        publish: impl FnOnce(Vec<Route>),
    ) -> Result<Vec<storage::Account>> {
        let rows = self.accounts()?;
        publish(
            rows.iter()
                .filter(|a| a.enabled && !a.duplicate)
                .filter_map(|a| {
                    Some(Route {
                        id: a.id.clone(),
                        weight: a.weight,
                        expires: a.expires,
                        token: a.auth.as_ref()?.token.clone(),
                        identity: a.auth.as_ref()?.identity.clone(),
                        refresh_key: a.refresh_key.clone(),
                    })
                })
                .collect(),
        );
        Ok(rows)
    }

    fn claim_refresh(&self, id: &str) -> Result<Option<Value>> {
        let Some(account) = self
            .accounts_for_grant()?
            .into_iter()
            .find(|a| a.id == id && a.due())
        else {
            return Ok(None);
        };
        let grant = read_json(&self.file(id)?)?;
        let key = refresh_key(&grant);
        if account.refresh_key.as_ref() != Some(&key) {
            return Err("stale");
        }
        // Record only a fingerprint. A lost response can mean the RT was already consumed.
        self.set(&key, "pending")?;
        Ok(Some(grant))
    }
}

pub(super) async fn renew(
    store: &Mutex<Store>,
    pool: &Pool,
    id: &str,
    exchange: impl AsyncFnOnce(&Value) -> Result<Value>,
) -> Result<()> {
    let Some(old) = store.lock().unwrap().claim_refresh(id)? else {
        return Ok(());
    };
    let result = exchange(&old).await;
    let store = store.lock().unwrap();
    let key = refresh_key(&old);
    match result {
        Ok(next) => {
            if let Err(error) = store.save_refresh(id, &old, &next) {
                // Never replay an exchange whose result could not be published.
                store.set(&key, "failed")?;
                return Err(error);
            }
            store.snapshot(|routes| pool.replace(routes))?;
            Ok(())
        }
        Err(error) => {
            if error == "oauth_network" {
                store
                    .db
                    .execute("DELETE FROM settings WHERE key=?", [key])
                    .map_err(|_| IO)?;
            } else {
                store.set(&key, "failed")?;
            }
            Err(error)
        }
    }
}

pub(super) async fn run(
    store: Arc<Mutex<Store>>,
    pool: Pool,
    stop: CancellationToken,
    exchange: impl AsyncFn(&Value) -> Result<Value>,
    notify: impl Fn(&'static str),
) {
    while !stop.is_cancelled() {
        let accounts = store
            .lock()
            .unwrap()
            .snapshot(|routes| pool.replace(routes));
        match accounts {
            Ok(rows) => {
                for row in rows.into_iter().filter(storage::Account::due) {
                    if stop.is_cancelled() {
                        return;
                    }
                    if let Err(error) = renew(&store, &pool, &row.id, &exchange).await {
                        notify(error);
                    }
                }
            }
            Err(error) => notify(error),
        }
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = tokio::time::sleep(Duration::from_secs(30)) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(token: &str) -> Value {
        json!({"access_token":token, "refresh_token":format!("rt-{token}"),
            "account_id":"one", "client_id":"app_fnr0pYvVwwFDocDumLG3H2Bp","expires_at":1})
    }
    fn fixture() -> (tempfile::TempDir, Desktop, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().into()).unwrap();
        let id = store.add(grant("old"), None).unwrap();
        (dir, Desktop::new(store, true).unwrap(), id)
    }

    #[tokio::test]
    async fn worker_withdraws_deleted_grants_without_a_renewal() {
        let (dir, d, id) = fixture();
        std::fs::remove_file(dir.path().join("accounts").join(format!("{id}.json"))).unwrap();
        let stop = CancellationToken::new();
        let worker = run(
            d.store.clone(),
            d.pool.clone(),
            stop.clone(),
            async |_| panic!("refresh"),
            |e| panic!("{e}"),
        );
        tokio::join!(worker, async {
            tokio::task::yield_now().await;
            stop.cancel()
        });
        assert!(d.pool.status().is_empty());
    }

    #[tokio::test]
    async fn copied_grant_pauses_rotation_until_conflict_is_removed() {
        let (_dir, d, id) = fixture();
        let copy = {
            let mut store = d.store.lock().unwrap();
            let other = store.add(json!({"access_token":"other"}), None).unwrap();
            std::fs::copy(store.file(&id).unwrap(), store.file(&other).unwrap()).unwrap();
            other
        };
        renew(&d.store, &d.pool, &id, async |_| {
            panic!("consumed duplicate grant")
        })
        .await
        .unwrap();
        {
            let mut store = d.store.lock().unwrap();
            assert_eq!(store.accounts().unwrap()[0].refresh, "conflict");
            assert_eq!(store.get(&refresh_key(&grant("old"))).unwrap(), None);
            store.remove(&copy).unwrap();
        }
        let mut next = grant("rotated");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        renew(&d.store, &d.pool, &id, async |_| Ok(next.clone()))
            .await
            .unwrap();
        assert_eq!(d.pool.reserve(None, &[], 1).unwrap().token, "rotated");
    }

    #[test]
    fn locked_grant_blocks_import_and_refresh_claim() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, d, id) = fixture();
        let mut store = d.store.lock().unwrap();
        let grant = json!({"access_token":"second"});
        let other = store.add(grant.clone(), None).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(store.file(&other).unwrap())
            .unwrap();
        assert_eq!(store.duplicate(&grant), Err(IO));
        assert_eq!(store.claim_refresh(&id), Err(IO));
        assert_eq!(store.accounts().unwrap().len(), 2);
        drop(lock);
        assert_eq!(store.duplicate(&grant), Ok(Some(other)));
        assert!(store.claim_refresh(&id).unwrap().is_some());
    }
    #[tokio::test]
    async fn different_access_tokens_cannot_spend_the_same_refresh_token() {
        let (_dir, d, id) = fixture();
        let mut alias = grant("old");
        alias["access_token"] = json!("second");
        alias["account_id"] = json!("two");
        let other = {
            let mut store = d.store.lock().unwrap();
            assert_eq!(store.add(alias.clone(), None), Err("duplicate"));
            let other = store.add(json!({"access_token":"second"}), None).unwrap();
            std::fs::write(store.file(&other).unwrap(), alias.to_string()).unwrap();
            other
        };
        for account in [&id, &other] {
            renew(&d.store, &d.pool, account, async |_| panic!("shared grant"))
                .await
                .unwrap();
        }
        let store = d.store.lock().unwrap();
        assert!(store
            .accounts()
            .unwrap()
            .iter()
            .all(|a| a.refresh == "conflict"));
        assert_eq!(store.get(&refresh_key(&alias)).unwrap(), None);
    }

    #[tokio::test]
    async fn worker_publishes_rotated_grant_and_keeps_account_settings_after_restart() {
        let (dir, d, id) = fixture();
        d.store.lock().unwrap().edit(&id, "Work", true, 7).unwrap();
        let stop = CancellationToken::new();
        let mut next = grant("new");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        let work = run(
            d.store.clone(),
            d.pool.clone(),
            stop.clone(),
            async |old| {
                assert_eq!(old["refresh_token"], "rt-old");
                assert_eq!(
                    d.store.lock().unwrap().accounts().unwrap()[0].refresh,
                    "pending"
                );
                stop.cancel();
                Ok(next.clone())
            },
            |e| panic!("{e}"),
        );
        tokio::time::timeout(Duration::from_secs(2), work)
            .await
            .unwrap();
        assert_eq!(d.pool.reserve(None, &[], 1).unwrap().token, "new");
        drop(d);
        let store = Store::open(dir.path().into()).unwrap();
        assert_eq!(read_json(&store.file(&id).unwrap()).unwrap(), next);
        let row = store.accounts().unwrap().remove(0);
        assert_eq!(
            (row.label.as_str(), row.weight, row.refresh),
            ("Work", 7, "auto")
        );
    }

    #[tokio::test]
    async fn disabled_or_failed_grants_never_replay_and_connect_failures_can_recover() {
        let (dir, d, id) = fixture();
        d.store.lock().unwrap().edit(&id, "Work", false, 1).unwrap();
        renew(&d.store, &d.pool, &id, async |_| panic!("disabled"))
            .await
            .unwrap();
        d.store.lock().unwrap().edit(&id, "Work", true, 1).unwrap();
        for error in ["oauth_network", "oauth_rejected"] {
            assert_eq!(
                renew(&d.store, &d.pool, &id, async |_| Err(error)).await,
                Err(error)
            );
        }
        drop(d);
        let d = Desktop::new(Store::open(dir.path().into()).unwrap(), true).unwrap();
        renew(&d.store, &d.pool, &id, async |_| panic!("replayed"))
            .await
            .unwrap();
        let store = d.store.lock().unwrap();
        assert_eq!(store.accounts().unwrap()[0].refresh, "failed");
        assert_eq!(read_json(&store.file(&id).unwrap()).unwrap(), grant("old"));
    }

    #[tokio::test]
    async fn renewal_can_keep_its_pending_refresh_token() {
        let (_dir, d, id) = fixture();
        let mut next = grant("old");
        next["access_token"] = json!("new");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        renew(&d.store, &d.pool, &id, async |_| Ok(next.clone()))
            .await
            .unwrap();
        assert_eq!(d.pool.reserve(None, &[], 1).unwrap().token, "new");
        assert_eq!(
            d.store.lock().unwrap().accounts().unwrap()[0].refresh,
            "auto"
        );
    }

    #[tokio::test]
    async fn rotation_recovers_after_lock_without_repeating_exchange() {
        use std::os::windows::fs::OpenOptionsExt;
        for lock_target in [false, true] {
            let (dir, d, id) = fixture();
            let other = d
                .store
                .lock()
                .unwrap()
                .add(json!({"access_token":"other"}), None)
                .unwrap();
            let file = d
                .store
                .lock()
                .unwrap()
                .file(if lock_target { &id } else { &other })
                .unwrap();
            let mut lock = None;
            let mut next = grant("rotated");
            next["expires_at"] = json!(Utc::now().timestamp() + 3600);
            let export_dir = tempfile::tempdir().unwrap();
            let dest = export_dir.path().join("oauth.json");
            let _ = renew(&d.store, &d.pool, &id, async |_| {
                assert!(d.store.lock().unwrap().export_account(&id, &dest).is_err());
                assert!(!dest.exists());
                lock = Some(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .share_mode(0)
                        .open(file)
                        .unwrap(),
                );
                Ok(next.clone())
            })
            .await;
            assert!(d.store.lock().unwrap().export_account(&id, &dest).is_err());
            assert!(!dest.exists());
            drop(d);
            drop(lock);
            let store = Store::open(dir.path().into()).unwrap();
            let d = Desktop::new(store, true).unwrap();
            renew(&d.store, &d.pool, &id, async |_| panic!("replayed"))
                .await
                .unwrap();
            let store = d.store.lock().unwrap();
            assert_eq!(read_json(&store.file(&id).unwrap()).unwrap(), next);
            store.export_account(&id, &dest).unwrap();
            assert_eq!(read_json(&dest).unwrap(), next);
            assert_eq!(store.accounts().unwrap()[0].refresh, "auto");
            assert_eq!(
                store.get(&refresh_key(&grant("old"))).unwrap().as_deref(),
                Some("rotated")
            );
        }
    }
    #[tokio::test]
    async fn rotation_survives_database_lock_after_exchange() {
        let (dir, d, id) = fixture();
        d.store
            .lock()
            .unwrap()
            .db
            .busy_timeout(Duration::ZERO)
            .unwrap();
        let lock = rusqlite::Connection::open(dir.path().join("smarter-gpt.db")).unwrap();
        let mut next = grant("rotated");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        let result = renew(&d.store, &d.pool, &id, async |_| {
            lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
            Ok(next.clone())
        })
        .await;
        assert_eq!(result, Err(IO));
        assert_eq!(d.stop(false).await, Err("rotation_unsaved"));
        lock.execute_batch("ROLLBACK").unwrap();
        d.stop(false).await.unwrap();
        drop(d);
        let store = Store::open(dir.path().into()).unwrap();
        assert_eq!(store.accounts().unwrap()[0].refresh, "auto");
        assert_eq!(read_json(&store.file(&id).unwrap()).unwrap(), next);
    }

    #[tokio::test]
    async fn exit_retries_staging_even_when_already_stopped() {
        let (dir, d, id) = fixture();
        let file = d.store.lock().unwrap().file(&id).unwrap();
        let blocked = file.with_extension("renewing");
        let mut next = grant("rotated");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        let result = renew(&d.store, &d.pool, &id, async |_| {
            std::fs::create_dir(&blocked).unwrap();
            Ok(next.clone())
        })
        .await;
        assert_eq!(result, Err(IO));
        assert_eq!(d.stop(false).await, Err("rotation_unsaved"));
        std::fs::remove_dir(&blocked).unwrap();
        d.stop(false).await.unwrap();
        drop(d);
        let store = Store::open(dir.path().into()).unwrap();
        assert_eq!(store.accounts().unwrap()[0].refresh, "auto");
        assert_eq!(read_json(&file).unwrap(), next);
    }

    #[tokio::test]
    async fn staging_failure_retries_without_exchange() {
        let (_dir, d, id) = fixture();
        let file = d.store.lock().unwrap().file(&id).unwrap();
        let blocked = file.with_extension("renewing");
        let mut next = grant("rotated");
        next["expires_at"] = json!(Utc::now().timestamp() + 3600);
        let result = renew(&d.store, &d.pool, &id, async |_| {
            std::fs::create_dir(&blocked).unwrap();
            Ok(next.clone())
        })
        .await;
        assert_eq!(result, Err(IO));
        let key = refresh_key(&grant("old"));
        assert_eq!(
            d.store.lock().unwrap().get(&key).unwrap().as_deref(),
            Some("failed")
        );
        std::fs::remove_dir(&blocked).unwrap();
        d.reload().unwrap();
        renew(&d.store, &d.pool, &id, async |_| panic!("replayed"))
            .await
            .unwrap();
        assert_eq!(read_json(&file).unwrap(), next);
        assert_eq!(
            d.store.lock().unwrap().get(&key).unwrap().as_deref(),
            Some("rotated")
        );
        assert_eq!(d.pool.reserve(None, &[], 1).unwrap().token, "rotated");
    }

    #[tokio::test]
    async fn replacement_during_refresh_wins() {
        let (_dir, d, id) = fixture();
        let result = renew(&d.store, &d.pool, &id, async |_| {
            d.store
                .lock()
                .unwrap()
                .add(grant("replacement"), Some(&id))
                .unwrap();
            Ok(grant("rotated"))
        })
        .await;
        assert_eq!(result, Err("stale"));
        let store = d.store.lock().unwrap();
        assert_eq!(store.accounts().unwrap()[0].refresh, "auto");
        assert_eq!(
            read_json(&store.file(&id).unwrap()).unwrap(),
            grant("replacement")
        );
    }
}
