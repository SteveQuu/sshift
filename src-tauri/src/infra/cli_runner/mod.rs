mod keys;
mod ssh_probe;
mod terminals;
#[cfg(test)]
mod tests;

pub(crate) use keys::{build_external_key_references, same_key_name};
pub use keys::{
    delete_ssh_key_to_trash, generate_ssh_key, import_ssh_key, invalidate_passphrase_cache,
    read_ssh_public_key, regenerate_ssh_public_key, rename_ssh_key_files, scan_ssh_keys,
    validate_safe_key_filename,
};
pub use ssh_probe::{
    probe_ssh_identity, remove_known_host_entries, resolve_ssh_host, test_ssh_connection,
    test_ssh_host_connectivity,
};
pub use terminals::{
    detect_installed_terminals, open_directory_in_terminal, open_ssh_host_in_terminal,
    validate_safe_ssh_alias,
};

#[cfg(target_os = "macos")]
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tokio::process::Command as TokioCommand;

use crate::core::generator::{contains_control_chars, PathContext};
use crate::infra::perm_fixer::check_ssh_dir_permission;
use crate::models::{EnvironmentHealth, ToolPaths};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[cfg(target_os = "macos")]
pub(crate) fn augmented_macos_path() -> OsString {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    for extra in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let p = PathBuf::from(extra);
        if !dirs.iter().any(|d| d == &p) {
            dirs.push(p);
        }
    }
    std::env::join_paths(dirs).unwrap_or_else(|_| OsString::from("/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin"))
}

