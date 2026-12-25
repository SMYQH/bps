export function locale(preference: string, system: string) {
  return preference === "system"
    ? system.startsWith("zh")
      ? "zh"
      : "en"
    : preference;
}
export const errors: Record<string, [string, string]> = {
  missing_key: [
    "Restore secrets.json to use the configured API key.",
    "请恢复 secrets.json 以使用已配置的 API 密钥。",
  ],
  storage_error: ["Could not read or write local data.", "无法读写本地数据。"],
  detail_expired: [
    "These request details have expired.",
    "该请求的详情已过期。",
  ],
  invalid_export_path: [
    "Save a .json file outside the app data folder. Choose a name other than auth.json.",
    "请在应用数据目录外保存 .json 文件，文件名不能为 auth.json。",
  ],
  port_busy: [
    "Port is busy. Select another in Settings.",
    "端口被占用，请在设置中更改。",
  ],
  invalid_key: [
    "Use printable ASCII without spaces for the API key.",
    "密钥应使用不含空格的可打印 ASCII 字符。",
  ],
  oauth_timeout: ["Login timed out.", "登录超时。"],
  device_code_rejected: [
    "The service rejected the device code request. Check the upstream proxy URL in Settings.",
    "设备码申请被拒绝。请检查“设置”中的上游代理地址。",
  ],
  prompt_failed: [
    "Could not display the sign-in link. Start sign-in again.",
    "无法显示登录链接，请重新发起登录。",
  ],
  invalid_callback: [
    "Paste the full redirect URL for this login. The link is still active.",
    "请粘贴本次登录的完整回调地址。当前登录链接仍然有效。",
  ],
  link_expired: [
    "This sign-in link is no longer active. Generate a new one.",
    "此登录链接已失效，请重新生成。",
  ],
  open_browser_failed: [
    "Could not open the default browser. Copy the link to sign in.",
    "无法打开默认浏览器。请复制链接登录。",
  ],
  copy_link_failed: [
    "Select the link and press Ctrl+C to copy it.",
    "请选择链接并按 Ctrl+C 复制。",
  ],
  oauth_rejected: ["Authorization rejected.", "授权被拒绝。"],
  rotation_unsaved: [
    "Renewed credentials are still in memory. Check disk space and file permissions, then try exiting again.",
    "续期凭据尚未写入磁盘。请检查磁盘空间和文件权限，然后重新退出。",
  ],
  refresh_failed: ["Refresh failed. Sign in again.", "续期失败，请重新登录。"],
  oauth_network: [
    "Cannot reach OAuth service. Check proxy settings.",
    "无法连接授权服务，请检查代理设置。",
  ],
  invalid_json: ["Invalid JSON.", "JSON 格式无效。"],
  invalid_oauth: [
    "Use a BPS OAuth file with a top-level access_token. Codex login files are excluded.",
    "请选择顶层包含 access_token 的 BPS OAuth 文件，不能使用 Codex 登录文件。",
  ],
  duplicate: [
    "Conflicting credentials. Check existing accounts before importing again.",
    "凭据冲突。请检查已有账号后再导入。",
  ],
  browser_proxy: [
    "Browser login requires direct access or HTTP / SOCKS5 without credentials.",
    "浏览器登录需要直连或免密 HTTP / SOCKS5 代理。",
  ],
  browser_failed: [
    "Could not open the isolated browser.",
    "无法打开独立浏览器。",
  ],
  expired: ["Token expired. Sign in again.", "令牌已过期，请重新登录。"],
  invalid_proxy: ["Invalid upstream proxy URL.", "上游代理地址无效。"],
  invalid_settings: [
    "Check port and concurrency limits.",
    "请检查端口和并发限制。",
  ],
  invalid_account: ["Check account name and weight.", "请检查账号名称和权重。"],
  invalid_model: [
    "Use unique model IDs and a supported effort.",
    "请使用唯一模型 ID 和支持的推理强度。",
  ],
  stale: ["Configuration changed. Preview again.", "配置已改变，请重新预览。"],
  invalid_backup: [
    "Invalid backup or wrong Codex profile. Restore blocked.",
    "备份无效或 Codex 配置路径不匹配，已阻止恢复。",
  ],
  no_backup: ["No backup for this Codex profile.", "当前 Codex 配置没有备份。"],
  invalid_config: [
    "Cannot safely edit this TOML file.",
    "无法安全编辑此 TOML 文件。",
  ],
  stop_first: ["Stop the proxy before saving changes.", "保存前请停止代理。"],
  start_first: ["Start the proxy first.", "请先启动代理。"],
  test_failed: [
    "Request failed. Check accounts and request logs.",
    "请求失败，请检查账号和请求日志。",
  ],
  portable_update: [
    "Download the portable ZIP to update.",
    "请下载便携版 ZIP 更新。",
  ],
  update_asset: [
    "The release has no usable installer.",
    "此版本没有可用的安装包。",
  ],
  update_checksum: [
    "The installer size or SHA-256 does not match, or GitHub did not provide a valid SHA-256.",
    "安装包大小或 SHA-256 不匹配，或 GitHub 未提供有效的 SHA-256。",
  ],
  update_download: [
    "Could not download or save the installer.",
    "无法下载或保存安装包。",
  ],
  update_install: ["Could not start the installer.", "无法启动安装程序。"],
  signature: [
    "Update download or verification failed.",
    "更新下载或签名验证失败。",
  ],
  update_error: ["Release check failed.", "无法获取更新。"],
  busy: ["Another operation is in progress.", "已有操作正在进行。"],
  autostart: [
    "Could not update Windows startup settings.",
    "无法修改 Windows 启动设置。",
  ],
  cc_launch_failed: [
    "Windows could not open the import link. Check CC Switch registration and retry.",
    "Windows 无法打开导入链接。请检查 CC Switch 协议注册后重试。",
  ],
  cc_managed: [
    "Check provider mode and import status.",
    "请检查供应商模式和导入状态。",
  ],
};
