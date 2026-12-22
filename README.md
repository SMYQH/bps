# Smarter GPT

Smarter GPT is a Windows x64 desktop bridge for Codex. It accepts local Responses requests and opens a new BPS WebSocket for each generation. This is an independent project. BPS is an internal service. OAuth policies, model access and protocol behavior can change.

## Run

Install the NSIS package or extract the entire portable ZIP into a writable directory. Windows needs the Microsoft Edge WebView2 Runtime. Keep the portable marker and any bundled WebView2 loader alongside the executable.

1. Open **Accounts**. Use device authorization, the isolated WebView2 sign-in window, your default browser, a generated sign-in link or an authorized BPS OAuth JSON file. Confirm replacement when the same account is detected.
2. Check **Models**. Put your default model first. Adjust the allowed accounts and reasoning effort for each model. The initial list includes `gpt-6.2-sol`, `gpt-6.2-astra` and `gpt-6-luna`. Version 0.1.7 adds Luna once to unchanged default lists. Customized lists stay intact. Upstream access depends on your account.
3. Open **Settings** to configure the port, concurrency, optional Bearer key, upstream proxy, language and Windows startup. Stop the proxy before changing settings or models.
4. Select **Start proxy**. The default endpoint is `POST http://127.0.0.1:8790/v1/responses`. Use `http://127.0.0.1:8790/v1` as the client base URL.
5. Configure **Integrations**. Use **API test** to send a real prompt only when ready to consume account usage.

`GET /v1/models` lists the configured model IDs in order, with the default first. It uses the same local access checks and optional Bearer key as `POST /v1/responses`. Listing models does not contact BPS, check account eligibility or consume generation quota.

The proxy starts manually and reloads account files on each start. Closing the window keeps it in the tray. Exit from the tray or sidebar. During active requests you can wait up to 180 seconds, cancel requests or abandon the operation. Cancellation cannot undo upstream usage.

## API test conversations

Send with **Send request** or Ctrl+Enter. Each confirmed request uses the selected model and includes prior successful user and assistant messages in order. The session ID doubles as the local `prompt_cache_key` and stays the same when switching pages or models. **New conversation** resets both. Failed, cancelled and incomplete turns remain visible and are excluded from subsequent requests. Longer histories consume more input tokens.

After each turn, open **Raw request** or **Raw response** to inspect and copy the original messages. **Local HTTP** shows the request line, response status, headers, JSON and complete SSE body or error body. **Upstream WebSocket** shows the generation request and incoming text messages in order, including control events. Cancelled or interrupted requests show only the data captured so far. If the local proxy rejects a request before connecting, there is no upstream message.

These views are unredacted and can include the local Bearer key. Check before sharing. Conversation history and captured messages stay in memory until **New conversation** or app exit. Request logs retain their usual metadata and upstream errors independently.

## Browser sign-in

**Device code** displays the authorization URL and code together. Open or copy the link, then enter the code on the authorization page. If the service rejects the request before a code appears, check the upstream proxy in **Settings**.

The app defaults to `http://127.0.0.1:10808` for upstream requests when no settings file exists. Existing proxy and direct connection settings are preserved. To connect directly, select **Remove** beside **Upstream proxy URL** and save. The local Responses service still listens on port `8790` by default.

Select **Default browser** to generate a link and open it immediately, or **Generate link** to copy it or open it later. Complete authorization within 15 minutes. BPS redirects to its own HTTPS callback. Copy the entire redirect URL from the browser address bar, paste it into the masked field in Smarter GPT and select **Finish sign-in**. Keep both URLs private. If the redirect URL disappears, cancel and use **Device code** or **Isolated browser**.

The default browser uses its own network settings. Smarter GPT uses the configured proxy for token exchange. The PKCE verifier stays in Rust memory. Cancellation, timeout and successful submission invalidate the pending link in the app.

## Accounts and privacy

