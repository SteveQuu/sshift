use std::sync::atomic::Ordering;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime, WebviewWindowBuilder};

use crate::commands::AppState;
use crate::infra::cli_runner::open_ssh_host_in_terminal;
use crate::models::LanguageMode;

pub const TRAY_ID: &str = "sshift-tray";
const MENU_OPEN: &str = "tray_open";
const MENU_STATUS: &str = "tray_status";
const MENU_QUIT: &str = "tray_quit";
const MENU_SSH_HOST_PREFIX: &str = "tray_ssh_host:";

#[cfg(any(target_os = "macos", test))]
fn parse_first_apple_language(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('(');
    for line in trimmed.split([',', '\n', '\r', ')']) {
        let token = line.trim().trim_matches('"').trim_matches('\'').trim();
        if !token.is_empty() {
            return Some(token.to_string());
        }
    }
    None
}

fn is_generic_posix_locale(val: &str) -> bool {
    let norm = val.trim().to_ascii_lowercase();
    norm.is_empty()
        || matches!(
            norm.as_str(),
            "c" | "posix" | "utf-8" | "utf8" | "c.utf-8" | "c.utf8" | "posix.utf-8" | "posix.utf8"
        )
}

pub fn detect_system_locale() -> String {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            if !is_generic_posix_locale(&val) {
                return val;
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("defaults")
            .args(["read", "-g", "AppleLanguages"])
            .output()
        {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout);
                if let Some(first) = parse_first_apple_language(&s) {
                    return first;
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
        }
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
        if len > 1 && (len as usize) <= buf.len() {
            let locale = String::from_utf16_lossy(&buf[..(len as usize - 1)]);
            let trimmed = locale.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    "en-US".to_string()
}

fn is_chinese(lang: LanguageMode, system_locale: &str) -> bool {
    match lang {
        LanguageMode::ZhCn => true,
        LanguageMode::En => false,
        LanguageMode::System => system_locale.to_lowercase().starts_with("zh"),
    }
}

fn build_tray_menu<R: Runtime>(
    app: &AppHandle<R>,
    zh: bool,
    profile_count: usize,
    ssh_hosts: &[(String, String, String)],
) -> tauri::Result<Menu<R>> {
    let open_label = if zh { "打开 SSHift" } else { "Open SSHift" };
    let status_label = if ssh_hosts.is_empty() {
        if zh {
            format!("已启用 {profile_count} 个账号档案 · 纯 Rust 驻留")
        } else {
            format!("{profile_count} active profiles · Rust-only tray")
        }
    } else if zh {
        format!(
            "已启用 {profile_count} 个账号 · {} 台主机 · 纯 Rust 驻留",
            ssh_hosts.len()
        )
    } else {
        format!(
            "{profile_count} profiles · {} SSH hosts · Rust-only tray",
            ssh_hosts.len()
        )
    };
    let quit_label = if zh {
        "完全退出（释放全部内存）"
    } else {
        "Quit Completely (0 MB)"
    };

    let open_item = MenuItem::with_id(app, MENU_OPEN, open_label, true, None::<&str>)?;
    let status_item = MenuItem::with_id(app, MENU_STATUS, status_label, false, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, MENU_QUIT, quit_label, true, None::<&str>)?;

    if ssh_hosts.is_empty() {
        return Menu::with_items(app, &[&open_item, &status_item, &sep, &quit_item]);
    }

    let mut host_items = Vec::with_capacity(ssh_hosts.len());
    for (id, name, alias) in ssh_hosts {
        let label = if name.trim().is_empty() || name.trim().eq_ignore_ascii_case(alias) {
            format!("ssh {alias}")
        } else {
            format!("{alias} · {}", name.trim())
        };
        host_items.push(MenuItem::with_id(
            app,
            format!("{MENU_SSH_HOST_PREFIX}{id}"),
            label,
            true,
            None::<&str>,
        )?);
    }
    let host_item_refs: Vec<&dyn tauri::menu::IsMenuItem<R>> = host_items
        .iter()
        .map(|i| i as &dyn tauri::menu::IsMenuItem<R>)
        .collect();
    let submenu_label = if zh {
        "快捷连接 SSH 主机"
    } else {
        "Quick Connect SSH"
    };
    let hosts_submenu =
        Submenu::with_id_and_items(app, "tray_ssh_hosts", submenu_label, true, &host_item_refs)?;
    let sep_hosts = PredefinedMenuItem::separator(app)?;

    Menu::with_items(
        app,
        &[&open_item, &status_item, &sep_hosts, &hosts_submenu, &sep, &quit_item],
    )
}

/// Show existing main WebView window or recreate it from config after it was destroyed on close.
pub fn show_or_create_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    {
        let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    }

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return Ok(());
    }

    if let Some(win_cfg) = app.config().app.windows.first() {
        let win = WebviewWindowBuilder::from_config(app, win_cfg)?.build()?;
        let _ = win.show();
        let _ = win.set_focus();
    }
    Ok(())
}

