use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::{resolve_bin, std_cmd, tokio_cmd, validate_safe_ssh_alias};
use crate::core::generator::{contains_control_chars, PathContext};
use crate::core::parser::{contract_tilde, expand_tilde};
use crate::error::{AppError, AppResult};
#[cfg(windows)]
use crate::infra::perm_fixer::set_file_mode;
use crate::models::{SshResolvedConfig, SshTestResult, ToolPaths};

/// Interpret `ssh -T` output across GitHub / GitLab / Gitee / Bitbucket / Gitea / custom servers.
pub fn classify_ssh_test_output(output: &str, exit_code: Option<i32>) -> (bool, Option<String>, String) {
    let trimmed = output.trim();
    let lower = trimmed.to_lowercase();

    // GitHub / Gitee / Gitea / Forgejo / Codeberg:
    //   "Hi <user>! You've successfully authenticated..."
    //   Gitee variant: "Hi 昵称(@<user>)! You've successfully authenticated..."
    if lower.contains("successfully authenticated") {
        let auth_line = trimmed
            .lines()
            .find(|line| line.to_ascii_lowercase().contains("successfully authenticated"))
            .unwrap_or(trimmed);
        let raw_user = extract_between(auth_line, "Hi ", "!")
            .or_else(|| extract_between(auth_line, "hi ", "!"))
            .or_else(|| extract_between(trimmed, "Hi ", "!"))
            .or_else(|| extract_between(trimmed, "hi ", "!"));
        let user = raw_user.map(|u| {
            if let Some(handle) = extract_between(&u, "(@", ")") {
                handle
            } else {
                u
            }
        });
        let msg = if let Some(ref u) = user {
            format!("Authenticated as {u}")
        } else {
            "Successfully authenticated".to_string()
        };
        return (true, user, msg);
    }

    // GitLab: "Welcome to GitLab, @<user>!"
    if lower.contains("welcome to gitlab") {
        let gitlab_line = trimmed
            .lines()
            .find(|line| line.to_ascii_lowercase().contains("welcome to gitlab"))
            .unwrap_or(trimmed);
        let after_welcome = gitlab_line
            .to_ascii_lowercase()
            .find("welcome to gitlab")
            .and_then(|pos| gitlab_line.get(pos..))
            .unwrap_or(gitlab_line);
        let user = extract_between(after_welcome, "@", "!")
            .or_else(|| extract_between(after_welcome, "GitLab, ", "!"))
            .or_else(|| extract_between(after_welcome, "gitlab, ", "!"));
        let msg = if let Some(ref u) = user {
            format!("Authenticated to GitLab as @{u}")
        } else {
            "Authenticated to GitLab".to_string()
        };
        return (true, user, msg);
    }

    // Bitbucket: "authenticated via ssh key." / "logged in as <user>."
    if lower.contains("authenticated via ssh key") || lower.contains("logged in as ") {
        let bb_line = trimmed
            .lines()
            .find(|line| line.to_ascii_lowercase().contains("logged in as "))
            .unwrap_or("");
        let user = bb_line
            .to_ascii_lowercase()
            .find("logged in as ")
            .and_then(|pos| bb_line.get(pos + "logged in as ".len()..))
            .map(|rest| {
                let tok = rest.split_whitespace().next().unwrap_or("").trim();
                tok.trim_end_matches('.').trim_end_matches('!').to_string()
            })
            .filter(|u| !u.is_empty());
        let msg = if let Some(ref u) = user {
            format!("Authenticated as {u}")
        } else {
            "Authenticated via SSH key".to_string()
        };
        return (true, user, msg);
    }

    // Coding.net / Aliyun Codeup / generic greeting on exit 0
    if lower.contains("welcome to codeup") || lower.contains("hello ") && exit_code == Some(0) {
        return (true, None, first_non_empty_line(trimmed));
    }

    if lower.contains("bad permissions") || lower.contains("unprotected private key file") {
        return (false, None, "Private key permissions are too open (run permission fix)".to_string());
    }
    if lower.contains("permission denied (publickey") {
        return (
            false,
            None,
            "Permission denied (publickey) — verify .pub is uploaded and key passphrase is loaded in ssh-agent"
                .to_string(),
        );
    }
    if lower.contains("remote host identification has changed") {
        return (false, None, "Host key verification failed (known_hosts mismatch)".to_string());
    }
    if lower.contains("could not resolve hostname") {
        return (false, None, "Could not resolve hostname (check DNS / VPN / SSH alias)".to_string());
    }
    if lower.contains("connection refused") {
        return (false, None, "Connection refused (check port or firewall)".to_string());
    }
    if lower.contains("operation timed out") || lower.contains("connection timed out") {
        return (false, None, "Connection timed out".to_string());
    }

    if exit_code == Some(0) {
        return (true, None, first_non_empty_line(trimmed));
    }

    (
        false,
        None,
        if trimmed.is_empty() {
            format!("SSH exited with status {:?}", exit_code)
        } else {
            first_non_empty_line(trimmed)
        },
    )
}

