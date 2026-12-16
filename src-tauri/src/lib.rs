mod commands;
mod core;
mod error;
mod infra;
mod models;
mod scanner;
mod tray;

use tauri::{Manager, RunEvent, WindowEvent};

use crate::commands::AppState;
use crate::core::generator::PathContext;
use crate::models::CloseBehavior;
use crate::tray::setup_tray;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let home_dir = dirs::home_dir().ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "Could not determine the current user's home directory",
                )
            })?;
            let app_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| home_dir.join(".sshift"));
            let paths = PathContext::from_dirs(home_dir, app_data_dir);
            let state = AppState::new(paths);

            setup_tray(app.handle(), &state)?;
            app.manage(state);
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            let app = window.app_handle();
            match event {
                WindowEvent::CloseRequested { .. } => {
                    if let Some(state) = app.try_state::<AppState>() {
                        if state.close_behavior() == CloseBehavior::Tray && !state.should_exit() {
                            // Allow window close so WebView is completely destroyed (~5-15 MB pure Rust tray).
                            // Mark one-shot keep-alive so ExitRequested prevents exit for window close only,
                            // without blocking explicit app termination such as Cmd+Q.
                            state.mark_keep_alive_on_close();
                            #[cfg(target_os = "macos")]
                            {
                                let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                            }
                        }
                    }
                }
                WindowEvent::Focused(true) => {
                    if let Some(state) = app.try_state::<AppState>() {
                        state.clear_keep_alive_on_close();
                    }
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::preview_apply,
            commands::apply_changes,
            commands::enter_read_only_mode,
            commands::list_keys,
            commands::generate_key,
            commands::import_key,
            commands::rename_key,
            commands::read_public_key,
            commands::regenerate_public_key,
            commands::set_key_purpose,
            commands::fix_key_permissions,
            commands::delete_key,
            commands::open_ssh_host_terminal,
            commands::test_ssh_host,
            commands::test_endpoint_ssh,
            commands::test_all_endpoints_ssh,
            commands::detect_ssh_owner,
            commands::test_route_match,
            commands::get_raw_config_files,
            commands::list_installed_editors,
            commands::list_installed_terminals,
            commands::open_config_file_external,
            commands::get_snapshots,
            commands::get_snapshot_storage,
            commands::delete_snapshot_item,
            commands::clear_all_snapshots,
            commands::open_snapshots_dir,
            commands::preview_snapshot_rollback,
            commands::apply_snapshot_rollback,
            commands::update_settings,
            commands::quit_app,
            commands::is_updater_configured,
            commands::set_update_restart_pending,
            commands::scan_repos,
            commands::preview_repo_rewrite,
            commands::switch_repos_account,
            commands::clear_repos_local_override,
            commands::open_repo_external,
            commands::preview_smart_clone,
            commands::run_smart_clone,
            commands::inspect_local_dir_for_publish,
            commands::run_publish_repo,
            commands::export_rule_pack_json,
            commands::save_rule_pack_file,
            commands::preview_rule_pack_import,
        ])
        .build(tauri::generate_context!())
        .expect("error while building SSHift");

    app.run(|app_handle, event| match event {
        RunEvent::ExitRequested { code, api, .. } => {
            if code.is_none() {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    if state.close_behavior() == CloseBehavior::Tray
                        && !state.should_exit()
                        && state.take_keep_alive_on_close()
                    {
                        api.prevent_exit();
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows,
            ..
        } => {
            if !has_visible_windows {
                let _ = crate::tray::show_or_create_main_window(app_handle);
            }
        }
        _ => {}
    });
}
