#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#[cfg(not(all(target_os = "windows", target_arch = "x86_64")))]
compile_error!("Smarter GPT targets Windows x64 only");
use tauri::Manager;
#[cfg(test)]
mod tests;

#[derive(Default)]
struct Service {
    listener: Option<tokio::net::TcpListener>,
}
impl Service {
    fn running(&self) -> bool {
        self.listener.is_some()
    }
}
fn hide_on_close(label: &str) -> bool {
    label == "main"
}
fn show(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}
#[tauri::command]
fn get_status(service: tauri::State<Service>) -> bool {
    service.running()
}
fn main() {
    tauri::Builder::default()
        .manage(Service::default())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if hide_on_close(window.label()) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| {
            use tauri::{
                menu::MenuBuilder,
                tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
            };
            let menu = MenuBuilder::new(app)
                .text("show", "Smarter GPT")
                .text("quit", "Exit")
                .build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("Smarter GPT")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => show(app),
                    "quit" => app.exit(0),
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
        .invoke_handler(tauri::generate_handler![get_status])
        .run(tauri::generate_context!())
        .expect("Desktop startup failed")
}
mod storage;
#[cfg(test)]
mod storage_tests;
