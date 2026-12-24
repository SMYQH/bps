pub mod auth;
pub type Result<T> = std::result::Result<T, &'static str>;
pub fn random_id() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
pub fn client(proxy: &str) -> Result<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .no_proxy()
        .http1_only()
        .retry(reqwest::retry::never())
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(20));
    if !proxy.is_empty() {
        let url = reqwest::Url::parse(proxy).map_err(|_| "invalid_proxy")?;
        // hyper-util silently skips proxies it cannot parse as HTTP URIs.
        if !matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
            || url.host().is_none()
            || url.as_str().parse::<axum::http::Uri>().is_err()
        {
            return Err("invalid_proxy");
        }
        b = b.proxy(reqwest::Proxy::all(url).map_err(|_| "invalid_proxy")?);
    }
    b.build().map_err(|_| "invalid_proxy")
}
mod http;
pub mod protocol;
pub mod scheduler;
pub use http::*;
