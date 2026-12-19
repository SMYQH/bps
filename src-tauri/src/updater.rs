use super::*;
use tauri_plugin_updater::UpdaterExt;
const KEY: Option<&str> = option_env!("SMARTER_GPT_UPDATE_PUBKEY");
const FEED: &str = "https://github.com/SMYQH/bps/releases/latest/download/latest.json";
pub fn can_install(portable: bool, key: Option<&str>) -> bool {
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
#[tauri::command]
pub async fn check_update(app: tauri::AppHandle, d: State<'_, Desktop>) -> Result<Option<String>> {
    if d.portable {
        let response = reqwest::Client::new()
            .get("https://api.github.com/repos/SMYQH/bps/releases/latest")
            .header("User-Agent", "Smarter-GPT")
            .timeout(std::time::Duration::from_secs(15))
            .send()
            .await
            .map_err(|_| "update_error")?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        let v: Value = response
            .error_for_status()
            .map_err(|_| "update_error")?
            .json()
            .await
            .map_err(|_| "update_error")?;
        let version = semver::Version::parse(
            v["tag_name"]
                .as_str()
                .ok_or("update_error")?
                .trim_start_matches('v'),
        )
        .map_err(|_| "update_error")?;
        return Ok((version > app.package_info().version).then(|| version.to_string()));
    }
    if !can_install(false, KEY) {
        return Err("unsigned");
    }
    Ok(latest(&app).await?.map(|u| u.version))
}
#[tauri::command]
pub async fn finish(
    app: tauri::AppHandle,
    d: State<'_, Desktop>,
    version: Option<String>,
    force: bool,
) -> Result<()> {
    if let Some(version) = version {
        if !can_install(d.portable, KEY) {
            return Err("unsigned");
        }
        let update = latest(&app)
            .await?
            .filter(|u| u.version == version && u.download_url.scheme() == "https")
            .ok_or("stale")?;
        let bytes = update
            .download(|_, _| {}, || {})
            .await
            .map_err(|_| "signature")?;
        d.stop(force).await?;
        update.install(bytes).map_err(|_| "update_error")?;
    } else {
        d.stop(force).await?;
        app.exit(0);
    }
    Ok(())
}
