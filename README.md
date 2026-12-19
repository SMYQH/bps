# Smarter GPT

Smarter GPT is a Windows x64 desktop bridge for Codex. It accepts local Responses requests and opens a new BPS WebSocket for each generation. This is an independent project. BPS is an internal service. OAuth policies, model access and protocol behavior can change.

## Run

Install the NSIS package or extract the entire portable ZIP into a writable directory. Windows needs the Microsoft Edge WebView2 Runtime. Keep the portable marker and any bundled WebView2 loader alongside the executable.

1. Open **Accounts**. Use device authorization, the isolated WebView2 sign-in window, your default browser, a generated sign-in link or an authorized BPS OAuth JSON file. Sign in again to renew expired credentials. Confirm replacement when the same account is detected.
2. Check **Models**. Put your default model first. Adjust the allowed accounts and reasoning effort for each model. The initial model IDs are examples from this repository. Upstream access depends on your account.
3. Open **Settings** to configure the port, concurrency, optional Bearer key, upstream proxy, language and Windows startup. Stop the proxy before changing settings or models.
4. Select **Start proxy**. The default endpoint is `POST http://127.0.0.1:8790/v1/responses`. Use `http://127.0.0.1:8790/v1` as the client base URL.
5. Configure **Integrations**. Use **API test** to send a real prompt only when ready to consume account usage.

The proxy starts manually. Closing the window keeps it in the tray. Exit from the tray or sidebar. During active requests you can wait, cancel requests or abandon the operation. Cancellation cannot undo upstream usage.

## Browser sign-in

Select **Default browser** to generate a link and open it immediately, or **Generate link** to copy it or open it later. Complete authorization within 15 minutes. BPS redirects to its own HTTPS callback. Copy the entire redirect URL from the browser address bar, paste it into the masked field in Smarter GPT and select **Finish sign-in**. Keep both URLs private. If the redirect URL disappears, cancel and use **Device code** or **Isolated browser**.

The default browser uses its own network settings. Smarter GPT uses the configured proxy for token exchange. The PKCE verifier stays in Rust memory. Cancellation, timeout and successful submission invalidate the pending link in the app.

## Accounts and privacy

- Local authentication defaults to off. Other local processes can then use your accounts. The server only binds IPv4 loopback and rejects requests carrying browser origin headers.
- Credentials are plaintext JSON under `accounts`. The local key and upstream proxy live in `secrets.json`. The app restricts its data directory to the current Windows user. Copying that directory also copies credentials and full Codex configuration backups.
- Installed data lives under `%LOCALAPPDATA%\Smarter GPT`. Portable data lives in `data` beside the executable. Each directory has its own instance lock. A failed directory check stops startup.
- SQLite stores settings, account labels and request metadata. Logs expire after seven days. Clearing logs also clears token totals. Missing upstream usage stays unknown. Prompts, responses and session identifiers are excluded from request logs.
- No automatic token refresh. The app never imports Codex login state. Use the separate BPS credential format shown in [oauth.example.json](oauth.example.json). A declared lifetime requires a fixed acquisition time or an absolute expiry.
- Set a direct connection or an HTTP, HTTPS, SOCKS5 or SOCKS5H proxy. Browser sign-in supports direct access, HTTP or SOCKS5 without proxy credentials. Device authorization uses the app proxy for the OAuth requests and the default browser for manual approval.

## Routing and protocol

New sessions use smooth weighted round robin with weights from 1 to 100. The bridge recognizes `Session-Id`, `session_id` and `Thread-Id` in that order. Missing identifiers cause independent assignment. In-memory bindings expire after 30 idle minutes and are bounded to 16,384 sessions.

Existing sessions keep their account while eligible. Disabled, invalid, expired, cooling, full or model-ineligible accounts are skipped. A replacement becomes the preferred account. Each account defaults to four concurrent requests. The bridge can try another eligible account during the WebSocket handshake. It never retries after attempting to submit a generation.

Send expanded history and set `stream` to true for SSE. Text, HTTPS images, client function and custom tools, and locally validated structured output are supported. The bridge never executes client tools. Hosted tools, base64 images and `previous_response_id` are unsupported. Use the models page to add the exact model IDs requested by clients.

## Codex

Direct mode previews the managed settings in `CODEX_HOME/config.toml` or the user's `.codex/config.toml`. Confirm to save a full backup, update the dedicated `smarter_gpt` provider and select the default model. Restore also replaces the entire file. Review conflict warnings first. With local authentication enabled, supply `SMARTER_GPT_API_KEY` to the Codex process. Restart Codex after applying changes.

CC Switch mode disables direct writes. Confirm that the provider is absent before importing. Complete confirmation and selection inside CC Switch. The deep link carries a placeholder. Enter any required local key directly in CC Switch. The [provider importer](https://github.com/farion1231/cc-switch/blob/main/src-tauri/src/deeplink/provider.rs) generates a new Codex provider ID. Edit existing entries there to update them. Reset the import guard only after cancellation or removal.

## Develop and verify

Use Windows x64, Rust stable with a native linker, WebView2, Node.js 24, pnpm 11 and PowerShell 7. Python 3.13 runs the source boundary check. The desktop build, CI and release packages are independent of Go. Existing Go sources and old launcher scripts are retained as protocol references.

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

```powershell
pnpm test
pnpm build
cargo fmt --all --check
cargo test --workspace --locked
python scripts/check-standalone-boundary.py
pwsh -File scripts/package-windows.ps1
pwsh -File tests/release.ps1
```

Optional checks with an installed Codex use an isolated temporary home and synthetic loopback servers.

```powershell
python tests/codex_probe.py
cargo test -p bridge --test responses installed_codex_roundtrip -- --ignored
```

## Release

The packaging script builds the current-user NSIS installer and portable ZIP in `release`. Packaging starts from an explicit file list. Use a clean release directory for each build.

For production updates, supply `SMARTER_GPT_UPDATE_PUBKEY`, `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` through the release environment. Keep the private key outside the repository. A signed build also produces `latest.json` and the installer signature. Release files must retain their names under the matching `v<version>` tag in `SMYQH/bps`. The workflow uploads build artifacts only. Publishing is separate.

The installed build verifies the download before installation. Builds without a public key disable in-app installation. Portable builds check GitHub Releases and offer the download page. Update signatures are separate from Windows Authenticode signing.
