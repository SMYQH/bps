use super::*;
use sha2::{Digest, Sha256};
use std::{fs, os::windows::process::CommandExt, path::PathBuf, process::Command};
use storage::{atomic, Store, IO};
use toml_edit::{value, DocumentMut, Item, Table};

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
pub fn render(original: &str, port: u16, model: &str, key: bool) -> Result<String> {
    let mut doc = original
        .parse::<DocumentMut>()
        .map_err(|_| "invalid_config")?;
    for (k, v) in [("model", model), ("model_provider", "smarter_gpt")] {
        let mut next = toml_edit::Value::from(v);
        if let Some(old) = doc.get(k).and_then(Item::as_value) {
            *next.decor_mut() = old.decor().clone()
        }
        doc[k] = Item::Value(next)
    }
    let root = doc
        .as_table_mut()
        .entry("model_providers")
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or("invalid_config")?;
    let mut provider = Table::new();
    provider["name"] = value("Smarter GPT");
    provider["base_url"] = value(format!("http://127.0.0.1:{port}/v1"));
    provider["wire_api"] = value("responses");
    provider["request_max_retries"] = value(0);
    provider["stream_max_retries"] = value(0);
    if key {
        provider["env_key"] = value("SMARTER_GPT_API_KEY")
    }
    root.insert("smarter_gpt", Item::Table(provider));
    Ok(doc.to_string())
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
fn change(s: &Store, file: &std::path::Path, restore: bool, rev: Option<String>) -> Result<Value> {
    if s.get("mode")?.as_deref() == Some("cc") {
        return Err("cc_managed");
    }
    let before = read(file)?;
    let cfg = s.config()?;
    let backup = s.dir.join("backups");
    let mut conflict = false;
    let after = if restore {
        let id = s.get("backup")?.ok_or("no_backup")?;
        let id = uuid::Uuid::parse_str(&id).map_err(|_| IO)?;
        let stored: Value =
            serde_json::from_slice(&fs::read(backup.join(format!("{id}.json"))).map_err(|_| IO)?)
                .map_err(|_| IO)?;
        conflict = stored["hash"] != revision(before.as_deref(), None);
        stored["previous"].as_str().map(str::to_owned)
    } else {
        Some(render(
            before.as_deref().unwrap_or(""),
            cfg.port,
            &cfg.models[0].id,
            !s.secrets()?.key.is_empty(),
        )?)
    };
    let pair = (before.as_deref(), after.as_deref());
    let preview = json!({"before":summary(pair.0)?,"after":summary(pair.1)?,"revision":revision(pair.0,pair.1),"conflict":conflict,"same":before==after,"path":file});
    if let Some(rev) = rev {
        ensure_revision(pair.0, pair.1, &rev)?;
        if before == after {
            return Ok(preview);
        }
        fs::create_dir_all(&backup).map_err(|_| IO)?;
        let id = uuid::Uuid::new_v4().to_string();
        atomic(
            &backup.join(format!("{id}.json")),
            json!({"previous":before,"hash":revision(pair.1,None)})
                .to_string()
                .as_bytes(),
        )?;
        fs::create_dir_all(file.parent().ok_or(IO)?).map_err(|_| IO)?;
        if read(file)? != before {
            return Err("stale");
        }
        s.set("backup", &id)?;
        if let Some(text) = after.as_ref() {
            atomic(file, text.as_bytes())?
        } else {
            fs::remove_file(file).map_err(|_| IO)?
        }
        if read(file)? != after {
            return Err(IO);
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
    match action.as_str() {
        "direct" | "cc" => s.set("mode", &action),
        "reset" => {
            s.db.execute("DELETE FROM settings WHERE key='sent'", [])
                .map_err(|_| IO)?;
            Ok(())
        }
        "import"
            if detected()
                && s.get("mode")?.as_deref() == Some("cc")
                && s.get("sent")?.is_none() =>
        {
            let cfg = s.config()?;
            let model = &cfg.models[0].id;
            s.set(
                "sent",
                &format!(
                    "127.0.0.1:{}/v1 · {} · {}",
                    cfg.port,
                    model,
                    if s.secrets()?.key.is_empty() {
                        "Open"
                    } else {
                        "API Key"
                    }
                ),
            )?;
            open_url(&link(cfg.port, model))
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