- Local authentication defaults to off. Other local processes can then use your accounts. The server only binds IPv4 loopback and rejects requests carrying browser origin headers.
- Credentials are plaintext JSON under `accounts`. The local key and upstream proxy live in `secrets.json`. The app restricts its data directory to the current Windows user. Copying that directory also copies credentials and full Codex configuration backups.
- Installed data lives under `%LOCALAPPDATA%\com.smyqh.smarter-gpt\data`. The uninstaller's data removal option deletes this directory, including credentials and Codex backups. Earlier development builds used `%LOCALAPPDATA%\Smarter GPT`. No automatic migration runs. Portable data lives in `data` beside the executable. Start with an empty folder. Keep the `.smarter-gpt` marker and the instance lock with the data. Startup rejects unrelated nonempty directories. If a configured key is missing, restore `secrets.json` from your backup.
- SQLite stores settings, account labels, request metadata and **unredacted upstream errors** in plaintext. Errors can contain sensitive content, credentials or identifiers. Review them before sharing. Logs and their error details expire after seven days. Clearing logs also clears error details and token totals. Missing upstream usage stays unknown.
- In **Request logs**, click an underlined result to view or copy the original WebSocket error event, early close reason or HTTP handshake status and response body. HTTP body capture stops at 16 MiB or three seconds and marks incomplete bodies. Failed handshake attempts appear in order, even if another account succeeds. The local HTTP API only returns the public error category. Successful generation content is excluded.
- **Uncached input** subtracts cache hits from total input. Hit rate divides the sum of reported cached tokens by the corresponding input tokens. Both metrics exclude requests without cache counts. An explicit zero counts as a miss when input is positive.
- **Token usage** estimates USD costs for the three built-in models using [Standard API text rates](https://developers.openai.com/api/docs/pricing) and [GPT-6.2 Astra pricing](https://developers.openai.com/api/docs/models/gpt-6.2-astra). The app prices each request before grouping by model, account or date. Requests above 272,000 input tokens use long-context rates. Estimates exclude separate cache write fees, tool charges and discounts. Actual BPS charges can differ. An asterisk marks totals that omit requests with unknown rates or incomplete token counts. A dash indicates no estimate.
- The database upgrades to schema version 2 on first launch. Version 0.1.1 cannot open the upgraded database. Back up the data directory before upgrading if you need to roll back.
- Paging through request logs pauses live updates. Select **Resume live** or change the filter to see new completions.
- Import flat BPS OAuth files with a top-level `access_token`, as shown in [oauth.example.json](oauth.example.json). Codex login files, nested `tokens` and mismatched OAuth client IDs are rejected. A declared lifetime requires a fixed acquisition time or an absolute expiry.
- New accounts use the full email address when available. Otherwise the app generates an account label. Reauthorizing an existing account preserves its label.
- On **Accounts**, select **Export OAuth JSON** for one account. Save the file outside the app data folder under a name such as `oauth.json`. The file includes plaintext credentials and may contain a refresh token. Keep it private.
- Matching account identities or access tokens require replacement confirmation. If an import matches two saved accounts, resolve the conflict before importing. When files contain identical tokens, only the first account can use that token.
- When available, the token subject and workspace ID together identify a member. If copied files share an identity, access token or refresh token, renewal pauses until you remove the duplicate. The app rejects imports with a pending, rotated or failed refresh token.
- Set a direct connection or an HTTP, HTTPS, SOCKS5 or SOCKS5H proxy. Browser sign-in supports direct access, HTTP or SOCKS5 without proxy credentials. Device authorization uses the app proxy for the OAuth requests and the default browser for manual approval.

### Automatic renewal

The desktop app is the only BPS service in this branch. To migrate an existing `oauth.json`, use **Accounts** and **Import OAuth JSON**. The app manages a private copy. Avoid sharing a refresh token between installations because the issuer can replace it on use.

**Auto-renewal** requires a refresh token, a known expiry and the BPS client ID in the file or access token. The running proxy checks enabled, nonduplicate accounts on startup and every 30 seconds. Renewal starts up to five minutes before expiry and respects `earliest_refresh_at`. An expired account can be imported with a renewable grant and becomes available after renewal.

The app saves the new credentials atomically before routing new requests. If the issuer omits a replacement refresh token, the existing one remains in use. A connection failure allows another attempt. A rejected or interrupted exchange can leave the old token unusable. The app records a fingerprint in SQLite to avoid replaying it. Sign in again if **Refresh failed** appears. Accounts marked **Manual renewal** require a new login when their access token expires.

## Routing and protocol

New sessions use smooth weighted round robin with weights from 1 to 100. The bridge recognizes `Session-Id`, `session_id` and `Thread-Id` in that order. Missing identifiers cause independent assignment. In-memory bindings expire after 30 idle minutes and are bounded to 16,384 sessions.

Existing sessions keep their account while eligible. Disabled, invalid, expired, cooling, full or model-ineligible accounts are skipped. A replacement becomes the preferred account. Each account defaults to four concurrent requests. The bridge can try another eligible account during the WebSocket handshake. It never retries after attempting to submit a generation.

The bridge uses a nonblank `prompt_cache_key` when supplied, otherwise it uses the session ID. Without either, the bridge omits the key. The upstream key is a hash scoped to the selected account and model. A first request can populate the cache with zero hits. Subsequent requests can reuse a matching prefix. The upstream service decides whether to reuse input. When local output validation fails, request logs show a fixed diagnostic category such as `invalid_output/unsupported_call`. These local failures exclude the original output event.

Disabling and re-enabling an account preserves its remaining cooldown in the running app. Replacing its access token clears the old cooldown.

After an upstream `request_rejected` error, that access token cools down for 60 seconds by default. A positive integer `retry_after` from upstream takes precedence, capped at seven days. **Accounts** shows the remaining time. Other eligible tokens remain available. If only rejected tokens qualify, the bridge returns HTTP 409 without opening a WebSocket. The token becomes eligible again automatically when the cooldown expires.

Send expanded history and set `stream` to true for SSE. Text, HTTPS images, client function and custom tools, and locally validated structured output are supported. The bridge never executes client tools. Hosted tools, base64 images and `previous_response_id` are unsupported. Use the models page to add the exact model IDs requested by clients.

The bridge cannot enforce `max_output_tokens`. Supplying a non-null limit returns HTTP 400 with `unsupported_max_output_tokens` before opening an upstream connection.

The bridge forwards the client's `context_management` array, including an empty array. Missing or null settings use a compaction threshold of 200,000 tokens. Native `update_plan` calls require one matching client function. The bridge normalizes step names and statuses and validates the result against the declared schema.

Historical `configuration_update` items support only `reasoning.effort` and optional `reasoning.mode` set to `standard`. Unsupported changes return HTTP 400. Historical tool updates may change a contract only when the tool name and namespace still match. The upstream tool catalog excludes client metadata. The bridge rejects unfinished calls in completed responses.

Structured answers are validated as a single JSON value across all final message parts. Tool turns can include progress text. Explicit `final_answer` messages still require validation on those turns. Until completion, response snapshots omit tool calls and withhold structured messages. Refusals retain their own event type.

## Codex

Direct mode previews the managed settings in `CODEX_HOME/config.toml` or the user's `.codex/config.toml`. Confirm to save a full backup, update the dedicated `smarter_gpt` provider and select the default model. Restore also replaces the entire file. Review conflict warnings first. With local authentication enabled, supply `SMARTER_GPT_API_KEY` to the Codex process. Restart Codex after applying changes.

Each configuration path has its own restore point. The preview warns when applying settings will remove an existing auth command, bearer token, Authorization headers or an OpenAI login requirement from `smarter_gpt`. The backup retains those settings. Other custom fields and comments are preserved. Restore rejects malformed records and backups from other paths. Older backups without a path remain in `backups` for manual recovery.

If the current TOML has syntax errors, **Preview restore** still works. Restoring saves the damaged file in `backups` for manual recovery and keeps the valid restore point selected.

CC Switch mode disables direct writes. Confirm that the provider is absent before importing. Complete confirmation and selection inside CC Switch. The deep link carries a placeholder. Enter any required local key directly in CC Switch. The [provider importer](https://github.com/farion1231/cc-switch/blob/main/src-tauri/src/deeplink/provider.rs) generates a new Codex provider ID. Edit existing entries there to update them. Reset the import guard only after cancellation or removal.

## Develop and verify

Use Windows x64, Rust stable with a native linker, WebView2, Node.js 24, pnpm 11 and PowerShell 7. Python 3.13 runs the source boundary check.

```powershell
pnpm install --frozen-lockfile
pnpm tauri dev
```

```powershell
pnpm test
pnpm exec playwright install chromium --only-shell
pnpm test:ui
pnpm build
cargo fmt --all --check
cargo test --workspace --locked
python scripts/check-standalone-boundary.py
pwsh -File scripts/package-windows.ps1
pwsh -File tests/release.ps1
```

Browser tests exercise all eight screens with synthetic Tauri commands and events. They cover English and Chinese at 1150 × 770 and 840 × 580. Optional checks with an installed Codex use an isolated temporary home and synthetic loopback servers.

```powershell
python tests/codex_probe.py
cargo test -p bridge --test responses installed_codex_roundtrip -- --ignored
```

### Local test with real BPS credentials

Both local tests import credentials into a temporary data directory, reopen the store, start the desktop proxy, make one real generation with the default model, check the response and request log, and stop the proxy. Each run consumes account usage. Normal test runs skip both. Even with `--ignored`, both exit before reading credentials when `CI` or `GITHUB_ACTIONS` is set.

For an existing BPS `oauth.json` at the repository root, run the following test. It skips when the file is absent. If renewal is due, it uses the desktop exchange and writes the renewed grant back to `oauth.json` atomically. Use a dedicated grant that no other instance refreshes.

```powershell
cargo test -p smarter-gpt --locked local_oauth_roundtrip -- --ignored --nocapture
```

To test without exchanging the refresh token, copy `.env.example` to `.env` at the repository root. Set `AT` to a valid BPS access token and `RT` to its refresh token. Both tokens stay in the temporary account file and only the access token goes upstream. Git ignores `.env` and `oauth.json`.

```powershell
cargo test -p smarter-gpt --locked local_bps_roundtrip -- --ignored
```

## Release

The packaging script builds the current-user NSIS installer and portable ZIP in `release`. Packaging starts from an explicit file list. Use a clean release directory for each build.

Tagged builds publish the installer and portable ZIP to GitHub Releases. Starting in v0.1.6, the installed public build reads the installer's SHA-256 digest and size from the GitHub Releases API over HTTPS. It verifies the downloaded file against both values before stopping the proxy or launching the installer. Download and install v0.1.6 manually if you use an older installed public build. Portable builds check GitHub Releases and open the download page.

Custom builds can use signed updates by supplying `SMARTER_GPT_UPDATE_PUBKEY`, `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` through the release environment. Keep the private key outside the repository. A signed build also produces `latest.json` and the installer signature. Publish both files with the installer for signed clients. Update signatures are separate from Windows Authenticode signing.
