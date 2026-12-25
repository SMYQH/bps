#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
compile_error!("Smarter GPT targets Windows x64 only");
mod accounts;
mod integrations;
mod metrics;
mod playground;
mod service;
mod storage;
#[cfg(test)]
mod storage_tests;
#[cfg(test)]
mod tests;
mod updater;

use accounts::*;
use bridge::Result;
use integrations::{codex, integration};
use metrics::metrics;
use serde_json::{json, Value};
use service::*;
use std::path::PathBuf;
use tauri::{Emitter, Manager, State};
use updater::{check_update, finish};
fn hide_on_close(label: &str) -> bool {
    label == "main"
}
fn show(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}
fn main() {
    let exe = std::env::current_exe().unwrap();
    let folder = exe.parent().unwrap();
    let portable = folder.join("portable.flag").is_file();
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Missing LOCALAPPDATA"));
    let dir = storage::root(folder, &local, portable);
    let state = match storage::Store::open(dir.clone()).and_then(|s| Desktop::new(s, portable)) {
        Ok(d) => d,
        Err(code) => {
            let hint = match code {
                "missing_key" => "Restore secrets.json with the configured API key.\n请恢复包含已配置 API 密钥的 secrets.json。",
                "unrelated_directory" => "Use an empty directory or an existing Smarter GPT data folder.\n请使用空目录或已有的 Smarter GPT 数据目录。",
                _ => "Check directory permissions and close other instances.\n请检查文件夹权限并关闭其他实例。",
            };
            rfd::MessageDialog::new()
                .set_title("Smarter GPT")
                .set_level(rfd::MessageLevel::Error)
                .set_description(format!("{code}\n{}\n{hint}", dir.display()))
                .show();
            return;
        }
    };
    let update = tauri_plugin_updater::Builder::new()
        .pubkey(option_env!("SMARTER_GPT_UPDATE_PUBKEY").unwrap_or(""))
        .build();
    tauri::Builder::default()
        .manage(state)
        .plugin(update)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if hide_on_close(window.label()) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(move |app| {
            use tauri::{
                menu::MenuBuilder,
                tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
            };
            tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                .data_directory(dir.join("WebView"))
                .build()?;
            let menu = MenuBuilder::new(app)
                .text("show", "Smarter GPT")
                .text("toggle", "Start / Stop · 启停代理")
                .separator()
                .text("quit", "Exit · 退出")
                .build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Smarter GPT")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show(app),
                    "toggle" | "quit" => {
                        let quit = event.id.as_ref() == "quit";
                        let app = app.clone();
                        tauri::async_runtime::spawn(async move {
                            let d = app.state::<Desktop>();
                            if d.pool.active() > 0 {
                                show(&app);
                                let _ =
                                    app.emit_to("main", "tray", if quit { "quit" } else { "stop" });
                                return;
                            }
                            if quit {
                                match d.stop(false).await {
                                    Ok(()) => app.exit(0),
                                    Err(e) => {
                                        show(&app);
                                        let _ = app.emit_to("main", "notice", e);
                                    }
                                }
                                return;
                            }
                            let running = d.service.lock().await.running();
                            let result = if running {
                                d.stop(false).await
                            } else {
                                d.start(app.clone(), false).await
                            };
                            if let Err(e) = result {
                                show(&app);
                                let _ = app.emit_to("main", "notice", e);
                            }
                        });
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, e| {
                    if matches!(
                        e,
                        TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        }
                    ) {
                        show(tray.app_handle())
                    }
                })
                .build(app)?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            start_bridge,
            stop_bridge,
            drain_status,
            save_models,
            remove_other_startup,
            save,
            metrics,
            success_detail,
            upstream_error,
            clear_logs,
            cancel_test,
            playground::playground,
            login,
            open_login_link,
            submit_login_link,
            cancel_login,
            confirm_login,
            edit_account,
            export_account,
            remove_account,
            codex,
            integration,
            check_update,
            finish
        ])
        .run(tauri::generate_context!())
        .expect("Desktop startup failed")
}
