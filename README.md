# Smarter GPT

Smarter GPT 是 Codex 的 Windows x64 桌面桥接程序。

## 运行

安装 NSIS 包，或将整个便携 ZIP 解压到可写目录。

1. 打开 **Accounts**。使用设备授权、隔离的 WebView2 登录窗口、默认浏览器、生成的登录链接或已授权的 BPS OAuth JSON 文件。检测到同一账户时确认替换。
2. 检查 **Models**。将默认模型放在首位。调整每个模型允许的账户和推理强度。初始列表包括 `gpt-6.2-sol`、`gpt-6.2-astra` 和 `gpt-6-luna`。
3. 打开 **Settings** 配置端口、并发、可选 Bearer key、上游代理、语言和 Windows 启动。更改设置或模型前请停止代理。
4. 选择 **Start proxy**。默认端点是 `POST http://127.0.0.1:8790/v1/responses`。使用 `http://127.0.0.1:8790/v1` 作为客户端 base URL。
5. 配置 **Integrations**。使用 **API test** 发送真实提示，仅在准备好消耗账户用量时使用。

`GET /v1/models` 按顺序列出已配置的模型 ID，默认模型在前。它使用与 `POST /v1/responses` 相同的本地访问检查和可选 Bearer key。

## 请求日志

点击 **ok · 详情**，可分别查看请求和最终响应。请求参数与 JSON 内容分开显示，支持 JSON 解析、语法高亮、查看原文和复制。重试成功时，也可查看之前的上游错误。

所有账号和模型合计保留最近 **20 条**成功请求的详情，按请求开始时间排序，包含 API 测试。成功详情只保存请求正文和最终响应，不保存 HTTP 请求头或流式中间事件。超出 20 条后，较早请求的统计数据仍会保留。

日志和上游错误保留 7 天。请求、响应和上游错误以明文保存在本地，分享前请检查敏感信息。**新对话**不会删除请求日志。点击请求日志中的 **清空** 可删除全部日志、详情和用量统计。

## 浏览器登录

**Device code** 同时显示授权 URL 和代码。打开或复制链接，然后在授权页面输入代码。如果服务在代码出现前拒绝请求，请检查 **Settings** 中的上游代理。

当不存在设置文件时，应用默认使用 `http://127.0.0.1:10808` 作为上游请求代理。现有代理和直连设置会保留。要直接连接，选择 **Upstream proxy URL** 旁的 **Remove** 并保存。本地 Responses 服务仍默认监听端口 `8790`。

选择 **Default browser** 生成链接并立即打开，或选择 **Generate link** 复制链接或稍后打开。请在 15 分钟内完成授权。BPS 重定向到自己的 HTTPS 回调。从浏览器地址栏复制整个重定向 URL，粘贴到 Smarter GPT 的掩码字段中，并选择 **Finish sign-in**。请保持两个 URL 私密。如果重定向 URL 消失，取消并使用 **Device code** 或 **Isolated browser**。

默认浏览器使用自己的网络设置。Smarter GPT 使用配置的代理进行 token 交换。PKCE verifier 保留在 Rust 内存中。取消、超时和成功提交都会使应用中待处理的链接失效。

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

### 使用真实 BPS 凭据的本地测试

两个本地测试都将凭据导入临时数据目录，重新打开存储，启动桌面代理，使用默认模型进行一次真实生成，检查响应和请求日志，然后停止代理。每次运行都会消耗账户用量。正常测试运行会跳过两者。即使使用 `--ignored`，当设置 `CI` 或 `GITHUB_ACTIONS` 时，两者都会在读取凭据前退出。

对于仓库根目录现有的 BPS `oauth.json`，运行以下测试。文件缺失时跳过。如果到期需要续期，它使用桌面交换并将续期后的授权原子写回 `oauth.json`。使用没有其他实例刷新的专用授权。

```powershell
cargo test -p smarter-gpt --locked local_oauth_roundtrip -- --ignored --nocapture
```

要在不交换 refresh token 的情况下测试，将 `.env.example` 复制到仓库根目录的 `.env`。将 `AT` 设为有效的 BPS access token，将 `RT` 设为其 refresh token。两个 token 都保留在临时账户文件中，只有 access token 发往上游。Git 忽略 `.env` 和 `oauth.json`。

```powershell
cargo test -p smarter-gpt --locked local_bps_roundtrip -- --ignored
```

## 发布

打包脚本在 `release` 中构建当前用户 NSIS 安装程序和便携 ZIP。打包从显式文件列表开始。每次构建使用干净的 release 目录。

自定义构建可以通过发布环境提供 `SMARTER_GPT_UPDATE_PUBKEY`、`TAURI_SIGNING_PRIVATE_KEY` 和 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` 来使用签名更新。将私钥保存在仓库之外。
