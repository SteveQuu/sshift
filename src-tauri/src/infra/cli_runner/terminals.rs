#[cfg(target_os = "macos")]
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "macos")]
use super::augmented_macos_path;
#[cfg(not(target_os = "windows"))]
use super::spawn_detached;
use super::resolve_bin;
use crate::core::generator::contains_control_chars;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::core::generator::quote_posix_shell_arg;
use crate::error::{AppError, AppResult};
use crate::models::{InstalledTerminal, ToolPaths};

pub fn validate_safe_ssh_alias(alias: &str) -> AppResult<String> {
    let trimmed = alias.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return Err(AppError::Validation(format!(
            "Invalid SSH host alias '{trimmed}': only ASCII letters, digits, '.', '_', and '-' are allowed"
        )));
    }
    Ok(trimmed.to_string())
}

#[cfg(target_os = "macos")]
fn find_macos_app(home_dir: &Path, bundle_names: &[&str]) -> Option<PathBuf> {
    let roots = [
        PathBuf::from("/Applications"),
        PathBuf::from("/System/Applications"),
        PathBuf::from("/System/Applications/Utilities"),
        home_dir.join("Applications"),
    ];
    for root in &roots {
        for name in bundle_names {
            let p = root.join(name);
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn find_in_path_any(names: &[&str]) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    let path_os = augmented_macos_path();
    #[cfg(not(target_os = "macos"))]
    let path_os = std::env::var_os("PATH").unwrap_or_default();

    for dir in std::env::split_paths(&path_os) {
        for name in names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn find_windows_terminal_exe(
    names: &[&str],
    rel_fallbacks: &[(&str, &str)],
) -> Option<PathBuf> {
    if let Some(p) = find_in_path_any(names) {
        return Some(p);
    }
    for (env_key, rel) in rel_fallbacks {
        if let Some(base) = std::env::var_os(env_key).map(PathBuf::from) {
            let cand = base.join(rel);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Detect common terminal emulators actually installed on this machine.
pub fn detect_installed_terminals(home_dir: &Path) -> Vec<InstalledTerminal> {
    let mut out = Vec::new();

    #[cfg(target_os = "macos")]
    {
        let candidates: &[(&str, &str, &[&str], &[&str])] = &[
            ("terminal", "Terminal", &["Terminal.app"], &[]),
            ("iterm2", "iTerm2", &["iTerm.app", "iTerm2.app"], &[]),
            ("warp", "Warp", &["Warp.app"], &[]),
            ("ghostty", "Ghostty", &["Ghostty.app"], &["ghostty"]),
            ("wezterm", "WezTerm", &["WezTerm.app"], &["wezterm"]),
            ("kitty", "Kitty", &["kitty.app", "Kitty.app"], &["kitty"]),
            ("alacritty", "Alacritty", &["Alacritty.app"], &["alacritty"]),
            ("tabby", "Tabby", &["Tabby.app"], &["tabby"]),
            ("hyper", "Hyper", &["Hyper.app"], &[]),
            ("rio", "Rio", &["Rio.app"], &["rio"]),
        ];
        for (id, name, bundles, bins) in candidates {
            let found = find_macos_app(home_dir, bundles).is_some()
                || (!bins.is_empty() && find_in_path_any(bins).is_some());
            if found {
                out.push(InstalledTerminal {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                });
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let _ = home_dir;
        if find_windows_terminal_exe(
            &["wt.exe"],
            &[("LOCALAPPDATA", "Microsoft/WindowsApps/wt.exe")],
        )
        .is_some()
        {
            out.push(InstalledTerminal {
                id: "wt".to_string(),
                name: "Windows Terminal".to_string(),
            });
        }
        if find_windows_terminal_exe(
            &["pwsh.exe"],
            &[("ProgramFiles", "PowerShell/7/pwsh.exe")],
        )
        .is_some()
        {
            out.push(InstalledTerminal {
                id: "pwsh".to_string(),
                name: "PowerShell 7".to_string(),
            });
        }
        if find_windows_terminal_exe(&["powershell.exe"], &[]).is_some() {
            out.push(InstalledTerminal {
                id: "powershell".to_string(),
                name: "Windows PowerShell".to_string(),
            });
        }
        out.push(InstalledTerminal {
            id: "cmd".to_string(),
            name: "Command Prompt (cmd)".to_string(),
        });
        if find_windows_terminal_exe(
            &["git-bash.exe"],
            &[
                ("ProgramFiles", "Git/git-bash.exe"),
                ("ProgramFiles(x86)", "Git/git-bash.exe"),
                ("LOCALAPPDATA", "Programs/Git/git-bash.exe"),
            ],
        )
        .is_some()
        {
            out.push(InstalledTerminal {
                id: "git_bash".to_string(),
                name: "Git Bash".to_string(),
            });
        }
        if find_windows_terminal_exe(
            &["wezterm-gui.exe", "wezterm.exe"],
            &[("ProgramFiles", "WezTerm/wezterm-gui.exe")],
        )
        .is_some()
        {
            out.push(InstalledTerminal {
                id: "wezterm".to_string(),
                name: "WezTerm".to_string(),
            });
        }
        if find_windows_terminal_exe(
            &["alacritty.exe"],
            &[("ProgramFiles", "Alacritty/alacritty.exe")],
        )
        .is_some()
        {
            out.push(InstalledTerminal {
                id: "alacritty".to_string(),
                name: "Alacritty".to_string(),
            });
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = home_dir;
        let candidates: &[(&str, &str, &str)] = &[
            ("x_terminal", "System Terminal", "x-terminal-emulator"),
            ("gnome_terminal", "GNOME Terminal", "gnome-terminal"),
            ("konsole", "Konsole", "konsole"),
            ("ghostty", "Ghostty", "ghostty"),
            ("wezterm", "WezTerm", "wezterm"),
            ("kitty", "Kitty", "kitty"),
            ("alacritty", "Alacritty", "alacritty"),
            ("xfce4_terminal", "XFCE Terminal", "xfce4-terminal"),
        ];
        for (id, name, bin) in candidates {
            if find_in_path_any(&[*bin]).is_some() {
                out.push(InstalledTerminal {
                    id: (*id).to_string(),
                    name: (*name).to_string(),
                });
            }
        }
    }

    out
}

#[cfg(target_os = "macos")]
fn write_macos_ssh_command_script(ssh_bin: &str, safe_alias: &str) -> AppResult<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let script_path =
        std::env::temp_dir().join(format!("sshift-connect-{}.command", uuid::Uuid::new_v4()));
    let ssh_token = quote_posix_shell_arg(ssh_bin);
    let script = format!("#!/bin/sh\nrm -f \"$0\"\nexec {ssh_token} -- '{safe_alias}'\n");
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o700)
        .open(&script_path)?;
    file.write_all(script.as_bytes())?;
    Ok(script_path)
}

#[cfg(target_os = "macos")]
fn launch_macos_command_script(app_target: &Path, ssh_bin: &str, safe_alias: &str) -> AppResult<()> {
    let script_path = write_macos_ssh_command_script(ssh_bin, safe_alias)?;
    let status = Command::new("open")
        .arg("-a")
        .arg(app_target)
        .arg(&script_path)
        .status();
    match status {
        Ok(st) if st.success() => Ok(()),
        Ok(_) => {
            let _ = fs::remove_file(&script_path);
            Err(AppError::CommandFailed {
                cmd: format!("open -a {}", app_target.display()),
                detail: "Failed to launch terminal application".to_string(),
            })
        }
        Err(e) => {
            let _ = fs::remove_file(&script_path);
            Err(e.into())
        }
    }
}

#[cfg(any(target_os = "windows", test))]
fn validate_windows_ssh_bin(ssh_bin: &str) -> AppResult<String> {
    let clean = ssh_bin.trim().trim_matches('"');
    if clean.is_empty()
        || contains_control_chars(clean)
        || clean.contains(['"', '&', '|', '%', '<', '>', '^', ';'])
    {
        return Err(AppError::Validation(
            "Invalid ssh executable path for Windows terminal launch".to_string(),
        ));
    }
    Ok(clean.to_string())
}

#[cfg(any(target_os = "windows", test))]
pub(super) fn format_windows_cmd_k_raw_arg(ssh_bin: &str, safe_alias: &str) -> AppResult<String> {
    // Wrap the entire command line in outer quotes so `cmd.exe /K` always strips ONLY
    // the outer pair and preserves inner quotes around paths like `C:\Program Files (x86)\...`.
    let clean_ssh = validate_windows_ssh_bin(ssh_bin)?;
    Ok(format!("\"\"{clean_ssh}\" -- {safe_alias}\""))
}

#[cfg(target_os = "windows")]
fn spawn_windows_cmd_ssh(ssh_bin: &str, safe_alias: &str) -> AppResult<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x00000010;
    let raw = format_windows_cmd_k_raw_arg(ssh_bin, safe_alias)?;
    Command::new("cmd.exe")
        .arg("/K")
        .raw_arg(raw)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::CommandFailed {
            cmd: "ssh".to_string(),
            detail: e.to_string(),
        })
}

/// Open the user's preferred (or native default) OS terminal and run `ssh -- <alias>` interactively.
pub fn open_ssh_host_in_terminal(
    alias: &str,
    tool_paths: &ToolPaths,
    home_dir: &Path,
    preferred_terminal: Option<&str>,
) -> AppResult<()> {
    let safe_alias = validate_safe_ssh_alias(alias)?;
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    if contains_control_chars(&ssh_bin) {
        return Err(AppError::Validation(
            "Invalid ssh executable path".to_string(),
        ));
    }
    let chosen = preferred_terminal
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "system");

    #[cfg(target_os = "macos")]
    {
        if let Some(term_id) = chosen {
            let direct_res: Option<AppResult<()>> = match term_id {
                "terminal" => find_macos_app(home_dir, &["Terminal.app"])
                    .map(|p| launch_macos_command_script(&p, &ssh_bin, &safe_alias)),
                "iterm2" => find_macos_app(home_dir, &["iTerm.app", "iTerm2.app"])
                    .map(|p| launch_macos_command_script(&p, &ssh_bin, &safe_alias)),
                // Warp and Hyper do not execute `.command` files via `open -a` (opening them as text
                // and leaking temp scripts) and expose no non-interactive command execution flag;
                // fall back cleanly to Terminal.app below.
                "warp" | "hyper" => None,
                "tabby" => {
                    let cli_bin = find_macos_app(home_dir, &["Tabby.app"])
                        .map(|p| p.join("Contents/MacOS/Tabby"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["tabby"]));
                    cli_bin.map(|bin| {
                        let mut cmd = Command::new(bin);
                        cmd.args(["run", &ssh_bin, "--", &safe_alias]);
                        spawn_detached(&mut cmd).map_err(AppError::from)
                    })
                }
                "ghostty" => find_macos_app(home_dir, &["Ghostty.app"])
                    .map(|app_path| {
                        Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", "-e", &ssh_bin, "--", &safe_alias])
                            .status()
                            .map_err(AppError::from)
                            .and_then(|s| {
                                if s.success() {
                                    Ok(())
                                } else {
                                    Err(AppError::CommandFailed {
                                        cmd: "Ghostty".to_string(),
                                        detail: "Failed to launch Ghostty".to_string(),
                                    })
                                }
                            })
                    })
                    .or_else(|| {
                        find_in_path_any(&["ghostty"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.args(["-e", &ssh_bin, "--", &safe_alias]);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                "wezterm" => {
                    let cli_bin = find_macos_app(home_dir, &["WezTerm.app"])
                        .map(|p| p.join("Contents/MacOS/wezterm"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["wezterm"]));
                    cli_bin.map(|bin| {
                        let mut cmd = Command::new(bin);
                        cmd.args(["start", "--", &ssh_bin, "--", &safe_alias]);
                        spawn_detached(&mut cmd).map_err(AppError::from)
                    })
                }
                "kitty" => {
                    let app_path = find_macos_app(home_dir, &["kitty.app", "Kitty.app"]);
                    let direct_bin = app_path
                        .as_ref()
                        .map(|p| p.join("Contents/MacOS/kitty"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["kitty"]));
                    if let Some(bin) = direct_bin {
                        let mut cmd = Command::new(bin);
                        cmd.args([&ssh_bin, "--", &safe_alias]);
                        Some(spawn_detached(&mut cmd).map_err(AppError::from))
                    } else {
                        app_path.map(|p| {
                            Command::new("open")
                                .arg("-na")
                                .arg(p)
                                .args(["--args", &ssh_bin, "--", &safe_alias])
                                .status()
                                .map_err(AppError::from)
                                .and_then(|s| {
                                    if s.success() {
                                        Ok(())
                                    } else {
                                        Err(AppError::CommandFailed {
                                            cmd: "Kitty".to_string(),
                                            detail: "Failed to launch Kitty".to_string(),
                                        })
                                    }
                                })
                        })
                    }
                }
                "alacritty" => find_macos_app(home_dir, &["Alacritty.app"])
                    .map(|app_path| {
                        Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", "-e", &ssh_bin, "--", &safe_alias])
                            .status()
                            .map_err(AppError::from)
                            .and_then(|s| {
                                if s.success() {
                                    Ok(())
                                } else {
                                    Err(AppError::CommandFailed {
                                        cmd: "Alacritty".to_string(),
                                        detail: "Failed to launch Alacritty".to_string(),
                                    })
                                }
                            })
                    })
                    .or_else(|| {
                        find_in_path_any(&["alacritty"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.args(["-e", &ssh_bin, "--", &safe_alias]);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                "rio" => find_macos_app(home_dir, &["Rio.app"])
                    .map(|app_path| {
                        Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", "-e", &ssh_bin, "--", &safe_alias])
                            .status()
                            .map_err(AppError::from)
                            .and_then(|s| {
                                if s.success() {
                                    Ok(())
                                } else {
                                    Err(AppError::CommandFailed {
                                        cmd: "Rio".to_string(),
                                        detail: "Failed to launch Rio".to_string(),
                                    })
                                }
                            })
                    })
                    .or_else(|| {
                        find_in_path_any(&["rio"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.args(["-e", &ssh_bin, "--", &safe_alias]);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                _ => None,
            };
            if let Some(res) = direct_res {
                return res;
            }
        }

        // Default fallback: macOS Terminal.app
        let fallback_app = find_macos_app(home_dir, &["Terminal.app"])
            .unwrap_or_else(|| PathBuf::from("Terminal"));
        launch_macos_command_script(&fallback_app, &ssh_bin, &safe_alias)
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x00000010;
        let _ = home_dir;

        let clean_ssh_bin = validate_windows_ssh_bin(&ssh_bin)?;
        let ps_cmd = format!(
            "& '{}' -- '{}'",
            clean_ssh_bin.replace('\'', "''"),
            safe_alias
        );

        let spawned: Option<AppResult<()>> = match chosen {
            Some("wt") => find_windows_terminal_exe(
                &["wt.exe"],
                &[("LOCALAPPDATA", "Microsoft/WindowsApps/wt.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["new-tab", "--", &clean_ssh_bin, "--", &safe_alias])
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            Some("pwsh") => find_windows_terminal_exe(
                &["pwsh.exe"],
                &[("ProgramFiles", "PowerShell/7/pwsh.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["-NoExit", "-Command", &ps_cmd])
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            Some("powershell") => find_windows_terminal_exe(&["powershell.exe"], &[]).map(|exe| {
                Command::new(exe)
                    .args(["-NoExit", "-Command", &ps_cmd])
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            Some("cmd") => Some(spawn_windows_cmd_ssh(&clean_ssh_bin, &safe_alias)),
            Some("git_bash") => find_windows_terminal_exe(
                &["git-bash.exe"],
                &[
                    ("ProgramFiles", "Git/git-bash.exe"),
                    ("ProgramFiles(x86)", "Git/git-bash.exe"),
                    ("LOCALAPPDATA", "Programs/Git/git-bash.exe"),
                ],
            )
            .map(|exe| {
                let sh_cmd = format!(
                    "{} -- '{}'; exec bash",
                    quote_posix_shell_arg(&clean_ssh_bin.replace('\\', "/")),
                    safe_alias
                );
                Command::new(exe)
                    .args(["-c", &sh_cmd])
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            Some("wezterm") => find_windows_terminal_exe(
                &["wezterm-gui.exe", "wezterm.exe"],
                &[("ProgramFiles", "WezTerm/wezterm-gui.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["start", "--", &clean_ssh_bin, "--", &safe_alias])
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            Some("alacritty") => find_windows_terminal_exe(
                &["alacritty.exe"],
                &[("ProgramFiles", "Alacritty/alacritty.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["-e", &clean_ssh_bin, "--", &safe_alias])
                    .spawn()
                    .map(|_| ())
                    .map_err(|e| AppError::CommandFailed {
                        cmd: "ssh".to_string(),
                        detail: e.to_string(),
                    })
            }),
            _ => None,
        };

        if let Some(res) = spawned {
            return res;
        }

        if Command::new("wt")
            .args(["new-tab", "--", &clean_ssh_bin, "--", &safe_alias])
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        spawn_windows_cmd_ssh(&clean_ssh_bin, &safe_alias)
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = home_dir;
        let all_candidates: &[(&str, &str, &[&str])] = &[
            ("x_terminal", "x-terminal-emulator", &["-e", &ssh_bin, "--", &safe_alias]),
            ("gnome_terminal", "gnome-terminal", &["--", &ssh_bin, "--", &safe_alias]),
            ("konsole", "konsole", &["-e", &ssh_bin, "--", &safe_alias]),
            ("ghostty", "ghostty", &["-e", &ssh_bin, "--", &safe_alias]),
            ("wezterm", "wezterm", &["start", "--", &ssh_bin, "--", &safe_alias]),
            ("alacritty", "alacritty", &["-e", &ssh_bin, "--", &safe_alias]),
            ("kitty", "kitty", &[&ssh_bin, "--", &safe_alias]),
            ("xfce4_terminal", "xfce4-terminal", &["-x", &ssh_bin, "--", &safe_alias]),
        ];
        if let Some(term_id) = chosen {
            if let Some((_, prog, args)) = all_candidates.iter().find(|(id, _, _)| *id == term_id) {
                let mut cmd = Command::new(prog);
                cmd.args(*args);
                if spawn_detached(&mut cmd).is_ok() {
                    return Ok(());
                }
            }
        }
        for (_, prog, args) in all_candidates {
            let mut cmd = Command::new(prog);
            cmd.args(*args);
            if spawn_detached(&mut cmd).is_ok() {
                return Ok(());
            }
        }
        Err(AppError::CommandFailed {
            cmd: "terminal".to_string(),
            detail: "No supported terminal emulator found".to_string(),
        })
    }
}

/// Open a local directory in the user's preferred (or native default) terminal emulator.
pub fn open_directory_in_terminal(
    dir: &Path,
    home_dir: &Path,
    preferred_terminal: Option<&str>,
) -> AppResult<()> {
    let chosen = preferred_terminal
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && *s != "system");

    #[cfg(target_os = "macos")]
    {
        let open_with_bundle = |bundle: &Path| -> AppResult<()> {
            let st = Command::new("open").arg("-a").arg(bundle).arg(dir).status()?;
            if st.success() {
                Ok(())
            } else {
                Err(AppError::CommandFailed {
                    cmd: format!("open -a {}", bundle.display()),
                    detail: "Terminal exited with non-zero status".to_string(),
                })
            }
        };

        if let Some(term_id) = chosen {
            let res: Option<AppResult<()>> = match term_id {
                "terminal" => find_macos_app(home_dir, &["Terminal.app"]).map(|p| open_with_bundle(&p)),
                "iterm2" => find_macos_app(home_dir, &["iTerm.app", "iTerm2.app"]).map(|p| open_with_bundle(&p)),
                "warp" => find_macos_app(home_dir, &["Warp.app"]).map(|p| open_with_bundle(&p)),
                "tabby" => find_macos_app(home_dir, &["Tabby.app"])
                    .map(|p| open_with_bundle(&p))
                    .or_else(|| {
                        find_in_path_any(&["tabby"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.arg("open").arg(dir);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                "hyper" => find_macos_app(home_dir, &["Hyper.app"]).map(|p| open_with_bundle(&p)),
                "ghostty" => find_macos_app(home_dir, &["Ghostty.app"])
                    .map(|app_path| {
                        let arg = format!("--working-directory={}", dir.to_string_lossy());
                        let st = Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", &arg])
                            .status()?;
                        if st.success() {
                            Ok(())
                        } else {
                            Err(AppError::CommandFailed {
                                cmd: "Ghostty".to_string(),
                                detail: "Failed to launch Ghostty".to_string(),
                            })
                        }
                    })
                    .or_else(|| {
                        find_in_path_any(&["ghostty"]).map(|bin| {
                            let arg = format!("--working-directory={}", dir.to_string_lossy());
                            let mut cmd = Command::new(bin);
                            cmd.arg(arg);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                "wezterm" => {
                    let cli = find_macos_app(home_dir, &["WezTerm.app"])
                        .map(|p| p.join("Contents/MacOS/wezterm"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["wezterm"]));
                    cli.map(|bin| {
                        let mut cmd = Command::new(bin);
                        cmd.args(["start", "--cwd"]).arg(dir);
                        spawn_detached(&mut cmd).map_err(AppError::from)
                    })
                }
                "kitty" => {
                    let app_path = find_macos_app(home_dir, &["kitty.app", "Kitty.app"]);
                    let direct_bin = app_path
                        .as_ref()
                        .map(|p| p.join("Contents/MacOS/kitty"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["kitty"]));
                    if let Some(bin) = direct_bin {
                        let mut cmd = Command::new(bin);
                        cmd.arg("--directory").arg(dir);
                        Some(spawn_detached(&mut cmd).map_err(AppError::from))
                    } else {
                        app_path.map(|p| {
                            let st = Command::new("open")
                                .arg("-na")
                                .arg(p)
                                .args(["--args", "--directory"])
                                .arg(dir)
                                .status()?;
                            if st.success() {
                                Ok(())
                            } else {
                                Err(AppError::CommandFailed {
                                    cmd: "Kitty".to_string(),
                                    detail: "Failed to launch Kitty".to_string(),
                                })
                            }
                        })
                    }
                }
                "alacritty" => find_macos_app(home_dir, &["Alacritty.app"])
                    .map(|app_path| {
                        let st = Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", "--working-directory"])
                            .arg(dir)
                            .status()?;
                        if st.success() {
                            Ok(())
                        } else {
                            Err(AppError::CommandFailed {
                                cmd: "Alacritty".to_string(),
                                detail: "Failed to launch Alacritty".to_string(),
                            })
                        }
                    })
                    .or_else(|| {
                        find_in_path_any(&["alacritty"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.arg("--working-directory").arg(dir);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                "rio" => find_macos_app(home_dir, &["Rio.app"])
                    .map(|app_path| {
                        let st = Command::new("open")
                            .arg("-na")
                            .arg(app_path)
                            .args(["--args", "--working-dir"])
                            .arg(dir)
                            .status()?;
                        if st.success() {
                            Ok(())
                        } else {
                            Err(AppError::CommandFailed {
                                cmd: "Rio".to_string(),
                                detail: "Failed to launch Rio".to_string(),
                            })
                        }
                    })
                    .or_else(|| {
                        find_in_path_any(&["rio"]).map(|bin| {
                            let mut cmd = Command::new(bin);
                            cmd.arg("--working-dir").arg(dir);
                            spawn_detached(&mut cmd).map_err(AppError::from)
                        })
                    }),
                _ => None,
            };
            if let Some(r) = res {
                return r;
            }
        }

        let st = Command::new("open").args(["-a", "Terminal"]).arg(dir).status()?;
        if st.success() {
            Ok(())
        } else {
            Err(AppError::CommandFailed {
                cmd: "open -a Terminal".to_string(),
                detail: "Failed to open Terminal.app".to_string(),
            })
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x00000010;
        let _ = home_dir;

        let spawned = match chosen {
            Some("wt") => find_windows_terminal_exe(
                &["wt.exe"],
                &[("LOCALAPPDATA", "Microsoft/WindowsApps/wt.exe")],
            )
            .map(|exe| Command::new(exe).args(["-d"]).arg(dir).spawn()),
            Some("pwsh") => find_windows_terminal_exe(
                &["pwsh.exe"],
                &[("ProgramFiles", "PowerShell/7/pwsh.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .arg("-NoExit")
                    .current_dir(dir)
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            }),
            Some("powershell") => find_windows_terminal_exe(&["powershell.exe"], &[]).map(|exe| {
                Command::new(exe)
                    .arg("-NoExit")
                    .current_dir(dir)
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            }),
            Some("cmd") => Some(
                Command::new("cmd.exe")
                    .current_dir(dir)
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn(),
            ),
            Some("git_bash") => find_windows_terminal_exe(
                &["git-bash.exe"],
                &[
                    ("ProgramFiles", "Git/git-bash.exe"),
                    ("ProgramFiles(x86)", "Git/git-bash.exe"),
                    ("LOCALAPPDATA", "Programs/Git/git-bash.exe"),
                ],
            )
            .map(|exe| {
                let cd_arg = format!("--cd={}", dir.to_string_lossy());
                Command::new(exe).arg(cd_arg).spawn()
            }),
            Some("wezterm") => find_windows_terminal_exe(
                &["wezterm-gui.exe", "wezterm.exe"],
                &[("ProgramFiles", "WezTerm/wezterm-gui.exe")],
            )
            .map(|exe| Command::new(exe).args(["start", "--cwd"]).arg(dir).spawn()),
            Some("alacritty") => find_windows_terminal_exe(
                &["alacritty.exe"],
                &[("ProgramFiles", "Alacritty/alacritty.exe")],
            )
            .map(|exe| Command::new(exe).arg("--working-directory").arg(dir).spawn()),
            _ => None,
        };

        if let Some(res) = spawned {
            res.map_err(|e| AppError::CommandFailed {
                cmd: "terminal".to_string(),
                detail: e.to_string(),
            })?;
            return Ok(());
        }

        Command::new("wt")
            .args(["-d"])
            .arg(dir)
            .spawn()
            .or_else(|_| {
                Command::new("cmd.exe")
                    .current_dir(dir)
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            })
            .map_err(|e| AppError::CommandFailed {
                cmd: "terminal".to_string(),
                detail: e.to_string(),
            })?;
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = home_dir;
        let dir_str = dir.to_string_lossy().to_string();
        let spawn_linux_dir = |term_id: &str| -> bool {
            let mut cmd = match term_id {
                "x_terminal" => Command::new("x-terminal-emulator"),
                "gnome_terminal" => {
                    let mut c = Command::new("gnome-terminal");
                    c.arg("--working-directory").arg(dir);
                    c
                }
                "konsole" => {
                    let mut c = Command::new("konsole");
                    c.arg("--workdir").arg(dir);
                    c
                }
                "ghostty" => {
                    let mut c = Command::new("ghostty");
                    c.arg(format!("--working-directory={dir_str}"));
                    c
                }
                "wezterm" => {
                    let mut c = Command::new("wezterm");
                    c.args(["start", "--cwd"]).arg(dir);
                    c
                }
                "kitty" => {
                    let mut c = Command::new("kitty");
                    c.arg("--directory").arg(dir);
                    c
                }
                "alacritty" => {
                    let mut c = Command::new("alacritty");
                    c.arg("--working-directory").arg(dir);
                    c
                }
                "xfce4_terminal" => {
                    let mut c = Command::new("xfce4-terminal");
                    c.arg("--working-directory").arg(dir);
                    c
                }
                _ => return false,
            };
            cmd.current_dir(dir);
            spawn_detached(&mut cmd).is_ok()
        };

        if let Some(term_id) = chosen {
            if spawn_linux_dir(term_id) {
                return Ok(());
            }
        }
        for term_id in [
            "x_terminal",
            "gnome_terminal",
            "konsole",
            "ghostty",
            "wezterm",
            "kitty",
            "alacritty",
            "xfce4_terminal",
        ] {
            if spawn_linux_dir(term_id) {
                return Ok(());
            }
        }
        Err(AppError::CommandFailed {
            cmd: "terminal".to_string(),
            detail: "No supported terminal emulator found".to_string(),
        })
    }
}
