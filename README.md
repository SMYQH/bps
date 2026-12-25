# Smarter GPT

解决 ChatGPT Codex 降智问题的临时但有效的方案。

## 运行

安装 NSIS 包，或将整个便携 ZIP 解压到可写目录。

## 请求日志

点击 **ok · 详情**，可分别查看请求和最终响应。请求参数与 JSON 内容分开显示，支持 JSON 解析、语法高亮。

所有账号和模型合计保留最近 **20 条**成功请求的详细响应。日志和上游错误保留 7 天。

## 登录

默认使用 `http://127.0.0.1:10808` 作为上游请求代理，需要变更请自行移除或设置。

## 开发与验证

使用 Windows x64、带原生链接器的 Rust stable、WebView2、Node.js 24、pnpm 11 和 PowerShell 7。Python 3.13 运行源边界检查。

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

Browser tests 使用合成的 Tauri 命令和事件测试全部八个屏幕。它们覆盖英文和中文，在 1150 × 770 和 840 × 580 下。使用已安装 Codex 的可选检查使用隔离的临时 home 和合成回环服务器。

```powershell
python tests/codex_probe.py
cargo test -p bridge --test responses installed_codex_roundtrip -- --ignored
```

### 使用真实凭据的本地测试

两个本地测试都将凭据导入临时数据目录，重新打开存储，启动桌面代理，使用默认模型进行一次真实生成，检查响应和请求日志，然后停止代理。每次运行都会消耗账户用量。正常测试运行会跳过两者。即使使用 `--ignored`，当设置 `CI` 或 `GITHUB_ACTIONS` 时，两者都会在读取凭据前退出。

对于仓库根目录现有的 BPS `oauth.json`，运行以下测试。文件缺失时跳过。如果到期需要续期，它使用桌面交换并将续期后的授权原子写回 `oauth.json`。使用没有其他实例刷新的专用授权。若写回时文件被占用，新凭据保存在同目录的 `oauth.json.renewing`。解除占用后重跑测试会先恢复凭据。请妥善保护两个文件，切勿提交。

```powershell
cargo test -p smarter-gpt --locked local_oauth_roundtrip -- --ignored --nocapture
```

要在不交换 refresh token 的情况下测试，将 `.env.example` 复制到仓库根目录的 `.env`。将 `AT` 设为有效的 BPS access token，将 `RT` 设为其 refresh token。两个 token 都保留在临时账户文件中，只有 access token 发往上游。Git 默认已经忽略 `.env` 和 `oauth.json`。

```powershell
cargo test -p smarter-gpt --locked local_bps_roundtrip -- --ignored
```
