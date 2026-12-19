use super::storage::*;
use serde_json::json;
use tempfile::tempdir;
#[test]
fn portable_never_falls_back() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    std::fs::write(path.join("data"), "blocked").unwrap();
    assert!(Store::open(root(path, path, true)).is_err());
    assert!(!path.join("Smarter GPT").exists());
}
#[test]
fn failed_write_preserves_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("demo");
    atomic(&path, b"original").unwrap();
    let lock =
        std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), 1)
            .open(&path)
            .unwrap();
    assert!(atomic(&path, b"next").is_err());
    drop(lock);
    assert_eq!(std::fs::read(path).unwrap(), b"original");
}
#[test]
fn duplicate_requires_confirmation() {
    let dir = tempdir().unwrap();
    let mut s = Store::open(dir.path().to_owned()).unwrap();
    let v = json!({"access_token":"synthetic-token","account_id":"unique"});
    let id = s.add(v.clone(), None).unwrap();
    assert!(s.add(v.clone(), None).is_err());
    assert_eq!(s.add(v, Some(&id)).unwrap(), id);
    assert_eq!(s.accounts().unwrap().len(), 1);
    assert!(!serde_json::to_string(&s.accounts().unwrap())
        .unwrap()
        .contains("synthetic-token"));
    drop(s);
    assert!(
        !String::from_utf8_lossy(&std::fs::read(dir.path().join("smarter-gpt.db")).unwrap())
            .contains("synthetic-token")
    );
}

#[test]
fn interrupted_import_recovers_disabled_without_touching_bad_data() {
    let dir = tempdir().unwrap();
    let path = dir.path();
    let id = uuid::Uuid::new_v4();
    std::fs::create_dir(path.join("accounts")).unwrap();
    let file = path.join("accounts").join(format!("{id}.json"));
    std::fs::write(&file, r#"{"access_token":"synthetic"}"#).unwrap();
    let s = Store::open(path.to_owned()).unwrap();
    let rows = s.accounts().unwrap();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].enabled);
    std::fs::write(&file, "broken").unwrap();
    assert!(s.accounts().unwrap()[0].invalid);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "broken")
}
#[test]
fn broken_database_never_replaced() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("smarter-gpt.db");
    std::fs::write(&path, b"bad data").unwrap();
    assert!(Store::open(dir.path().into()).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"bad data");
}
