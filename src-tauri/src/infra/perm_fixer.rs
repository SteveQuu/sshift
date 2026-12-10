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
                let stdout = String::from_utf8_lossy(&out.stdout);
                let risky = parse_windows_icacls_risky(&stdout, &key_path.to_string_lossy());
                if risky {
                    (
                        false,
                        "Inherited/Open ACL".to_string(),
                        "Contains inherited or broad group permissions; click Fix to tighten via icacls"
                            .to_string(),
                    )
                } else {
                    (
                        true,
                        "Restricted ACL".to_string(),
                        "Owner-restricted ACL".to_string(),
                    )
                }
            }
            Ok(out) => {
                let detail = combine_command_output(&out.stdout, &out.stderr);
                (
                    false,
                    "ACL (unverified)".to_string(),
                    if detail.is_empty() {
                        format!("icacls exited with status {:?}", out.status.code())
                    } else {
                        format!("Unable to verify ACL via icacls: {detail}")
                    },
                )
            }
            Err(e) => (
                false,
                "ACL (unverified)".to_string(),
                format!("Unable to run icacls: {e}"),
            ),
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
fn combine_command_output(stdout: &[u8], stderr: &[u8]) -> String {
    let out = String::from_utf8_lossy(stdout).trim().to_string();
    let err = String::from_utf8_lossy(stderr).trim().to_string();
    match (out.is_empty(), err.is_empty()) {
        (true, true) => String::new(),
        (false, true) => out,
        (true, false) => err,
        (false, false) => format!("{out}\n{err}"),
    }
}

#[cfg(any(target_os = "windows", test))]
fn parse_whoami_sid(csv_output: &str) -> Option<String> {
    let line = csv_output.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (_, second) = line.rsplit_once(',')?;
    let sid = second.trim().trim_matches('"').trim();
    if sid.starts_with("S-1-") && sid.chars().all(|c| c.is_ascii_digit() || c == 'S' || c == '-') {
        Some(sid.to_string())
    } else {
        None
    }
}

#[cfg(any(target_os = "windows", test))]
fn strip_icacls_path_prefix<'a>(line: &'a str, key_path: &str) -> &'a str {
    let trimmed_path = key_path.trim().trim_matches('"');
    if !trimmed_path.is_empty() && line.len() >= trimmed_path.len() {
        if let Some(prefix) = line.get(..trimmed_path.len()) {
            if prefix.eq_ignore_ascii_case(trimmed_path) {
                let rest = &line[trimmed_path.len()..];
                if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                    return rest.trim_start();
                }
            }
        }
    }
    line.trim_start()
}

#[cfg(any(target_os = "windows", test))]
fn parse_windows_icacls_risky(stdout: &str, key_path: &str) -> bool {
    for raw_line in stdout.lines() {
        let rest = strip_icacls_path_prefix(raw_line, key_path).trim();
        if rest.is_empty() {
            continue;
        }
        let Some((principal, perms)) = rest.split_once(':') else {
            continue;
        };
        let principal_low = principal.trim().to_ascii_lowercase();
        let perms_low = perms.trim().to_ascii_lowercase();
        if matches!(
            principal_low.as_str(),
            "everyone" | "builtin\\users" | "authenticated users" | "nt authority\\authenticated users"
        ) || perms_low.contains("(i)")
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn resolve_windows_principal() -> AppResult<String> {
    if let Ok(out) = std::process::Command::new("whoami")
        .args(["/user", "/fo", "csv", "/nh"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Some(sid) = parse_whoami_sid(&stdout) {
                return Ok(format!("*{sid}"));
            }
        }
    }
    let username = std::env::var("USERNAME")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::CommandFailed {
            cmd: "icacls".to_string(),
            detail: "Could not resolve current user SID or USERNAME environment variable"
                .to_string(),
        })?;
    if let Some(domain) = std::env::var("USERDOMAIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
    {
        return Ok(format!("{domain}\\{username}"));
    }
    Ok(username)
}

#[cfg(target_os = "windows")]
fn apply_windows_icacls(target: &Path) -> AppResult<()> {
    let principal = resolve_windows_principal()?;
    let grant = if target.is_dir() {
        format!("{principal}:(OI)(CI)F")
    } else {
        format!("{principal}:(F)")
    };
    let out = std::process::Command::new("icacls")
        .arg(target)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(&grant)
        .creation_flags(CREATE_NO_WINDOW)
        .output()?;
    if !out.status.success() {
        let detail = combine_command_output(&out.stdout, &out.stderr);
        return Err(AppError::CommandFailed {
            cmd: "icacls".to_string(),
            detail: if detail.is_empty() {
                format!("icacls exited with status {:?}", out.status.code())
            } else {
                detail
            },
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_whoami_sid_csv() {
        let csv = "\"ACME\\\\alice\",\"S-1-5-21-3623811015-3361044348-30300820-1013\"\r\n";
        assert_eq!(
            parse_whoami_sid(csv).as_deref(),
            Some("S-1-5-21-3623811015-3361044348-30300820-1013")
        );
        assert_eq!(parse_whoami_sid("unexpected output"), None);
    }

    #[test]
    fn strips_echoed_path_prefix_before_checking_icacls_flags() {
        let key_path = r"C:\Users\alice (i)\.ssh\id_ed25519";
        let safe = "C:\\Users\\alice (i)\\.ssh\\id_ed25519 ACME\\alice:(F)\r\n\r\nSuccessfully processed 1 files; Failed processing 0 files\r\n";
        assert!(!parse_windows_icacls_risky(safe, key_path));

        let inherited = "C:\\Users\\alice (i)\\.ssh\\id_ed25519 ACME\\alice:(I)(F)\r\n";
        assert!(parse_windows_icacls_risky(inherited, key_path));
    }
}
