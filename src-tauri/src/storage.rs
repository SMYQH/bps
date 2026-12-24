use bridge::{
    auth::{credentials, Credentials},
    Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    os::windows::{fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};
use uuid::Uuid;
pub const IO: &str = "storage_error";
pub fn root(exe: &Path, local: &Path, portable: bool) -> PathBuf {
    if portable {
        exe.join("data")
    } else {
        // NSIS installs into the product name and removes app data by bundle ID.
        local.join("com.smyqh.smarter-gpt").join("data")
    }
}
fn regular(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_attributes() & 0x400 != 0 => Err(IO),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(IO),
        _ => Ok(()),
    }
}
fn secure(path: &Path) -> Result<()> {
    regular(path)?;
    fs::create_dir_all(path).map_err(|_| IO)?;
    let marker = path.join(".smarter-gpt");
    regular(&marker)?;
    let owned = marker.try_exists().map_err(|_| IO)?;
    if owned {
        if fs::read(&marker).map_err(|_| IO)? != b"Smarter GPT data v1" {
            return Err("unrelated_directory");
        }
    } else if fs::read_dir(path).map_err(|_| IO)?.next().is_some() {
        // A store created before directory markers has all three entries.
        for name in ["owner.lock", "smarter-gpt.db", "accounts"] {
            regular(&path.join(name))?;
        }
        if !path.join("owner.lock").is_file()
            || !path.join("smarter-gpt.db").is_file()
            || !path.join("accounts").is_dir()
        {
            return Err("unrelated_directory");
        }
    }
    // Only this application's dedicated directory receives a protected ACL.
    let script = r#"$ErrorActionPreference='Stop'
$acl=New-Object System.Security.AccessControl.DirectorySecurity
$acl.SetAccessRuleProtection($true,$false)
$id=[System.Security.Principal.WindowsIdentity]::GetCurrent().User
$acl.AddAccessRule([System.Security.AccessControl.FileSystemAccessRule]::new($id,'FullControl','ContainerInherit,ObjectInherit','None','Allow'))
[IO.Directory]::SetAccessControl($env:SG_DIR,$acl)"#;
    let status = Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").ok_or(IO)?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    )
    .creation_flags(0x08000000)
    .args(["-NoProfile", "-NonInteractive", "-Command", script])
    .env("SG_DIR", path)
    .output()
    .map_err(|_| IO)?;
    if !status.status.success() {
        return Err("permissions_error");
    }
    if !owned {
        atomic(&marker, b"Smarter GPT data v1")?;
    }
    Ok(())
}
fn copy_permissions(source: &Path, target: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Security::*;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let source = wide(source);
    let target = wide(target);
    let mut size = 0;
    let mut flags = DACL_SECURITY_INFORMATION;
    // Both paths are NUL-terminated. The descriptor is DWORD-aligned and
    // lives through all three calls that use it.
    unsafe {
        GetFileSecurityW(source.as_ptr(), flags, std::ptr::null_mut(), 0, &mut size);
        if size == 0 {
            return Err("permissions_error");
        }
        let mut buffer = vec![0u32; size.div_ceil(4) as usize];
        let descriptor = buffer.as_mut_ptr().cast();
        let mut control = 0;
        let mut revision = 0;
        if GetFileSecurityW(source.as_ptr(), flags, descriptor, size, &mut size) == 0
            || GetSecurityDescriptorControl(descriptor, &mut control, &mut revision) == 0
        {
            return Err("permissions_error");
        }
        if control & SE_DACL_PROTECTED != 0 {
            flags |= PROTECTED_DACL_SECURITY_INFORMATION;
        }
        if SetFileSecurityW(target.as_ptr(), flags, descriptor) == 0 {
            return Err("permissions_error");
        }
    }
    Ok(())
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    regular(path)?;
    let mut f = tempfile::NamedTempFile::new_in(path.parent().ok_or(IO)?).map_err(|_| IO)?;
    let replacing = path.try_exists().map_err(|_| IO)?;
    if replacing {
        copy_permissions(path, f.path())?;
    }
    f.write_all(bytes).map_err(|_| IO)?;
    f.as_file().sync_all().map_err(|_| IO)?;
    if replacing {
        f.persist(path).map_err(|_| IO)?;
    } else {
        f.persist_noclobber(path).map_err(|_| IO)?;
    }
    Ok(())
}
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;

pub fn write_grant(path: &Path, grant: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(grant).map_err(|_| IO)?;
    if bytes.len() > MAX_JSON_BYTES {
        bytes = serde_json::to_vec(grant).map_err(|_| IO)?;
        if bytes.len() > MAX_JSON_BYTES {
            return Err("invalid_oauth");
        }
    }
    atomic(path, &bytes)
}
pub fn read_json(path: &Path) -> Result<Value> {
    regular(path)?;
    if fs::metadata(path).map_err(|_| IO)?.len() > MAX_JSON_BYTES as u64 {
        return Err("invalid_oauth");
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| IO)?).map_err(|_| "invalid_json")
}
pub const DEFAULT_PROXY: &str = "http://127.0.0.1:10808";

