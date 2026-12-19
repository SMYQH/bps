use bridge::{
    auth::{credentials, Credentials},
    Result,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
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
        local.join("Smarter GPT")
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
    Ok(())
}
pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    regular(path)?;
    let mut f = tempfile::NamedTempFile::new_in(path.parent().ok_or(IO)?).map_err(|_| IO)?;
    f.write_all(bytes).map_err(|_| IO)?;
    f.as_file().sync_all().map_err(|_| IO)?;
    f.persist(path).map_err(|_| IO)?;
    Ok(())
}
pub fn read_json(path: &Path) -> Result<Value> {
    regular(path)?;
    if fs::metadata(path).map_err(|_| IO)?.len() > 2 * 1024 * 1024 {
        return Err("invalid_oauth");
    }
    serde_json::from_slice(&fs::read(path).map_err(|_| IO)?).map_err(|_| "invalid_json")
}
#[derive(Default, Deserialize, Serialize, Clone)]
pub struct Secrets {
    pub key: String,
    pub proxy: String,
}
#[derive(Serialize, Clone)]
pub struct Account {
    pub id: String,
    pub label: String,
    pub weight: i32,
    pub enabled: bool,
    pub expires: Option<i64>,
    pub invalid: bool,
    #[serde(skip)]
    pub auth: Option<Credentials>,
}
pub struct Store {
    pub db: Connection,
    pub dir: PathBuf,
    _lock: fs::File,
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
        if version > 1 {
            return Err(IO);
        }
        db.execute_batch(include_str!("../migrations/001_init.sql"))
            .map_err(|_| IO)?;
        let store = Self {
            db,
            dir,
            _lock: lock,
        };
        store.secrets()?;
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
        if !path.try_exists().map_err(|_| IO)? {
            return Ok(Secrets::default());
        }
        serde_json::from_value(read_json(&path)?).map_err(|_| IO)
    }
    pub fn save_secrets(&self, s: &Secrets) -> Result<()> {
        atomic(
            &self.dir.join("secrets.json"),
            &serde_json::to_vec_pretty(s).map_err(|_| IO)?,
        )
    }
    pub fn get(&self, key: &str) -> Result<Option<String>> {
        self.db
            .query_row("SELECT value FROM settings WHERE key=?", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|_| IO)
    }
    pub fn set(&self, key: &str, value: &str) -> Result<()> {
        self.db
            .execute("INSERT OR REPLACE INTO settings VALUES (?,?)", [key, value])
            .map_err(|_| IO)?;
        Ok(())
    }
    fn file(&self, id: &str) -> Result<PathBuf> {
        let id = Uuid::parse_str(id).map_err(|_| IO)?;
        Ok(self.dir.join("accounts").join(format!("{id}.json")))
    }
    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut stmt = self
            .db
            .prepare("SELECT id,label,weight,enabled FROM accounts ORDER BY rowid")
            .map_err(|_| IO)?;
        let rows = stmt
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let auth = self
                    .file(&id)
                    .and_then(|p| read_json(&p))
                    .and_then(|v| credentials(&v))
                    .ok();
                Ok(Account {
                    id,
                    label: r.get(1)?,
                    weight: r.get(2)?,
                    enabled: r.get(3)?,
                    invalid: auth.is_none(),
                    expires: auth.as_ref().and_then(|a| a.expires),
                    auth,
                })
            })
            .map_err(|_| IO)?;
        rows.collect::<rusqlite::Result<_>>().map_err(|_| IO)
    }
    pub fn duplicate(&self, v: &Value) -> Result<Option<String>> {
        let c = credentials(v)?;
        if c.expires
            .is_some_and(|x| x <= chrono::Utc::now().timestamp())
        {
            return Err("expired");
        }
        Ok(self
            .accounts()?
            .into_iter()
            .find(|a| a.auth.as_ref().is_some_and(|x| x.identity == c.identity))
            .map(|a| a.id))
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
                params![id, format!("Account {}", &id[..6])],
            )
            .map_err(|_| IO)?;
        }
        atomic(&path, &serde_json::to_vec_pretty(&v).map_err(|_| IO)?)?;
        tx.commit().map_err(|_| IO)?;
        Ok(id)
    }
    pub fn edit(&self, id: &str, label: &str, enabled: bool, weight: i32) -> Result<()> {
        if label.trim().is_empty() || label.len() > 120 || !(1..=100).contains(&weight) {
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
