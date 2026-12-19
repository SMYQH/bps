# Integration checks
Codex CLI 0.177.3 on Windows x64 sent POST /v1/responses, Session-Id and Thread-Id. Each isolated run completed from synthetic SSE with one request. Authorization was present only with env_key. Reproduce with python tests/codex_probe.py. No upstream account required.
CC Switch was not registered on this host. Session forwarding, import confirmation and repeat import remain unverified. The provider import API accepts a nonempty apiKey. Never send a credential through this URL.

The installed_codex_roundtrip Rust test uses the real Codex executable with a synthetic Bearer key and private temporary CODEX_HOME. The client completed through the Rust HTTP bridge and a mock WebSocket upstream. The mock server delivered a fixed assistant message. No generation reached BPS.

The CC Switch import implementation assigns a timestamped ID to Codex providers. The UI displays the last attempted import and directs edits to CC Switch. It never reads the CC Switch database.
