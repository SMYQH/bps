use super::*;
use sha2::{Digest, Sha256};
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};
use storage::{atomic, Store, IO};
use toml_edit::{DocumentMut, Item, Table, TableLike};

pub fn detected() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CLASSES_ROOT)
        .open_subkey(r"ccswitch\shell\open\command")
        .is_ok()
}
pub fn open_url(url: &str) -> Result<()> {
    let exe = PathBuf::from(std::env::var_os("SystemRoot").ok_or(IO)?).join("explorer.exe");
    Command::new(exe)
        .creation_flags(0x08000000)
        .arg(url)
        .spawn()
        .map_err(|_| IO)?;
    Ok(())
}
fn open_cc_link(url: &str) -> Result<()> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let uri: Vec<_> = url.encode_utf16().chain([0]).collect();
    // SAFETY: the generated URI is NUL-terminated and lives through the call.
    let result = unsafe {
        ShellExecuteW(
            null_mut(),
            windows_sys::w!("open"),
            uri.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        return Err("cc_launch_failed");
    }
    Ok(())
}
pub fn link(port: u16, model: &str) -> String {
    let mut u = reqwest::Url::parse("ccswitch://v1/import").unwrap();
    u.query_pairs_mut().extend_pairs([
        ("resource", "provider"),
        ("app", "codex"),
        ("name", "Smarter GPT"),
        ("endpoint", &format!("http://127.0.0.1:{port}/v1")),
        ("apiKey", "local-placeholder"),
        ("model", model),
        ("enabled", "false"),
        ("homepage", "https://github.com/SMYQH/bps"),
    ]);
    u.to_string()
}
fn path() -> Result<PathBuf> {
    let home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|d| PathBuf::from(d).join(".codex")))
        .ok_or(IO)?;
    if !home.is_absolute() {
        return Err(IO);
    }
    Ok(home.join("config.toml"))
}
fn set_value(
    table: &mut dyn TableLike,
    key: &str,
    value: impl Into<toml_edit::Value>,
) -> Result<()> {
    let mut next = value.into();
    if let Some(item) = table.get_mut(key) {
        let old = item.as_value_mut().ok_or("invalid_config")?;
        *next.decor_mut() = old.decor().clone();
        *old = next;
    } else {
        table.insert(key, Item::Value(next));
    }
    Ok(())
}
fn clear_provider_auth(provider: &mut dyn TableLike) -> Result<bool> {
    let mut removed = provider.remove("experimental_bearer_token").is_some();
    removed |= provider.remove("auth").is_some();
    if provider.get("requires_openai_auth").and_then(Item::as_bool) == Some(true) {
        provider.remove("requires_openai_auth");
        removed = true;
    }
    for field in ["http_headers", "env_http_headers"] {
        let Some(headers) = provider.get_mut(field) else {
            continue;
        };
        let headers = headers.as_table_like_mut().ok_or("invalid_config")?;
        let names: Vec<_> = headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("authorization"))
            .map(|(name, _)| name.to_owned())
            .collect();
        for name in names {
            headers.remove(&name);
            removed = true;
        }
    }
    Ok(removed)
}

