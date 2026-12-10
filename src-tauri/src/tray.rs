use std::sync::atomic::Ordering;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime, WebviewWindowBuilder};

use crate::commands::AppState;
use crate::models::LanguageMode;

pub const TRAY_ID: &str = "sshift-tray";
const MENU_OPEN: &str = "tray_open";
const MENU_STATUS: &str = "tray_status";
const MENU_QUIT: &str = "tray_quit";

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

pub fn detect_system_locale() -> String {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = std::env::var(var) {
            if !val.trim().is_empty() {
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
) -> tauri::Result<Menu<R>> {
    let open_label = if zh { "打开 SSHift" } else { "Open SSHift" };
    let status_label = if zh {
        format!("已启用 {profile_count} 个账号档案 · 纯 Rust 驻留")
    } else {
        format!("{profile_count} active profiles · Rust-only tray")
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

    Menu::with_items(app, &[&open_item, &status_item, &sep, &quit_item])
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

pub fn update_tray_menu<R: Runtime>(app: &AppHandle<R>, state: &AppState) {
    let (lang, active_count) = match state.store.lock() {
        Ok(guard) => (
            guard.settings.language,
            guard.config.profiles.iter().filter(|p| p.enabled).count(),
        ),
        Err(_) => (LanguageMode::System, 0),
    };
    let zh = is_chinese(lang, &state.system_locale);
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Ok(menu) = build_tray_menu(app, zh, active_count) {
            let _ = tray.set_menu(Some(menu));
        }
    }
}

pub fn setup_tray<R: Runtime>(app: &AppHandle<R>, state: &AppState) -> tauri::Result<()> {
    let (lang, active_count) = match state.store.lock() {
        Ok(guard) => (
            guard.settings.language,
            guard.config.profiles.iter().filter(|p| p.enabled).count(),
        ),
        Err(_) => (LanguageMode::System, 0),
    };
    let zh = is_chinese(lang, &state.system_locale);
    let menu = build_tray_menu(app, zh, active_count)?;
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
}
