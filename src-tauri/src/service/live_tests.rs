use super::*;

fn env_credentials(env: &str) -> Result<Value> {
    let value = |name: &str| {
        env.lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim().trim_matches(['"', '\'']))
            .filter(|value| !value.is_empty())
            .ok_or("Set AT and RT in the repository .env file")
    };
    Ok(json!({"access_token":value("AT")?, "refresh_token":value("RT")?}))
}

#[test]
fn local_fixture_import_requires_both_tokens() {
    assert!(env_credentials("AT=test\nRT=").is_err());
    assert!(env_credentials("AT=\nRT=test").is_err());
    let saved = env_credentials("AT=synthetic\r\nRT='fixture=token'\r\n").unwrap();
    assert_eq!(saved["access_token"], "synthetic");
    assert_eq!(saved["refresh_token"], "fixture=token");
}

#[tokio::test]
#[ignore = "local only, consumes BPS account usage"]
async fn local_bps_roundtrip() {
    roundtrip(".env").await;
}

#[tokio::test]
#[ignore = "local only, uses oauth.json and writes back rotated credentials"]
async fn local_oauth_roundtrip() {
    roundtrip("oauth.json").await;
}

async fn roundtrip(source: &str) {
    if std::env::var_os("GITHUB_ACTIONS").is_some() || std::env::var_os("CI").is_some() {
        eprintln!("Skipping local BPS test in CI");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(source);
    let oauth = if source == ".env" {
        env_credentials(&std::fs::read_to_string(&path).expect("Copy .env.example to .env first"))
            .unwrap()
    } else {
        if !path.exists() {
            eprintln!("Skipping local OAuth test without oauth.json");
            return;
        }
        storage::recover_fixture(&path).unwrap()
    };
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().into()).unwrap();
    let id = store.add(oauth.clone(), None).unwrap();
    let file = store.file(&id).unwrap();
    assert!(storage::read_json(&file).unwrap() == oauth);
    let key = bridge::random_id();
    store
        .save_secrets(&storage::Secrets {
            key: key.clone(),
            proxy: String::new(),
        })
        .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let config = Config {
        port,
        ..Config::default()
    };
    store
        .set("config", &serde_json::to_string(&config).unwrap())
        .unwrap();
    if source == "oauth.json" {
        let desktop = Desktop::new(store, true).unwrap();
        let client = bridge::client("").unwrap();
        refresh::renew(&desktop.store, &desktop.pool, &id, async |grant| {
            let next = bridge::auth::refresh(&client, grant).await?;
            storage::stage_fixture(&path, grant, &next)?;
            storage::recover_fixture(&path)?;
            eprintln!("Saved renewed OAuth credentials");
            Ok(next)
        })
        .await
        .unwrap();
        assert!(storage::read_json(&file).unwrap() == storage::read_json(&path).unwrap());
    } else {
        drop(store);
    }
    let desktop = Desktop::new(Store::open(dir.path().into()).unwrap(), true).unwrap();
    desktop.start_with(false, None).await.unwrap();
    let result = async {
        bridge::client("")
            .unwrap()
            .post(format!("http://127.0.0.1:{port}/v1/responses"))
            .bearer_auth(key)
            .header("x-smarter-test", desktop.capture.begin().0)
            .timeout(Duration::from_secs(240))
            .json(&json!({"input":"Reply with OK only.","reasoning":{"effort":"low"}}))
            .send()
            .await?
            .error_for_status()?
            .json::<Value>()
            .await
    }
    .await;
    desktop.stop(true).await.unwrap();
    assert!(!desktop.service.lock().await.running());
    assert_eq!(desktop.pool.active(), 0);
    let rows = desktop
        .store
        .lock()
        .unwrap()
        .metrics(&metrics::Query::default())
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].account, id);
    assert!(rows[0].test);
    assert_eq!(rows[0].outcome, "ok");
    let response = result.unwrap();
    assert!(response["status"] == "completed");
    let message = response["output"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "message" && item["role"] == "assistant")
        .expect("Missing assistant message");
    assert!(
        message["content"].as_array().unwrap().iter().any(|part| {
            part["type"] == "output_text"
                && part["text"]
                    .as_str()
                    .is_some_and(|text| !text.trim().is_empty())
        }),
        "Missing assistant text"
    );
}

#[test]
fn locked_fixture_retains_rotation_and_preserves_external_edits() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("oauth.json");
    let old = json!({"access_token":"test","refresh_token":"old"});
    let next = json!({"access_token":"next","refresh_token":"fresh"});
    storage::write_grant(&path, &old).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&path)
        .unwrap();
    storage::stage_fixture(&path, &old, &next).unwrap();
    assert!(storage::recover_fixture(&path).is_err());
    drop(lock);
    assert_eq!(storage::recover_fixture(&path).unwrap(), next);
    assert_eq!(storage::read_json(&path).unwrap(), next);
    assert!(!path.with_extension("json.renewing").exists());
    storage::stage_fixture(&path, &next, &old).unwrap();
    let external = json!({"access_token":"replacement"});
    storage::write_grant(&path, &external).unwrap();
    assert_eq!(storage::recover_fixture(&path), Err("stale"));
    assert_eq!(storage::read_json(&path).unwrap(), external);
}