pub(super) fn std_cmd(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "macos")]
    {
        cmd.env("PATH", augmented_macos_path());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub(super) fn tokio_cmd(program: &str) -> TokioCommand {
    let mut cmd = TokioCommand::new(program);
    cmd.kill_on_drop(true);
    #[cfg(target_os = "macos")]
    {
        cmd.env("PATH", augmented_macos_path());
    }
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub(super) fn resolve_bin(override_path: &Option<String>, default_name: &str) -> String {
    override_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_name)
        .to_string()
}

/// Spawn an interactive child process without leaking Unix zombie (`<defunct>`) entries
/// in the long-lived tray daemon.
#[cfg(not(target_os = "windows"))]
pub(crate) fn spawn_detached(cmd: &mut Command) -> std::io::Result<()> {
    let child = cmd.spawn()?;
    #[cfg(unix)]
    {
        let mut child = child;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    #[cfg(not(unix))]
    {
        let _ = child;
    }
    Ok(())
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && (meta.permissions().mode() & 0o111) != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

fn locate_executable(bin: &str) -> Option<String> {
    let trimmed = bin.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || contains_control_chars(trimmed) {
        return None;
    }
    let p = Path::new(trimmed);

    #[cfg(target_os = "windows")]
    let windows_exts: Vec<String> = std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_string())
        .split(';')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    let resolve_candidate = |base: &Path| -> Option<PathBuf> {
        if is_executable_file(base) {
            return Some(base.to_path_buf());
        }
        #[cfg(target_os = "windows")]
        if base.extension().is_none() {
            for ext in &windows_exts {
                let mut os = base.as_os_str().to_os_string();
                os.push(ext);
                let cand = PathBuf::from(os);
                if is_executable_file(&cand) {
                    return Some(cand);
                }
            }
        }
        None
    };

    if p.is_absolute() || trimmed.contains('/') || trimmed.contains('\\') {
        return resolve_candidate(p).map(|found| found.to_string_lossy().to_string());
    }

    #[cfg(target_os = "macos")]
    let path_os = augmented_macos_path();
    #[cfg(not(target_os = "macos"))]
    let path_os = std::env::var_os("PATH").unwrap_or_default();

    for dir in std::env::split_paths(&path_os) {
        if let Some(found) = resolve_candidate(&dir.join(trimmed)) {
            return Some(found.to_string_lossy().to_string());
        }
    }
    None
}

pub fn parse_git_version(raw: &str) -> Option<(String, bool)> {
    // e.g. "git version 2.39.5 (Apple Git-154)" or "git version 2.47.1.windows.1"
    for token in raw.split_whitespace() {
        let mut parts = token.split('.');
        if let (Some(maj_s), Some(min_s)) = (parts.next(), parts.next()) {
            if let (Ok(maj), Ok(min)) = (maj_s.parse::<u32>(), min_s.parse::<u32>()) {
                let patch = parts
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .map(|p| format!(".{p}"))
                    .unwrap_or_default();
                let supported = maj > 2 || (maj == 2 && min >= 36);
                return Some((format!("{maj}.{min}{patch}"), supported));
            }
        }
    }
    None
}

fn probe_git_version_only(tool_paths: &ToolPaths) -> (bool, Option<String>, bool) {
    let git_bin = resolve_bin(&tool_paths.git, "git");
    #[cfg(target_os = "windows")]
    let null_dev = "NUL";
    #[cfg(not(target_os = "windows"))]
    let null_dev = "/dev/null";

    match std_cmd(&git_bin)
        .arg("--version")
        .env("GIT_CONFIG_GLOBAL", null_dev)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
    {
        Ok(out) if out.status.success() => {
            let txt = String::from_utf8_lossy(&out.stdout);
            match parse_git_version(&txt) {
                Some((ver, sup)) => (true, Some(ver), sup),
                None => (true, Some(txt.trim().to_string()), false),
            }
        }
        _ => (false, None, false),
    }
}

/// Lightweight Git-version probe used during `preview_apply` and `apply_changes` to avoid
/// spawning `ssh -V`, `ssh-add -l`, and executable lookup subprocesses on every preview.
pub fn probe_git_health(paths: &PathContext, tool_paths: &ToolPaths) -> EnvironmentHealth {
    let (git_available, git_version, git_version_supported) = probe_git_version_only(tool_paths);
    EnvironmentHealth {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        home_dir: paths.home_dir.to_string_lossy().to_string(),
        ssh_dir: paths.ssh_dir.to_string_lossy().to_string(),
        git_available,
        git_version,
        git_version_supported,
        git_path: None,
        ssh_available: true,
        ssh_version: None,
        ssh_path: None,
        ssh_keygen_available: true,
        ssh_agent_available: false,
        ssh_dir_permission_ok: true,
        ssh_dir_permission_mode: String::new(),
    }
}

pub fn probe_environment(paths: &PathContext, tool_paths: &ToolPaths) -> EnvironmentHealth {
    let git_bin = resolve_bin(&tool_paths.git, "git");
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let add_bin = resolve_bin(&tool_paths.ssh_add, "ssh-add");

    let (git_available, git_version, git_version_supported) = probe_git_version_only(tool_paths);

    let (ssh_available, ssh_version) = match std_cmd(&ssh_bin).arg("-V").output() {
        Ok(out) => {
            // OpenSSH writes `ssh -V` to stderr
            let combined = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            let first = combined.lines().next().unwrap_or("").trim().to_string();
            (!first.is_empty(), if first.is_empty() { None } else { Some(first) })
        }
        Err(_) => (false, None),
    };

    let ssh_keygen_available = locate_executable(&keygen_bin).is_some();
    let ssh_agent_available = match std_cmd(&add_bin).arg("-l").output() {
        Ok(out) => matches!(out.status.code(), Some(0) | Some(1)),
        Err(_) => false,
    };

    let (ssh_dir_permission_ok, ssh_dir_permission_mode) = check_ssh_dir_permission(&paths.ssh_dir);

    EnvironmentHealth {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        home_dir: paths.home_dir.to_string_lossy().to_string(),
        ssh_dir: paths.ssh_dir.to_string_lossy().to_string(),
        git_available,
        git_version,
        git_version_supported,
        git_path: locate_executable(&git_bin),
        ssh_available,
        ssh_version,
        ssh_path: locate_executable(&ssh_bin),
        ssh_keygen_available,
        ssh_agent_available,
        ssh_dir_permission_ok,
        ssh_dir_permission_mode,
    }
}
