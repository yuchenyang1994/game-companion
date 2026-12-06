use std::sync::atomic::{AtomicBool, Ordering};

use companion_protocol::AppConfig;
use serde::Serialize;
use tauri::{Manager, State};
use tracing_subscriber::EnvFilter;

#[derive(Default)]
struct OverlayShellState {
    click_through: AtomicBool,
}

#[derive(Serialize)]
struct OverlayStatus {
    visible: bool,
    click_through: bool,
}

#[tauri::command]
fn set_overlay_visible(
    app: tauri::AppHandle,
    shell_state: State<'_, OverlayShellState>,
    visible: bool,
) -> Result<OverlayStatus, String> {
    let win = app
        .get_webview_window("overlay")
        .ok_or_else(|| "overlay window not found".to_string())?;
    if visible {
        win.show().map_err(|e| e.to_string())?;
        let _ = win.set_always_on_top(true);
    } else {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(OverlayStatus {
        visible,
        click_through: shell_state.click_through.load(Ordering::SeqCst),
    })
}

#[tauri::command]
fn set_overlay_click_through(
    app: tauri::AppHandle,
    shell_state: State<'_, OverlayShellState>,
    ignore: bool,
) -> Result<OverlayStatus, String> {
    let win = app
        .get_webview_window("overlay")
        .ok_or_else(|| "overlay window not found".to_string())?;
    win.set_ignore_cursor_events(ignore)
        .map_err(|e| e.to_string())?;
    shell_state.click_through.store(ignore, Ordering::SeqCst);
    let visible = win.is_visible().unwrap_or(false);
    Ok(OverlayStatus {
        visible,
        click_through: ignore,
    })
}

#[tauri::command]
fn get_overlay_status(
    app: tauri::AppHandle,
    shell_state: State<'_, OverlayShellState>,
) -> Result<OverlayStatus, String> {
    let visible = app
        .get_webview_window("overlay")
        .and_then(|w| w.is_visible().ok())
        .unwrap_or(false);
    Ok(OverlayStatus {
        visible,
        click_through: shell_state.click_through.load(Ordering::SeqCst),
    })
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,companion_server=debug,companion_agent=debug")),
        )
        .try_init();

    tauri::Builder::default()
        .manage(OverlayShellState::default())
        .invoke_handler(tauri::generate_handler![
            set_overlay_visible,
            set_overlay_click_through,
            get_overlay_status
        ])
        .setup(|_app| {
            let config = AppConfig::default();
            let server_cfg = config.clone();
            let agent_cfg = config.agent.clone();

            tauri::async_runtime::spawn(async move {
                if let Err(err) = companion_server::run_server(server_cfg).await {
                    tracing::error!(error = %err, "embedded companion-server exited");
                }
            });

            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                if let Err(err) = companion_agent::run_agent(agent_cfg).await {
                    tracing::error!(error = %err, "embedded companion-agent exited");
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Game Companion desktop shell");
}
