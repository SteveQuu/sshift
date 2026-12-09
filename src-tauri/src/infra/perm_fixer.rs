use std::path::Path;

use crate::error::AppResult;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[cfg(target_os = "windows")]
use crate::error::AppError;
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn check_ssh_dir_permission(ssh_dir: &Path) -> (bool, String) {
    if !ssh_dir.exists() {
        return (true, "not created".to_string());
    }
    #[cfg(unix)]
    {
        match std::fs::metadata(ssh_dir) {
            Ok(meta) => {
                let mode = meta.permissions().mode() & 0o777;
                let ok = (mode & 0o077) == 0;
                (ok, format!("{mode:04o}"))
            }
            Err(_) => (false, "unknown".to_string()),
        }
    }
    #[cfg(not(unix))]
    {
        (true, "ACL".to_string())
    }
}

pub fn check_key_permission(key_path: &Path) -> (bool, String, String) {
    if !key_path.exists() {
        return (false, "missing".to_string(), "File not found".to_string());
    }
    #[cfg(unix)]
    {
        match std::fs::metadata(key_path) {
            Ok(meta) => {
                let mode = meta.permissions().mode() & 0o777;
                // OpenSSH requires no group or world read/write/exec bits on private keys.
                let ok = (mode & 0o077) == 0 && (mode & 0o400) != 0;
                let detail = if ok {
                    format!("Owner-only ({mode:04o})")
                } else {
                    format!("Too open ({mode:04o}), expected 0600")
                };
                (ok, format!("{mode:04o}"), detail)
            }
            Err(e) => (false, "unknown".to_string(), e.to_string()),
        }
    }
    #[cfg(target_os = "windows")]
    {
        let output = std::process::Command::new("icacls")
            .arg(key_path)
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        match output {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout).to_lowercase();
                let risky = stdout.contains("everyone:")
                    || stdout.contains("builtin\\users:")
                    || stdout.contains("authenticated users:")
                    || stdout.contains("(i)");
                if risky {
                    (
                        false,
                        "Inherited/Open ACL".to_string(),
                        "Contains inherited or broad group permissions; click Fix to tighten via icacls"
                            .to_string(),
                    )
                } else {
                    (true, "Restricted ACL".to_string(), "Owner-restricted ACL".to_string())
                }
            }
            _ => (true, "ACL".to_string(), "Unable to query icacls".to_string()),
        }
    }
    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        (true, "ok".to_string(), "OK".to_string())
    }
}

pub fn set_file_mode(path: &Path, strict_600: bool) -> AppResult<()> {
    #[cfg(unix)]
    {
        let mode = if strict_600 { 0o600 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(target_os = "windows")]
    {
        if strict_600 {
            apply_windows_icacls(path)?;
        }
    }
    #[cfg(all(not(unix), not(target_os = "windows")))]
    {
        let _ = (path, strict_600);
    }
    Ok(())
}

pub fn fix_ssh_dir_permission(ssh_dir: &Path) -> AppResult<()> {
    if !ssh_dir.exists() {
        std::fs::create_dir_all(ssh_dir)?;
    }
    #[cfg(unix)]
    {
        std::fs::set_permissions(ssh_dir, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(target_os = "windows")]
    {
        apply_windows_icacls(ssh_dir)?;
    }
    Ok(())
}

pub fn fix_key_permission(ssh_dir: &Path, key_path: &Path) -> AppResult<()> {
    fix_ssh_dir_permission(ssh_dir)?;
    set_file_mode(key_path, true)?;

    // Also normalize companion .pub to 0644 on Unix if it exists
    #[cfg(unix)]
    {
        let mut pub_os = key_path.as_os_str().to_os_string();
        pub_os.push(".pub");
        let pub_path = std::path::PathBuf::from(pub_os);
        if pub_path.exists() {
            let _ = std::fs::set_permissions(&pub_path, std::fs::Permissions::from_mode(0o644));
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn apply_windows_icacls(target: &Path) -> AppResult<()> {
    let username = std::env::var("USERNAME").map_err(|_| AppError::CommandFailed {
        cmd: "icacls".to_string(),
        detail: "Could not resolve USERNAME environment variable".to_string(),
    })?;
    let grant = format!("{username}:(R,W)");
    let out = std::process::Command::new("icacls")
        .arg(target)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(&grant)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !out.status.success() {
        return Err(AppError::CommandFailed {
            cmd: "icacls".to_string(),
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(())
}