fn extract_between(hay: &str, start: &str, end: &str) -> Option<String> {
    let s = hay.find(start)? + start.len();
    let rest = &hay[s..];
    let e = rest.find(end)?;
    let val = rest[..e].trim();
    if val.is_empty() {
        None
    } else {
        Some(val.to_string())
    }
}

fn first_non_empty_line(s: &str) -> String {
    s.lines()
        .map(str::trim)
        .find(|l| {
            !l.is_empty()
                && !l.starts_with("Warning: Permanently added")
                && !l.starts_with("OpenSSH_")
                && !l.starts_with("debug1:")
                && !l.starts_with("debug2:")
                && !l.starts_with("debug3:")
        })
        .unwrap_or("Connected")
        .to_string()
}

pub async fn test_ssh_connection(
    tool_paths: &ToolPaths,
    profile_id: String,
    endpoint_id: String,
    target_host: String,
    ssh_config_override: Option<&Path>,
    read_only: bool,
    verbose: bool,
) -> SshTestResult {
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let start = Instant::now();
    let tested_at = Utc::now().to_rfc3339();
    let trimmed_host = target_host.trim();
    let display_cmd = if verbose {
        format!("ssh -Tv {trimmed_host}")
    } else {
        format!("ssh -T {trimmed_host}")
    };
    if trimmed_host.is_empty()
        || trimmed_host.starts_with('-')
        || trimmed_host.chars().any(char::is_whitespace)
        || contains_control_chars(trimmed_host)
    {
        return SshTestResult {
            endpoint_id,
            profile_id,
            target_host,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms: 0,
            summary: "Invalid SSH target host".to_string(),
            raw_output: "Refusing SSH test for empty, whitespace, or option-like host".to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        };
    }

    let host_key_opt = if read_only {
        "StrictHostKeyChecking=yes"
    } else {
        "StrictHostKeyChecking=accept-new"
    };

    let mut cmd = tokio_cmd(&ssh_bin);
    cmd.arg("-T");
    if verbose {
        cmd.arg("-v");
    }
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        host_key_opt,
        "-o",
        "NumberOfPasswordPrompts=0",
    ]);
    if let Some(cfg_path) = ssh_config_override {
        if cfg_path.exists() {
            cmd.arg("-F").arg(cfg_path);
        }
    }
    cmd.arg("--")
        .arg(trimmed_host)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let run = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match run {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
                (true, true) => String::new(),
                (false, true) => stdout.trim().to_string(),
                (true, false) => stderr.trim().to_string(),
                (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
            };
            let exit_code = out.status.code();
            let (success, authenticated_user, summary) =
                classify_ssh_test_output(&combined, exit_code);
            SshTestResult {
                endpoint_id,
                profile_id,
                target_host,
                success,
                authenticated_user,
                exit_code,
                latency_ms,
                summary,
                raw_output: combined,
                tested_at,
                command: display_cmd,
                verbose,
            }
        }
        Ok(Err(e)) => SshTestResult {
            endpoint_id,
            profile_id,
            target_host,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: format!("Failed to launch ssh: {e}"),
            raw_output: e.to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
        Err(_) => SshTestResult {
            endpoint_id,
            profile_id,
            target_host,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: "Timed out after 12 seconds".to_string(),
            raw_output: "ssh -T timed out".to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
    }
}

struct TempSshConfigGuard {
    path: PathBuf,
}

impl TempSshConfigGuard {
    fn create(base_dir: &Path, content: &str) -> AppResult<Self> {
        use std::io::Write;

        let dir = if !base_dir.as_os_str().is_empty() && (base_dir.is_dir() || fs::create_dir_all(base_dir).is_ok()) {
            base_dir.to_path_buf()
        } else {
            std::env::temp_dir()
        };
        let filename = format!(".sshift-probe-cfg-{}", uuid::Uuid::new_v4());
        let open_new = |p: &Path| -> std::io::Result<fs::File> {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            opts.open(p)
        };
        let mut path = dir.join(&filename);
        let mut file = match open_new(&path) {
            Ok(f) => f,
            Err(_) if dir != std::env::temp_dir() => {
                path = std::env::temp_dir().join(&filename);
                open_new(&path)?
            }
            Err(e) => return Err(e.into()),
        };
        file.write_all(content.as_bytes())?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        {
            let _ = set_file_mode(&path, true);
        }
        Ok(Self { path })
    }
}