pub fn render(original: &str, port: u16, model: &str, key: bool) -> Result<(String, bool)> {
    let mut doc = original
        .parse::<DocumentMut>()
        .map_err(|_| "invalid_config")?;
    for (k, v) in [("model", model), ("model_provider", "smarter_gpt")] {
        set_value(doc.as_table_mut(), k, v)?;
    }
    let root = doc
        .as_table_mut()
        .entry("model_providers")
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("invalid_config")?;
    let provider = root
        .entry("smarter_gpt")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or("invalid_config")?;
    set_value(provider, "name", "Smarter GPT")?;
    set_value(provider, "base_url", format!("http://127.0.0.1:{port}/v1"))?;
    set_value(provider, "wire_api", "responses")?;
    set_value(provider, "request_max_retries", 0)?;
    set_value(provider, "stream_max_retries", 0)?;
    let removed_auth = clear_provider_auth(provider)?;
    if key {
        set_value(provider, "env_key", "SMARTER_GPT_API_KEY")?;
    } else {
        provider.remove("env_key");
    }
    Ok((doc.to_string(), removed_auth))
}
fn revision(a: Option<&str>, b: Option<&str>) -> String {
    format!("{:x}", Sha256::digest(serde_json::to_vec(&(a, b)).unwrap()))
}
pub fn ensure_revision(a: Option<&str>, b: Option<&str>, rev: &str) -> Result<()> {
    if rev != revision(a, b) {
        return Err("stale");
    }
    Ok(())
}
fn read(path: &std::path::Path) -> Result<Option<String>> {
    if !path.try_exists().map_err(|_| IO)? {
        return Ok(None);
    }
    if path.is_symlink() {
        return Err(IO);
    }
    fs::read_to_string(path).map(Some).map_err(|_| IO)
}
fn summary(text: Option<&str>) -> Result<Value> {
    let Some(s) = text else {
        return Ok(Value::Null);
    };
    let d = s.parse::<DocumentMut>().map_err(|_| "invalid_config")?;
    let id = d.get("model_provider").and_then(Item::as_str);
    let p = d.get("model_providers").and_then(|p| p.get("smarter_gpt"));
    let endpoint = p
        .and_then(|p| p.get("base_url"))
        .and_then(Item::as_str)
        .filter(|url| url.starts_with("http://127.0.0.1:") && !url.contains(['@', '?', '#']));
    Ok(
        json!({"model":d.get("model").and_then(Item::as_str),"model_provider":id,"smarter_gpt":p.map(|p|json!({"base_url":endpoint,"env_key":p.get("env_key").and_then(Item::as_str),"wire_api":p.get("wire_api").and_then(Item::as_str),"request_max_retries":p.get("request_max_retries").and_then(Item::as_integer),"stream_max_retries":p.get("stream_max_retries").and_then(Item::as_integer)}))}),
    )
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    path: PathBuf,
    previous: Previous,
    hash: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
enum Previous {
    Absent,
    Contents(String),
}

fn canonical_target(file: &std::path::Path) -> Result<PathBuf> {
    // Resolve existing ancestors without creating a missing CODEX_HOME during preview.
    let mut parent = file.parent().ok_or(IO)?;
    while !parent.try_exists().map_err(|_| IO)? {
        parent = parent.parent().ok_or(IO)?;
    }
    Ok(parent
        .canonicalize()
        .map_err(|_| IO)?
        .join(file.strip_prefix(parent).map_err(|_| IO)?))
}
fn backup_key(file: &std::path::Path) -> Result<String> {
    Ok(format!(
        "backup:{:x}",
        Sha256::digest(file.to_str().ok_or(IO)?)
    ))
}
pub fn has_backup(s: &Store) -> Result<bool> {
    let Ok(target) = path().and_then(|f| canonical_target(&f)) else {
        return Ok(false);
    };
    Ok(active_backup(s, &target)?.is_some())
}
// A pending pointer survives termination between replacing the TOML and
// committing the new restore point. A failed write keeps the previous one.
fn active_backup(s: &Store, target: &std::path::Path) -> Result<Option<String>> {
    let key = backup_key(target)?;
    let pending = format!("{key}:pending");
    if let Some(value) = s.get(&pending)? {
        let (id, hash) = value.split_once(':').ok_or(IO)?;
        let tx = s.db.unchecked_transaction().map_err(|_| IO)?;
        if revision(read(target)?.as_deref(), None) == hash {
            s.set(&key, id)?;
        }
        tx.execute("DELETE FROM settings WHERE key=?", [pending])
            .map_err(|_| IO)?;
        tx.commit().map_err(|_| IO)?;
    }
    s.get(&key)
}
fn change(s: &Store, file: &std::path::Path, restore: bool, rev: Option<String>) -> Result<Value> {
    if s.get("mode")?.as_deref() == Some("cc") {
        return Err("cc_managed");
    }
    let target = canonical_target(file)?;
    let key = backup_key(&target)?;
    let active = active_backup(s, &target)?;
    let before = read(&target)?;
    let cfg = s.config()?;
    let backup = s.dir.join("backups");
    let mut conflict = false;
    let mut removed_auth = false;
    let after = if restore {
        let id = active.ok_or("no_backup")?;
        let id = uuid::Uuid::parse_str(&id).map_err(|_| IO)?;
        let stored: Backup =
            serde_json::from_slice(&fs::read(backup.join(format!("{id}.json"))).map_err(|_| IO)?)
                .map_err(|_| "invalid_backup")?;
        if stored.path != target
            || stored.hash.len() != 64
            || !stored.hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err("invalid_backup");
        }
        conflict = stored.hash != revision(before.as_deref(), None);
        match stored.previous {
            Previous::Absent => None,
            Previous::Contents(text) => Some(text),
        }
    } else {
        let (text, removed) = render(
            before.as_deref().unwrap_or(""),
            cfg.port,
            &cfg.models[0].id,
            !s.secrets()?.key.is_empty(),
        )?;
        removed_auth = removed;
        Some(text)
    };
    let pair = (before.as_deref(), after.as_deref());
    let content_revision = revision(pair.0, pair.1);
    let (current, invalid_current) = match summary(pair.0) {
        Ok(value) => (value, false),
        Err("invalid_config") if restore => (Value::Null, true),
        Err(error) => return Err(error),
    };
    let next = summary(pair.1).map_err(|e| if restore { "invalid_backup" } else { e })?;
    let preview = json!({
        "before":current, "invalid_current":invalid_current, "after":next,
        "revision":revision(Some(&key),Some(&content_revision)),
        "conflict":conflict && before != after, "removed_auth":removed_auth,
        "same":before==after, "path":file
    });
    if let Some(rev) = rev {
        ensure_revision(Some(&key), Some(&content_revision), &rev)?;
        if before == after {
            return Ok(preview);
        }
        fs::create_dir_all(&backup).map_err(|_| IO)?;
        let id = uuid::Uuid::new_v4().to_string();
        let record = Backup {
            path: target.clone(),
            previous: before.clone().map_or(Previous::Absent, Previous::Contents),
            hash: revision(pair.1, None),
        };
        atomic(
            &backup.join(format!("{id}.json")),
            &serde_json::to_vec(&record).map_err(|_| IO)?,
        )?;
        fs::create_dir_all(target.parent().ok_or(IO)?).map_err(|_| IO)?;
        if canonical_target(file)? != target || read(&target)? != before {
            return Err("stale");
        }
        // Keep the damaged copy for manual recovery without replacing the valid restore point.
        if !invalid_current {
            s.set(&format!("{key}:pending"), &format!("{id}:{}", record.hash))?;
        }
        if let Some(text) = after.as_ref() {
            atomic(&target, text.as_bytes())?
        } else {
            fs::remove_file(&target).map_err(|_| IO)?
        }
        if read(&target)? != after {
            return Err(IO);
        }
        if !invalid_current {
            active_backup(s, &target)?;
        }
    }
    Ok(preview)
}
#[tauri::command]
pub fn codex(d: State<Desktop>, restore: bool, revision: Option<String>) -> Result<Value> {
    change(&d.store.lock().unwrap(), &path()?, restore, revision)
}
#[tauri::command]
pub fn integration(d: State<Desktop>, action: String) -> Result<()> {
    let s = d.store.lock().unwrap();
    integrate(&s, &action, detected, open_cc_link)
}
fn integrate(
    s: &Store,
    action: &str,
    registered: impl FnOnce() -> bool,
    launch: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    match action {
        "direct" | "cc" => s.set("mode", action),
        "reset" => {
            s.db.execute("DELETE FROM settings WHERE key='sent'", [])
                .map_err(|_| IO)?;
            Ok(())
        }
        "import"
            if registered()
                && s.get("mode")?.as_deref() == Some("cc")
                && s.get("sent")?.is_none() =>
        {
            let cfg = s.config()?;
            let model = &cfg.models[0].id;
            let description = format!(
                "127.0.0.1:{}/v1 · {} · {}",
                cfg.port,
                model,
                if s.secrets()?.key.is_empty() {
                    "Open"
                } else {
                    "API Key"
                }
            );
            launch(&link(cfg.port, model))?;
            s.set("sent", &description)
        }
        "device" => open_url(bridge::auth::DEVICE_PAGE),
        "download" => open_url("https://github.com/SMYQH/bps/releases/latest"),
        _ => Err("cc_managed"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_import_can_retry_but_success_blocks_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("data")).unwrap();
        s.set("mode", "cc").unwrap();
        assert_eq!(
            integrate(&s, "import", || true, |_| Err("cc_launch_failed")),
            Err("cc_launch_failed")
        );
        assert!(s.get("sent").unwrap().is_none());
        integrate(
            &s,
            "import",
            || true,
            |url| {
                let url = reqwest::Url::parse(url).unwrap();
                assert_eq!(url.scheme(), "ccswitch");
                assert_eq!(url.host_str(), Some("v1"));
                assert_eq!(url.path(), "/import");
                let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
                assert_eq!(params["resource"], "provider");
                assert_eq!(params["name"], "Smarter GPT");
                assert_eq!(
                    params["endpoint"],
                    format!("http://127.0.0.1:{}/v1", s.config().unwrap().port)
                );
                assert_eq!(params["model"], s.config().unwrap().models[0].id);
                assert_eq!(params["apiKey"], "local-placeholder");
                assert!(s.get("sent").unwrap().is_none());
                Ok(())
            },
        )
        .unwrap();
        assert!(s.get("sent").unwrap().is_some());
        assert_eq!(
            integrate(&s, "import", || true, |_| panic!("duplicate import")),
            Err("cc_managed")
        );
    }
    fn apply(s: &Store, file: &std::path::Path, restore: bool) {
        let preview = change(s, file, restore, None).unwrap();
        change(
            s,
            file,
            restore,
            Some(preview["revision"].as_str().unwrap().into()),
        )
        .unwrap();
    }
    #[test]
    fn restore_handles_invalid_current_toml_without_exposing_or_losing_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("data")).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "model = 'original'").unwrap();
        apply(&s, &file, false);
        fs::write(&file, "token = 'private").unwrap();
        assert_eq!(change(&s, &file, false, None), Err("invalid_config"));
        let preview = change(&s, &file, true, None).unwrap();
        assert_eq!(preview["conflict"], true);
        assert_eq!(preview["invalid_current"], true);
        assert_eq!(preview["after"]["model"], "original");
        assert!(!preview.to_string().contains("private"));
        fs::write(&file, "token = 'changed").unwrap();
        let rev = preview["revision"].as_str().unwrap().to_owned();
        assert_eq!(change(&s, &file, true, Some(rev)), Err("stale"));
        apply(&s, &file, true);
        assert_eq!(fs::read_to_string(&file).unwrap(), "model = 'original'");
        assert!(fs::read_dir(s.dir.join("backups")).unwrap().any(|entry| {
            let record: Backup =
                serde_json::from_slice(&fs::read(entry.unwrap().path()).unwrap()).unwrap();
            matches!(record.previous, Previous::Contents(text) if text == "token = 'changed")
        }));
        assert_eq!(change(&s, &file, true, None).unwrap()["same"], true);
    }
    #[test]
    fn restore_is_scoped_to_the_original_home() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("data")).unwrap();
        let a = dir.path().join("a/config.toml");
        let b = dir.path().join("b/config.toml");
        apply(&s, &a, false);
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::copy(&a, &b).unwrap();
        assert!(change(&s, &b, true, None).is_err());
        fs::write(&b, "# second home").unwrap();
        apply(&s, &b, false);
        apply(&s, &a, true);
        assert!(!a.exists());
        apply(&s, &b, true);
        assert_eq!(fs::read_to_string(b).unwrap(), "# second home");
    }
    #[test]
    fn preview_cannot_be_applied_to_a_different_empty_home() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("data")).unwrap();
        let a = dir.path().join("a/config.toml");
        let b = dir.path().join("b/config.toml");
        let preview = change(&s, &a, false, None).unwrap();
        assert!(!a.parent().unwrap().exists());
        assert_eq!(
            change(
                &s,
                &b,
                false,
                Some(preview["revision"].as_str().unwrap().into())
            ),
            Err("stale")
        );
        assert!(!b.exists());
    }
    #[test]
    fn corrupt_backups_cannot_delete_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("data")).unwrap();
        let file = dir.path().join("config.toml");
        apply(&s, &file, false);
        let backup = fs::read_dir(s.dir.join("backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let original: Value = serde_json::from_slice(&fs::read(&backup).unwrap()).unwrap();
        let mut missing = original.clone();
        missing.as_object_mut().unwrap().remove("previous");
        let mut wrong = original.clone();
        wrong["previous"] = json!(false);
        let mut other = original.clone();
        other["path"] = json!(dir.path().join("another.toml"));
        let mut bad_hash = original.clone();
        bad_hash["hash"] = json!("broken");
        let mut bad_toml = original.clone();
        bad_toml["previous"] = json!({"Contents":"model = '"});
        for malformed in [missing, wrong, other, bad_hash, bad_toml, json!({})] {
            fs::write(&backup, malformed.to_string()).unwrap();
            assert!(change(&s, &file, true, None).is_err());
            assert!(file.exists());
        }
    }
    #[test]
    fn provider_edits_preserve_user_fields_and_comments() {
        let input = "[model_providers.smarter_gpt]\nbase_url = 'old' # port\nenv_key = 'OLD'\n# headers\nhttp_headers = { Client = 'local' }\n";
        let (result, removed_auth) = render(input, 9000, "m", false).unwrap();
        assert!(!removed_auth);
        assert!(result.contains("# port"));
        assert!(result.contains("# headers"));
        assert!(result.contains("http_headers = { Client = 'local' }"));
        assert!(!result.contains("env_key"));
        assert!(result.contains("127.0.0.1:9000"));
        assert_eq!(render(&result, 9000, "m", false).unwrap(), (result, false));
    }
    #[test]
    fn provider_auth_command_is_previewed_removed_and_restorable() {
        let original = r#"[model_providers.other.auth]
command = "keep-command"
[model_providers.smarter_gpt.auth]
command = "private-command"
"#;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, original).unwrap();
        store
            .save_secrets(&storage::Secrets {
                key: "synthetic".into(),
                ..Default::default()
            })
            .unwrap();
        let preview = change(&store, &file, false, None).unwrap();
        assert_eq!(preview["removed_auth"], true);
        assert!(!preview.to_string().contains("private-command"));
        apply(&store, &file, false);
        let applied = fs::read_to_string(&file)
            .unwrap()
            .parse::<DocumentMut>()
            .unwrap();
        let providers = &applied["model_providers"];
        assert!(providers["smarter_gpt"].get("auth").is_none());
        assert_eq!(
            providers["smarter_gpt"]["env_key"].as_str(),
            Some("SMARTER_GPT_API_KEY")
        );
        assert_eq!(
            providers["other"]["auth"]["command"].as_str(),
            Some("keep-command")
        );
        apply(&store, &file, true);
        assert_eq!(fs::read_to_string(file).unwrap(), original);
    }
    #[test]
    fn provider_auth_cleanup_is_scoped_previewed_and_reversible() {
        let original = r#"[model_providers.other]
experimental_bearer_token = "unrelated"
[model_providers.smarter_gpt]
experimental_bearer_token = "old-token"
requires_openai_auth = true
http_headers = { aUtHoRiZaTiOn = "Bearer old-header", Client = "local" }
[model_providers.smarter_gpt.env_http_headers]
AUTHORIZATION = "OLD_AUTH_VAR"
Trace = "TRACE_VAR"
"#;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, original).unwrap();
        let preview = change(&store, &file, false, None).unwrap();
        assert_eq!(preview["removed_auth"], true);
        assert_eq!(read(&file).unwrap().unwrap(), original);
        apply(&store, &file, false);
        let open = read(&file).unwrap().unwrap();
        let (keyed, removed) = render(original, 8790, "m", true).unwrap();
        assert!(removed);
        for credential in ["old-token", "old-header", "OLD_AUTH_VAR"] {
            assert!(!preview.to_string().contains(credential));
            assert!(!open.contains(credential));
            assert!(!keyed.contains(credential));
        }
        for text in [&open, &keyed] {
            assert!(
                text.contains("unrelated") && text.contains("local") && text.contains("TRACE_VAR")
            );
            assert!(!text.contains("requires_openai_auth"));
        }
        assert!(!open.contains("env_key"));
        assert!(keyed.contains("SMARTER_GPT_API_KEY"));
        assert_eq!(
            change(&store, &file, false, None).unwrap()["removed_auth"],
            false
        );
        apply(&store, &file, true);
        assert_eq!(read(&file).unwrap().unwrap(), original);
    }
    #[test]
    fn backup_registration_failure_leaves_target_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("local")).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "model = 'original'").unwrap();
        let preview = change(&s, &file, false, None).unwrap();
        s.db.execute_batch(
            "CREATE TRIGGER fail_backup BEFORE INSERT ON settings
          WHEN NEW.key LIKE 'backup:%' BEGIN SELECT RAISE(ABORT,'full'); END;",
        )
        .unwrap();
        assert!(change(
            &s,
            &file,
            false,
            Some(preview["revision"].as_str().unwrap().into())
        )
        .is_err());
        assert_eq!(fs::read_to_string(file).unwrap(), "model = 'original'");
    }
    #[test]
    fn pending_backup_recovers_after_interrupted_publication() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("local");
        let s = Store::open(data.clone()).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "model = 'original'").unwrap();
        let preview = change(&s, &file, false, None).unwrap();
        s.db.execute_batch(
            "CREATE TEMP TRIGGER fail_publication BEFORE INSERT ON settings
             WHEN NEW.key LIKE 'backup:%' AND NEW.key NOT LIKE '%:pending'
             BEGIN SELECT RAISE(ABORT,'full'); END;",
        )
        .unwrap();
        let rev = preview["revision"].as_str().unwrap().to_owned();
        assert_eq!(change(&s, &file, false, Some(rev)), Err(IO));
        assert_ne!(fs::read_to_string(&file).unwrap(), "model = 'original'");
        drop(s);
        let reopened = Store::open(data).unwrap();
        apply(&reopened, &file, true);
        assert_eq!(fs::read_to_string(file).unwrap(), "model = 'original'");
    }
    #[test]
    fn failed_restore_keeps_original_backup_for_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("local")).unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "model = 'original'").unwrap();
        let apply = |restore| {
            let preview = change(&s, &file, restore, None).unwrap();
            change(
                &s,
                &file,
                restore,
                Some(preview["revision"].as_str().unwrap().into()),
            )
        };
        apply(false).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        assert!(apply(true).is_err());
        drop(lock);
        apply(true).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "model = 'original'");
    }
    #[test]
    fn preview_apply_restore() {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(dir.path().join("local")).unwrap();
        let f = dir.path().join("config.toml");
        let rev = change(&s, &f, false, None).unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_owned();
        fs::write(&f, "# preserve").unwrap();
        assert!(change(&s, &f, false, Some(rev)).is_err());
        for restore in [false, true] {
            let rev = change(&s, &f, restore, None).unwrap()["revision"]
                .as_str()
                .unwrap()
                .to_owned();
            change(&s, &f, restore, Some(rev)).unwrap();
        }
        assert_eq!(read(&f).unwrap().unwrap(), "# preserve");
        s.set("mode", "cc").unwrap();
        assert!(change(&s, &f, false, None).is_err())
    }
}