fn collect_tray_state(state: &AppState) -> (LanguageMode, usize, Vec<(String, String, String)>) {
    match state.store.lock() {
        Ok(guard) => {
            let hosts = guard
                .config
                .ssh_hosts
                .iter()
                .filter(|h| h.enabled && !h.alias.trim().is_empty())
                .map(|h| (h.id.clone(), h.name.clone(), h.alias.trim().to_string()))
                .collect();
            (
                guard.settings.language,
                guard.config.profiles.iter().filter(|p| p.enabled).count(),
                hosts,
            )
        }
        Err(_) => (LanguageMode::System, 0, Vec::new()),
    }
}

pub fn update_tray_menu<R: Runtime>(app: &AppHandle<R>, state: &AppState) {
    let (lang, active_count, ssh_hosts) = collect_tray_state(state);
    let zh = is_chinese(lang, &state.system_locale);
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app, zh, active_count, &ssh_hosts) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn setup_tray<R: Runtime>(app: &AppHandle<R>, state: &AppState) -> tauri::Result<()> {
    let (lang, active_count, ssh_hosts) = collect_tray_state(state);
    let zh = is_chinese(lang, &state.system_locale);
    let menu = build_tray_menu(app, zh, active_count, &ssh_hosts)?;
    let icon = tauri::include_image!("icons/tray.png");

    #[cfg(target_os = "macos")]
    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(icon)
        .show_menu_on_left_click(true);

    #[cfg(not(target_os = "macos"))]
    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .show_menu_on_left_click(false);

    builder
        .tooltip("SSHift — Git & SSH Routing")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            MENU_OPEN => {
                let _ = show_or_create_main_window(app);
            }
            MENU_QUIT => {
                if let Some(st) = app.try_state::<AppState>() {
                    st.should_exit.store(true, Ordering::SeqCst);
                }
                app.exit(0);
            }
            id if id.starts_with(MENU_SSH_HOST_PREFIX) => {
                let host_id = &id[MENU_SSH_HOST_PREFIX.len()..];
                if let Some(st) = app.try_state::<AppState>() {
                    let home_dir = st.paths.home_dir.clone();
                    let target = st.store.lock().ok().and_then(|guard| {
                        guard
                            .config
                            .ssh_hosts
                            .iter()
                            .find(|h| h.id == host_id && h.enabled)
                            .map(|h| {
                                (
                                    h.alias.clone(),
                                    guard.settings.tool_paths.clone(),
                                    guard.settings.preferred_terminal.clone(),
                                )
                            })
                    });
                    if let Some((alias, tool_paths, preferred_terminal)) = target {
                        std::thread::spawn(move || {
                            let _ = open_ssh_host_in_terminal(
                                &alias,
                                &tool_paths,
                                &home_dir,
                                preferred_terminal.as_deref(),
                            );
                        });
                    }
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = show_or_create_main_window(tray.app_handle());
                }
                #[cfg(target_os = "macos")]
                {
                    let _ = tray;
                }
            } else if let TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                let _ = show_or_create_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_only_first_apple_language() {
        let raw = "(\n    \"en-US\",\n    \"zh-Hans-CN\"\n)\n";
        assert_eq!(parse_first_apple_language(raw).as_deref(), Some("en-US"));

        let zh_first = "(\n    \"zh-Hans-CN\",\n    \"en-US\"\n)\n";
        assert_eq!(
            parse_first_apple_language(zh_first).as_deref(),
            Some("zh-Hans-CN")
        );
    }

    #[test]
    fn ignores_generic_posix_locale_placeholders() {
        for generic in ["", " ", "C", "POSIX", "UTF-8", "C.UTF-8", "c.utf8"] {
            assert!(is_generic_posix_locale(generic), "expected generic: {generic:?}");
        }
        for real in ["zh_CN.UTF-8", "en_US.UTF-8", "zh-Hans-CN", "ja_JP.UTF-8"] {
            assert!(!is_generic_posix_locale(real), "expected real locale: {real:?}");
        }
    }
}