impl Drop for TempSshConfigGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn quote_ssh_config_val(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.contains([' ', '\t', '"']) {
        format!("\"{}\"", trimmed.replace('"', "\\\""))
    } else {
        trimmed.to_string()
    }
}

/// Probe the authenticated platform username for an arbitrary draft `(hostname, port, user, key_path)`
/// WITHOUT reading private key bytes and WITHOUT saving `~/.ssh/config` first.
/// Uses `-F none` when no `ProxyJump` is set so existing `Host github.com` entries in `~/.ssh/config`
/// can never cause a false-positive fallback; when `ProxyJump` is set, uses a synthetic isolated
/// `Host __sshift_probe__` block followed by `Host !__sshift_probe__ *` + `Include ~/.ssh/config` so
/// jump-host aliases resolve while the target host's `IdentityFile` stays strictly isolated.
#[allow(clippy::too_many_arguments)]
pub async fn probe_ssh_identity(
    paths: &PathContext,
    tool_paths: &ToolPaths,
    hostname: &str,
    port: u16,
    user: &str,
    key_path: &str,
    proxy_jump: Option<&str>,
    proxy_command: Option<&str>,
    read_only: bool,
    verbose: bool,
) -> AppResult<SshTestResult> {
    let hn = hostname.trim();
    let usr = if user.trim().is_empty() { "git" } else { user.trim() };
    let kp = key_path.trim();

    if hn.is_empty()
        || hn.starts_with('-')
        || hn.chars().any(char::is_whitespace)
        || contains_control_chars(hn)
    {
        return Err(AppError::Validation("Invalid hostname for SSH probe".to_string()));
    }
    if usr.starts_with('-') || usr.chars().any(char::is_whitespace) || contains_control_chars(usr) {
        return Err(AppError::Validation("Invalid SSH user".to_string()));
    }
    if kp.is_empty() || contains_control_chars(kp) {
        return Err(AppError::Validation("Please select an SSH private key first".to_string()));
    }

    let expanded_key = expand_tilde(kp, &paths.home_dir);
    if !expanded_key.is_file() {
        return Err(AppError::NotFound(format!("SSH key not found: {kp}")));
    }

    let clean_pj = proxy_jump.map(str::trim).filter(|s| !s.is_empty());
    if let Some(pj) = clean_pj {
        if contains_control_chars(pj) {
            return Err(AppError::Validation("Invalid ProxyJump value".to_string()));
        }
    }
    let clean_pc = proxy_command.map(str::trim).filter(|s| !s.is_empty());
    if let Some(pc) = clean_pc {
        if contains_control_chars(pc) {
            return Err(AppError::Validation("Invalid ProxyCommand value".to_string()));
        }
    }

    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let start = Instant::now();
    let tested_at = Utc::now().to_rfc3339();
    let target = format!("{usr}@{hn}");
    let display_target = if port != 22 && port != 0 {
        format!("{hn}:{port}")
    } else {
        hn.to_string()
    };
    let display_key = contract_tilde(&expanded_key, &paths.home_dir);
    let display_cmd = format!(
        "ssh {} -i {}{} {}",
        if verbose { "-Tv" } else { "-T" },
        display_key,
        if port != 22 && port != 0 {
            format!(" -p {port}")
        } else {
            String::new()
        },
        target
    );
    let host_key_opt = if read_only {
        "StrictHostKeyChecking=yes"
    } else {
        "StrictHostKeyChecking=accept-new"
    };

    let mut cmd = tokio_cmd(&ssh_bin);
    cmd.arg("-T");
    if verbose {
        cmd.arg("-v");
    }

    // When `ProxyJump` is set and `~/.ssh/config` exists, run against an isolated synthetic alias
    // followed by `Host !__sshift_probe__ *` + `Include ~/.ssh/config` so bastion aliases resolve
    // cleanly without ever inheriting `Host *` or `Host github.com` keys from `~/.ssh/config`.
    let probe_cfg_guard = if let Some(pj) = clean_pj {
        if fs::symlink_metadata(&paths.ssh_config_path)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
        {
            let mut lines = vec![
                "Host __sshift_probe__".to_string(),
                format!("    HostName {hn}"),
                format!("    User {usr}"),
                format!(
                    "    IdentityFile {}",
                    quote_ssh_config_val(&expanded_key.to_string_lossy())
                ),
                "    IdentitiesOnly yes".to_string(),
                format!("    ProxyJump {pj}"),
            ];
            if port != 22 && port != 0 {
                lines.push(format!("    Port {port}"));
            }
            if let Some(pc) = clean_pc {
                lines.push(format!("    ProxyCommand {pc}"));
            }
            // Conditionally Include `~/.ssh/config` ONLY for non-probe hosts (e.g. ProxyJump bastions)
            // so `Host *` IdentityFile directives in `~/.ssh/config` can never leak into `__sshift_probe__`.
            lines.push("Host !__sshift_probe__ *".to_string());
            lines.push(format!(
                "    Include {}",
                quote_ssh_config_val(&paths.ssh_config_path.to_string_lossy())
            ));
            Some(TempSshConfigGuard::create(
                &paths.app_data_dir,
                &format!("{}\n", lines.join("\n")),
            )?)
        } else {
            None
        }
    } else {
        None
    };

    if let Some(ref guard) = probe_cfg_guard {
        cmd.arg("-F")
            .arg(&guard.path)
            .args([
                "-o",
                "BatchMode=yes",
                "-o",
                "ConnectTimeout=8",
                "-o",
                host_key_opt,
                "-o",
                "NumberOfPasswordPrompts=0",
                "--",
                "__sshift_probe__",
            ]);
    } else {
        cmd.args([
            "-F",
            "none",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            host_key_opt,
            "-o",
            "NumberOfPasswordPrompts=0",
            "-i",
        ])
        .arg(&expanded_key);

        if port != 22 && port != 0 {
            cmd.arg("-p").arg(port.to_string());
        }
        if let Some(pj) = clean_pj {
            cmd.arg("-o").arg(format!("ProxyJump={pj}"));
        }
        if let Some(pc) = clean_pc {
            cmd.arg("-o").arg(format!("ProxyCommand={pc}"));
        }

        cmd.arg("--").arg(&target);
    }

    cmd.env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let run = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await;
    drop(probe_cfg_guard);
    let latency_ms = start.elapsed().as_millis() as u64;

    let res = match run {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
                (true, true) => String::new(),
                (false, true) => stdout.trim().to_string(),
                (true, false) => stderr.trim().to_string(),
                (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
            };
            let exit_code = out.status.code();
            let (success, authenticated_user, summary) =
                classify_ssh_test_output(&combined, exit_code);
            SshTestResult {
                endpoint_id: "probe".to_string(),
                profile_id: "probe".to_string(),
                target_host: display_target,
                success,
                authenticated_user,
                exit_code,
                latency_ms,
                summary,
                raw_output: combined,
                tested_at,
                command: display_cmd,
                verbose,
            }
        }
        Ok(Err(e)) => SshTestResult {
            endpoint_id: "probe".to_string(),
            profile_id: "probe".to_string(),
            target_host: display_target,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: format!("Failed to launch ssh: {e}"),
            raw_output: e.to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
        Err(_) => SshTestResult {
            endpoint_id: "probe".to_string(),
            profile_id: "probe".to_string(),
            target_host: display_target,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: "Timed out after 12 seconds".to_string(),
            raw_output: "ssh -T timed out".to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
    };
    Ok(res)
}

pub fn resolve_ssh_host(
    tool_paths: &ToolPaths,
    host: &str,
    ssh_config_override: Option<&Path>,
) -> Option<SshResolvedConfig> {
    let trimmed = host.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(char::is_whitespace)
        || contains_control_chars(trimmed)
    {
        return None;
    }
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let mut cmd = std_cmd(&ssh_bin);
    cmd.arg("-G");
    if let Some(cfg_path) = ssh_config_override {
        if cfg_path.exists() {
            cmd.arg("-F").arg(cfg_path);
        }
    }
    cmd.arg("--")
        .arg(trimmed)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null());
    let out = cmd.output().ok()?;
    if !out.status.success() {
        return None;
    }

    let mut hostname = None;
    let mut port = None;
    let mut user = None;
    let mut identity_files = Vec::new();
    let mut identities_only = false;

    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let mut parts = line.splitn(2, ' ');
        let key = parts.next().unwrap_or("").to_lowercase();
        let val = parts.next().unwrap_or("").trim();
        match key.as_str() {
            "hostname" => hostname = Some(val.to_string()),
            "port" => port = val.parse::<u16>().ok(),
            "user" => user = Some(val.to_string()),
            "identityfile" => identity_files.push(val.to_string()),
            "identitiesonly" => identities_only = val.eq_ignore_ascii_case("yes"),
            _ => {}
        }
    }

    Some(SshResolvedConfig {
        input_host: trimmed.to_string(),
        hostname,
        port,
        user,
        identity_files,
        identities_only,
    })
}

