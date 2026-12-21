use super::*;
use sha2::{Digest, Sha256};
use std::{io::Write, path::Path, process::Command, time::Duration};
use tauri_plugin_updater::UpdaterExt;
const KEY: Option<&str> = option_env!("SMARTER_GPT_UPDATE_PUBKEY");
const FEED: &str = "https://github.com/SMYQH/bps/releases/latest/download/latest.json";
const GITHUB_RELEASE: &str = "https://api.github.com/repos/SMYQH/bps/releases/latest";
const INSTALLER: &str = "Smarter-GPT-x64-setup.exe";
const MAX_INSTALLER_SIZE: u64 = 100 * 1024 * 1024;
static INSTALLING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn uses_signed_updates(portable: bool, key: Option<&str>) -> bool {
    !portable && key.is_some_and(|s| !s.trim().is_empty())
}
async fn latest(app: &tauri::AppHandle) -> Result<Option<tauri_plugin_updater::Update>> {
    app.updater_builder()
        .endpoints(vec![FEED.parse().unwrap()])
        .map_err(|_| "update_error")?
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|_| "update_error")?
        .check()
        .await
        .map_err(|_| "update_error")
}

fn github_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .https_only(true)
        .user_agent("Smarter-GPT")
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "update_error")
}

async fn github_release(client: &reqwest::Client) -> Result<Option<Value>> {
    let response = client
        .get(GITHUB_RELEASE)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| "update_error")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    response
        .error_for_status()
        .map_err(|_| "update_error")?
        .json()
        .await
        .map(Some)
        .map_err(|_| "update_error")
}

fn release_version(release: &Value) -> Result<semver::Version> {
    let tag = release["tag_name"]
        .as_str()
        .and_then(|tag| tag.strip_prefix('v'))
        .ok_or("update_error")?;
    semver::Version::parse(tag).map_err(|_| "update_error")
}

struct InstallerAsset {
    size: u64,
    sha256: String,
}

fn installer_asset(release: &Value) -> Result<InstallerAsset> {
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|asset| asset["name"] == INSTALLER))
        .filter(|asset| asset["state"] == "uploaded")
        .ok_or("update_asset")?;
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX_INSTALLER_SIZE).contains(n))
        .ok_or("update_asset")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("update_checksum")?;
    Ok(InstallerAsset {
        size,
        sha256: digest.to_ascii_lowercase(),
    })
}

async fn download_installer(
    client: &reqwest::Client,
    url: &str,
    asset: &InstallerAsset,
    dir: &Path,
) -> Result<tempfile::TempPath> {
    let mut response = client
        .get(url)
        .timeout(Duration::from_secs(180))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "update_download")?;
    if response
        .content_length()
        .is_some_and(|size| size != asset.size)
    {
        return Err("update_checksum");
    }
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|_| "update_download")?;
    let mut hash = Sha256::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| "update_download")? {
        received += chunk.len() as u64;
        if received > asset.size {
            return Err("update_checksum");
        }
        file.write_all(&chunk).map_err(|_| "update_download")?;
        hash.update(&chunk);
    }
    if received != asset.size || format!("{:x}", hash.finalize()) != asset.sha256 {
        return Err("update_checksum");
    }
    Ok(file.into_temp_path())
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle, d: State<'_, Desktop>) -> Result<Option<String>> {
    if uses_signed_updates(d.portable, KEY) {
        return Ok(latest(&app).await?.map(|u| u.version));
    }
    let Some(release) = github_release(&github_client()?).await? else {
        return Ok(None);
    };
    let version = release_version(&release)?;
    if version <= app.package_info().version {
        return Ok(None);
    }
    if !d.portable {
        installer_asset(&release)?;
    }
    Ok(Some(version.to_string()))
}
#[tauri::command]
pub async fn finish(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    version: Option<String>,
    force: bool,
) -> Result<()> {
    if let Some(version) = version {
        let _install = INSTALLING.try_lock().map_err(|_| "busy")?;
        if d.portable {
            return Err("portable_update");
        }
        if uses_signed_updates(false, KEY) {
            let update = latest(&app)
                .await?
                .filter(|u| u.version == version && u.download_url.scheme() == "https")
                .ok_or("stale")?;
            let bytes = update
                .download(|_, _| {}, || {})
                .await
                .map_err(|_| "signature")?;
            d.stop(force).await?;
            return update.install(bytes).map_err(|_| "update_error");
        }
        let client = github_client()?;
        let release = github_release(&client).await?.ok_or("stale")?;
        let latest = release_version(&release)?;
        if latest <= app.package_info().version || latest.to_string() != version {
            return Err("stale");
        }
        let asset = installer_asset(&release)?;
        let url = format!("https://github.com/SMYQH/bps/releases/download/v{latest}/{INSTALLER}");
        let dir = d.store.lock().unwrap().dir.clone();
        let verified = download_installer(&client, &url, &asset, &dir).await?;
        let installer = dir.join("update-setup.exe");
        verified
            .persist(&installer)
            .map_err(|_| "update_download")?;
        d.stop(force).await?;
        Command::new(&installer)
            .args(["/P", "/UPDATE", "/R"])
            .spawn()
            .map_err(|_| "update_install")?;
        app.exit(0);
    } else {
        d.stop(force).await?;
        app.exit(0);
    }
    Ok(())
}