#[derive(Deserialize, Serialize, Clone)]
pub struct Secrets {
    pub key: String,
    pub proxy: String,
}
impl Default for Secrets {
    fn default() -> Self {
        Self {
            key: String::new(),
            proxy: DEFAULT_PROXY.into(),
        }
    }
}
#[derive(Serialize, Clone)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub weight: i32,
    pub enabled: bool,
    pub expires: Option<i64>,
    pub invalid: bool,
    pub duplicate: bool,
    pub refresh: &'static str,
    #[serde(skip)]
    pub refresh_key: Option<String>,
    #[serde(skip)]
    pub auth: Option<Credentials>,
}
pub struct Store {
    pub db: Connection,
    pub dir: PathBuf,
    _lock: fs::File,
}

// Decode old failures once so filtering works without reading large bodies on every refresh.
fn backfill_handshake_outcomes(db: &Connection) -> rusqlite::Result<()> {
    let tx = db.unchecked_transaction()?;
    let updates = tx
        .prepare(
            "SELECT r.id, e.detail FROM requests r
             LEFT JOIN request_errors e ON e.request_id=r.id WHERE r.outcome='handshake'",
        )?
        .query_map([], |row| {
            let detail: Option<String> = row.get(1)?;
            let raw = detail.as_deref().unwrap_or_default();
            let last = raw.rfind("\n\nHTTP ").map_or(0, |i| i + 2);
            let outcome = bridge::handshake_outcome(&raw[last..]);
            Ok((row.get::<_, String>(0)?, outcome))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, outcome) in updates {
        tx.execute("UPDATE requests SET outcome=? WHERE id=?", [outcome, id])?;
    }
    tx.commit()
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Self> {
        secure(&dir)?;
        let lock_path = dir.join("owner.lock");
        regular(&lock_path)?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path)
            .map_err(|_| IO)?;
        fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "already_open")?;
        for name in ["accounts", "smarter-gpt.db", "secrets.json", "backups"] {
            regular(&dir.join(name))?
        }
        fs::create_dir_all(dir.join("accounts")).map_err(|_| IO)?;
        let db = Connection::open(dir.join("smarter-gpt.db")).map_err(|_| IO)?;
        let version: i32 = db
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|_| IO)?;
        if !(0..=2).contains(&version) {
            return Err(IO);
        }
        db.execute_batch("PRAGMA foreign_keys = ON; PRAGMA secure_delete = ON")
            .map_err(|_| IO)?;
        if version == 0 {
            db.execute_batch(include_str!("../migrations/001_init.sql"))
                .map_err(|_| IO)?;
        }
        if version < 2 {
            db.execute_batch(include_str!("../migrations/002_cached_input.sql"))
                .map_err(|_| IO)?;
        }
        // Keep large error payloads out of frequent metrics queries and legacy request rows.
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS request_errors(
            request_id TEXT PRIMARY KEY REFERENCES requests(id) ON DELETE CASCADE,
            detail TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS request_successes(
            request_id TEXT PRIMARY KEY REFERENCES requests(id) ON DELETE CASCADE,
            request TEXT NOT NULL,
            response TEXT NOT NULL
        )",
        )
        .map_err(|_| IO)?;
        backfill_handshake_outcomes(&db).map_err(|_| IO)?;
        // An interrupted exchange may have already rotated the refresh token.
        db.execute(
            "UPDATE settings SET value='failed' WHERE key LIKE 'refresh:%' AND value='pending'",
            [],
        )
        .map_err(|_| IO)?;
        let store = Self {
            db,
            dir,
            _lock: lock,
        };
        let secrets = store.secrets()?;
        if !secrets.key.is_empty() {
            store.require_key()?;
        }
        // A crash after publishing JSON can precede the SQLite commit. Never
        // schedule such a grant until the user explicitly enables it.
        for entry in fs::read_dir(store.dir.join("accounts")).map_err(|_| IO)? {
            let path = entry.map_err(|_| IO)?.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !Uuid::parse_str(id).is_ok_and(|v| v.to_string() == id) {
                continue;
            }
            store
                .db
                .execute(
                    "INSERT OR IGNORE INTO accounts(id,label,enabled) VALUES (?,?,0)",
                    params![id, format!("Recovered {}", &id[..6])],
                )
                .map_err(|_| IO)?;
        }
        Ok(store)
    }
    pub fn secrets(&self) -> Result<Secrets> {
        let path = self.dir.join("secrets.json");
        let secrets: Secrets = if path.try_exists().map_err(|_| IO)? {
            serde_json::from_value(read_json(&path)?).map_err(|_| IO)?
        } else {
            Secrets::default()
        };
        if secrets.key.is_empty() && self.get("key_required")?.is_some() {
            return Err("missing_key");
        }
        Ok(secrets)
    }
    fn require_key(&self) -> Result<()> {
        self.db
            .execute("DELETE FROM settings WHERE key='unlocked'", [])
            .map_err(|_| IO)?;
        self.set("key_required", "yes")
    }
    #[cfg(test)]
    pub fn save_secrets(&self, s: &Secrets) -> Result<()> {
        let config = serde_json::to_string(&self.config()?).map_err(|_| IO)?;
        self.save_settings(s, &config, || Ok(()), || Ok(()))
    }
    pub fn save_settings(
        &self,
        s: &Secrets,
        config: &str,
        apply: impl FnOnce() -> Result<()>,
        undo: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let bytes = serde_json::to_vec_pretty(s).map_err(|_| IO)?;
        if bytes.len() > MAX_JSON_BYTES {
            return Err("invalid_proxy");
        }
        let path = self.dir.join("secrets.json");
        regular(&path)?;
        let previous = match fs::read(&path) {
            Ok(data) => Some(data),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Err(IO),
        };
        let tx = self.db.unchecked_transaction().map_err(|_| IO)?;
        self.set("config", config)?;
        if s.key.is_empty() {
            tx.execute("DELETE FROM settings WHERE key='key_required'", [])
                .map_err(|_| IO)?;
        } else {
            self.require_key()?;
        }
        atomic(&path, &bytes)?;
        if let Err(error) = apply().and_then(|_| tx.commit().map_err(|_| IO)) {
            let restored = undo();
            match previous {
                Some(data) => atomic(&path, &data)?,
                None => fs::remove_file(&path).map_err(|_| IO)?,
            }
            restored?;
            return Err(error);
        }
        Ok(())
    }
    pub fn get(&self, key: &str) -> Result<Option<String>> {
        self.setting(key).map_err(|_| IO)
    }
    fn setting(&self, key: &str) -> rusqlite::Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM settings WHERE key=?", [key], |row| {
                row.get(0)
            })
            .optional()
    }
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.db
            .execute("INSERT OR REPLACE INTO settings VALUES (?,?)", [key, value])
            .map_err(|_| IO)?;
        Ok(())
    }
    pub fn file(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).map_err(|_| IO)?;
        Ok(self.dir.join("accounts").join(format!("{id}.json")))
    }
    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,label,weight,enabled FROM accounts ORDER BY rowid")
            .map_err(|_| IO)?;
        // A restored or manually copied JSON file can bypass import checks.
        let mut tokens = HashMap::new();
        let mut identities = HashMap::new();
        let mut refresh_counts = HashMap::new();
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let grant = self.file(&id).and_then(|p| read_json(&p)).ok();
                let auth = grant.as_ref().and_then(|v| credentials(v).ok());
                let key = grant.as_ref().and_then(grant_key);
                if let Some(key) = &key {
                    *refresh_counts.entry(key.clone()).or_insert(0usize) += 1;
                }
                let refresh = match (&key, auth.as_ref().and_then(|a| a.refresh_at)) {
                    (Some(key), Some(_)) => match self.setting(key)?.as_deref() {
                        None => "auto",
                        Some("pending") => "pending",
                        _ => "failed",
                    },
                    _ => "manual",
                };
                let mut duplicate = false;
                if let Some(auth) = &auth {
                    let count = tokens.entry(Sha256::digest(&auth.token)).or_insert(0usize);
                    *count += 1;
                    duplicate = *count > 1;
                    if let Some(identity) = &auth.identity {
                        let count = identities.entry(identity.clone()).or_insert(0usize);
                        *count += 1;
                        duplicate |= *count > 1;
                    }
                }
                Ok(Account {
                    id,
                    refresh,
                    refresh_key: key,
                    label: r.get(1)?,
                    weight: r.get(2)?,
                    enabled: r.get(3)?,
                    invalid: auth.is_none(),
                    duplicate,
                    expires: auth.as_ref().and_then(|a| a.expires),
                    auth,
                })
            })
            .map_err(|_| IO)?;
        let mut accounts = rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|_| IO)?;
        // Even the first copy must not spend a refresh token if saving the
        // rotated grant would fail the identity check against another file.
        for account in &mut accounts {
            if let Some(auth) = &account.auth {
                if account.refresh == "auto"
                    && (tokens[&Sha256::digest(&auth.token)] > 1
                        || account
                            .refresh_key
                            .as_ref()
                            .is_some_and(|key| refresh_counts[key] > 1)
                        || auth.identity.as_ref().is_some_and(|id| identities[id] > 1))
                {
                    account.refresh = "conflict";
                }
            }
        }
        Ok(accounts)
    }
    pub fn duplicate(&self, v: &Value) -> Result<Option<String>> {
        self.check_grant(v, None)
    }
    fn check_grant(&self, v: &Value, renewing: Option<&Value>) -> Result<Option<String>> {
        let c = credentials(v)?;
        let key = grant_key(v);
        if let Some(key) = &key {
            // Only the exchange that claimed this token may keep it.
            if renewing.is_none_or(|old| old["refresh_token"] != v["refresh_token"])
                && self.get(key)?.is_some()
            {
                return Err("refresh_failed");
            }
        }
        if c.refresh_at.is_none()
            && c.expires
                .is_some_and(|x| x <= chrono::Utc::now().timestamp())
        {
            return Err("expired");
        }
        let mut id = None;
        for account in self.accounts()? {
            let same_refresh = key.is_some() && account.refresh_key == key;
            let Some(auth) = account.auth else {
                if same_refresh {
                    return Err("duplicate");
                }
                continue;
            };
            if same_refresh
                && c.identity.is_some()
                && auth.identity.is_some()
                && auth.identity != c.identity
            {
                return Err("duplicate");
            }
            // An account match and a token match must never select different rows.
            let same_account = c.identity.is_some() && auth.identity == c.identity;
            if (same_refresh || same_account || auth.token == c.token)
                && id.replace(account.id).is_some()
            {
                return Err("duplicate");
            }
        }
        Ok(id)
    }
    pub fn add(&mut self, v: Value, replace: Option<&str>) -> Result<String> {
        let old = self.duplicate(&v)?;
        if old.as_deref() != replace {
            return Err("duplicate");
        }
        let id = old.unwrap_or_else(|| Uuid::new_v4().to_string());
        let path = self.file(&id)?;
        let tx = self.db.transaction().map_err(|_| IO)?;
        if replace.is_none() {
            tx.execute(
                "INSERT INTO accounts(id,label) VALUES (?,?)",
                params![
                    id,
                    bridge::auth::account_email(&v)
                        .unwrap_or_else(|| format!("Account {}", &id[..6]))
                ],
            )
            .map_err(|_| IO)?;
        }
        write_grant(&path, &v)?;
        tx.commit().map_err(|_| IO)?;
        Ok(id)
    }
    pub fn export_account(&self, id: &str, dest: &Path) -> Result<()> {
        let parent = dest.parent().ok_or(IO)?.canonicalize().map_err(|_| IO)?;
        if parent.starts_with(self.dir.canonicalize().map_err(|_| IO)?)
            || !dest
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            || dest
                .file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("auth.json"))
        {
            return Err("invalid_export_path");
        }
        let grant = read_json(&self.file(id)?)?;
        credentials(&grant)?;
        write_grant(dest, &grant)
    }
    pub fn save_refresh(&self, id: &str, previous: &Value, next: &Value) -> Result<()> {
        let path = self.file(id)?;
        if read_json(&path)? != *previous {
            return Err("stale");
        }
        if self
            .check_grant(next, Some(previous))?
            .is_some_and(|other| other != id)
        {
            return Err("duplicate");
        }
        write_grant(&path, next)
    }
    pub fn edit(&self, id: &str, label: &str, enabled: bool, weight: i32) -> Result<()> {
        if label.trim().is_empty()
            || label.encode_utf16().count() > 254
            || !(1..=100).contains(&weight)
        {
            return Err("invalid_account");
        }
        if self
            .db
            .execute(
                "UPDATE accounts SET label=?,enabled=?,weight=? WHERE id=?",
                params![label, enabled, weight, id],
            )
            .map_err(|_| IO)?
            != 1
        {
            return Err(IO);
        }
        Ok(())
    }
    pub fn remove(&mut self, id: &str) -> Result<()> {
        let path = self.file(id)?;
        let tx = self.db.transaction().map_err(|_| IO)?;
        if tx
            .execute("DELETE FROM accounts WHERE id=?", [id])
            .map_err(|_| IO)?
            != 1
        {
            return Err(IO);
        }
        if path.try_exists().map_err(|_| IO)? {
            fs::remove_file(path).map_err(|_| IO)?
        }
        tx.commit().map_err(|_| IO)
    }
}

fn grant_key(grant: &Value) -> Option<String> {
    grant["refresh_token"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .map(|_| refresh_key(grant))
}
pub fn refresh_key(grant: &Value) -> String {
    format!(
        "refresh:{:x}",
        Sha256::digest(grant["refresh_token"].to_string())
    )
}