/// Non-interactive connectivity & key authentication check for a standalone SSH host.
/// Always uses `StrictHostKeyChecking=yes` so unknown server fingerprints require explicit terminal confirmation.
pub async fn test_ssh_host_connectivity(
    tool_paths: &ToolPaths,
    host_id: String,
    alias: String,
    ssh_config_override: Option<&Path>,
    verbose: bool,
) -> SshTestResult {
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let start = Instant::now();
    let tested_at = Utc::now().to_rfc3339();
    let safe_alias = match validate_safe_ssh_alias(&alias) {
        Ok(a) => a,
        Err(e) => {
            return SshTestResult {
                endpoint_id: host_id,
                profile_id: "ssh_host".to_string(),
                target_host: alias.clone(),
                success: false,
                authenticated_user: None,
                exit_code: None,
                latency_ms: 0,
                summary: e.to_string(),
                raw_output: e.to_string(),
                tested_at,
                command: format!("ssh {} {} true", if verbose { "-Tv" } else { "-T" }, alias),
                verbose,
            };
        }
    };
    let display_cmd = if verbose {
        format!("ssh -Tv {safe_alias} true")
    } else {
        format!("ssh -T {safe_alias} true")
    };

    let mut cmd = tokio_cmd(&ssh_bin);
    cmd.arg("-T");
    if verbose {
        cmd.arg("-v");
    }
    cmd.args([
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "NumberOfPasswordPrompts=0",
    ]);
    if let Some(cfg_path) = ssh_config_override {
        if cfg_path.exists() {
            cmd.arg("-F").arg(cfg_path);
        }
    }
    cmd.arg("--")
        .arg(&safe_alias)
        .arg("true")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let run = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await;
    let latency_ms = start.elapsed().as_millis() as u64;

    match run {
        Ok(Ok(out)) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let combined = match (stdout.trim().is_empty(), stderr.trim().is_empty()) {
                (true, true) => String::new(),
                (false, true) => stdout.trim().to_string(),
                (true, false) => stderr.trim().to_string(),
                (false, false) => format!("{}\n{}", stdout.trim(), stderr.trim()),
            };
            let exit_code = out.status.code();
            let lower = combined.to_lowercase();
            let (success, summary) = if out.status.success() {
                (true, "SSH key authentication succeeded".to_string())
            } else if lower.contains("host key verification failed")
                || lower.contains("remote host identification has changed")
            {
                (
                    false,
                    "Host key not verified yet — connect in Terminal first to trust fingerprint"
                        .to_string(),
                )
            } else if lower.contains("bad permissions")
                || lower.contains("unprotected private key file")
            {
                (
                    false,
                    "Private key permissions are too open (run permission fix)".to_string(),
                )
            } else if lower.contains("permission denied") {
                (
                    false,
                    "Server reachable, but SSH authentication was rejected (Permission denied)"
                        .to_string(),
                )
            } else if lower.contains("could not resolve hostname") {
                (false, "Could not resolve hostname".to_string())
            } else if lower.contains("connection refused") {
                (false, "Connection refused (check IP/port and sshd)".to_string())
            } else if lower.contains("timed out") {
                (false, "Connection timed out".to_string())
            } else if !combined.is_empty() {
                (false, first_non_empty_line(&combined))
            } else {
                (
                    false,
                    format!("SSH exited with code {}", exit_code.unwrap_or(-1)),
                )
            };
            SshTestResult {
                endpoint_id: host_id,
                profile_id: "ssh_host".to_string(),
                target_host: safe_alias,
                success,
                authenticated_user: None,
                exit_code,
                latency_ms,
                summary,
                raw_output: combined,
                tested_at,
                command: display_cmd,
                verbose,
            }
        }
        Ok(Err(e)) => SshTestResult {
            endpoint_id: host_id,
            profile_id: "ssh_host".to_string(),
            target_host: safe_alias,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: format!("Failed to launch ssh: {e}"),
            raw_output: e.to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
        Err(_) => SshTestResult {
            endpoint_id: host_id,
            profile_id: "ssh_host".to_string(),
            target_host: safe_alias,
            success: false,
            authenticated_user: None,
            exit_code: None,
            latency_ms,
            summary: "Timed out after 12 seconds".to_string(),
            raw_output: "ssh connectivity test timed out".to_string(),
            tested_at,
            command: display_cmd,
            verbose,
        },
    }
}