#[cfg(test)]
mod github_tests {
    use super::*;

    fn asset() -> Value {
        json!({
            "name": "Smarter-GPT-x64-setup.exe",
            "state": "uploaded",
            "size": 3,
            "digest": "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        })
    }

    #[test]
    fn installer_metadata_requires_an_uploaded_installer_with_sha256() {
        let valid = asset();
        let mut no_digest = valid.clone();
        no_digest["digest"] = Value::Null;
        let mut wrong_name = valid.clone();
        wrong_name["name"] = json!("Smarter-GPT-x64-portable.zip");
        let mut pending = valid.clone();
        pending["state"] = json!("starter");
        let mut oversized = valid.clone();
        oversized["size"] = json!(u64::MAX);

        assert!(installer_asset(&json!({"assets":[valid]})).is_ok());
        for bad in [no_digest, wrong_name, pending, oversized] {
            assert!(installer_asset(&json!({"assets":[bad]})).is_err());
        }
    }

    #[tokio::test]
    async fn installer_download_verifies_bytes_and_discards_bad_files() {
        for (body, valid) in [
            ("abc", true),
            ("xbc", false),
            ("ab", false),
            ("abcd", false),
        ] {
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
                .await
                .unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let router =
                axum::Router::new().route("/", axum::routing::get(move || async move { body }));
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let dir = tempfile::tempdir().unwrap();
            let expected = installer_asset(&json!({"assets":[asset()]})).unwrap();

            let result =
                download_installer(&reqwest::Client::new(), &url, &expected, dir.path()).await;

            if valid {
                let path = result.unwrap();
                assert_eq!(std::fs::read(&*path).unwrap(), b"abc");
            } else {
                assert_eq!(result.unwrap_err(), "update_checksum");
            }
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
            server.abort();
        }
    }

    #[tokio::test]
    #[ignore = "downloads the current public GitHub installer without running it"]
    async fn public_github_installer_matches_digest() {
        let client = github_client().unwrap();
        let release = github_release(&client).await.unwrap().unwrap();
        let version = release_version(&release).unwrap();
        let asset = installer_asset(&release).unwrap();
        let url = format!("https://github.com/SMYQH/bps/releases/download/v{version}/{INSTALLER}");
        let dir = tempfile::tempdir().unwrap();

        let verified = download_installer(&client, &url, &asset, dir.path())
            .await
            .unwrap();
        assert!(verified.is_file());
        println!("Verified v{version} installer ({} bytes)", asset.size);
    }
}
