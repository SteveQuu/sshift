use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tokio::process::Command as TokioCommand;

use crate::core::generator::PathContext;
use crate::core::parser::{contract_tilde, expand_tilde};
use crate::error::{AppError, AppResult};
use crate::infra::perm_fixer::{
    check_key_permission, check_ssh_dir_permission, fix_key_permission, fix_ssh_dir_permission,
};
use crate::models::{
    EnvironmentHealth, GenerateKeyRequest, KeyAlgorithm, KeyReference, ManagedConfig,
    SshKeyMeta, SshResolvedConfig, SshTestResult, ToolPaths,
};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn std_cmd(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn tokio_cmd(program: &str) -> TokioCommand {
    #[allow(unused_mut)]
    let mut cmd = TokioCommand::new(program);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn resolve_bin(override_path: &Option<String>, default_name: &str) -> String {
    override_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_name)
        .to_string()
}

fn locate_executable(bin: &str) -> Option<String> {
    let p = Path::new(bin);
    if p.is_absolute() && p.exists() {
        return Some(p.to_string_lossy().to_string());
    }
    #[cfg(target_os = "windows")]
    let finder = "where";
    #[cfg(not(target_os = "windows"))]
    let finder = "which";

    let out = std_cmd(finder).arg(bin).output().ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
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

pub fn probe_environment(paths: &PathContext, tool_paths: &ToolPaths) -> EnvironmentHealth {
    let git_bin = resolve_bin(&tool_paths.git, "git");
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let add_bin = resolve_bin(&tool_paths.ssh_add, "ssh-add");

    #[cfg(target_os = "windows")]
    let null_dev = "NUL";
    #[cfg(not(target_os = "windows"))]
    let null_dev = "/dev/null";

    let (git_available, git_version, git_version_supported) = match std_cmd(&git_bin)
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
    };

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

pub fn list_agent_fingerprints(tool_paths: &ToolPaths) -> HashSet<String> {
    let add_bin = resolve_bin(&tool_paths.ssh_add, "ssh-add");
    let mut set = HashSet::new();
    if let Ok(out) = std_cmd(&add_bin).args(["-l", "-E", "sha256"]).output() {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                // Format: "256 SHA256:xxxx comment (ED25519)"
                if let Some(fp) = line.split_whitespace().nth(1) {
                    if fp.starts_with("SHA256:") {
                        set.insert(fp.to_string());
                    }
                }
            }
        }
    }
    set
}

fn parse_algorithm_str(s: &str) -> KeyAlgorithm {
    let lower = s.to_lowercase();
    if lower.contains("ed25519") {
        KeyAlgorithm::Ed25519
    } else if lower.contains("rsa") {
        KeyAlgorithm::Rsa
    } else if lower.contains("ecdsa") {
        KeyAlgorithm::Ecdsa
    } else if lower.contains("dsa") {
        KeyAlgorithm::Dsa
    } else {
        KeyAlgorithm::Unknown
    }
}

fn parse_keygen_fingerprint_line(line: &str) -> (Option<u32>, Option<String>, KeyAlgorithm, String) {
    // Format: "256 SHA256:abc... comment here (ED25519)"
    let trimmed = line.trim();
    let mut parts = trimmed.splitn(3, ' ');
    let bits = parts.next().and_then(|b| b.parse::<u32>().ok());
    let fp = parts
        .next()
        .filter(|s| s.starts_with("SHA256:") || s.contains(':'))
        .map(|s| s.to_string());
    let rest = parts.next().unwrap_or("");
    let (comment, algo) = if let (Some(lp), Some(rp)) = (rest.rfind('('), rest.rfind(')')) {
        if lp < rp {
            let algo_str = &rest[lp + 1..rp];
            let comment_str = rest[..lp].trim();
            (comment_str.to_string(), parse_algorithm_str(algo_str))
        } else {
            (rest.trim().to_string(), KeyAlgorithm::Unknown)
        }
    } else {
        (rest.trim().to_string(), KeyAlgorithm::Unknown)
    };
    (bits, fp, algo, comment)
}

fn is_non_key_filename(name: &str) -> bool {
    let lower = name.to_lowercase();
    matches!(
        lower.as_str(),
        "config"
            | "known_hosts"
            | "known_hosts.old"
            | "authorized_keys"
            | "authorized_keys2"
            | "environment"
            | "rc"
            | "moduli"
            | ".ds_store"
            | "readme"
            | "readme.md"
    ) || lower.starts_with('.')
        || lower.ends_with(".bak")
        || lower.ends_with(".old")
        || lower.ends_with(".tmp")
        || lower.ends_with(".log")
        || lower.ends_with(".sock")
        || lower.ends_with(".conf")
        || lower.ends_with("-cert.pub")
}

/// Checks if a private key requires a passphrase without ever reading key bytes into Rust.
fn probe_key_has_passphrase(keygen_bin: &str, key_path: &Path) -> Option<bool> {
    let status = std_cmd(keygen_bin)
        .args(["-y", "-P", "", "-f"])
        .arg(key_path)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("DISPLAY", "")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    // Exit 0 means unlocked with empty passphrase -> no passphrase.
    // Non-zero means encrypted with passphrase (or invalid format).
    Some(!status.success())
}

fn build_key_references(config: &ManagedConfig, home_dir: &Path) -> BTreeMap<String, Vec<KeyReference>> {
    let mut map: BTreeMap<String, Vec<KeyReference>> = BTreeMap::new();
    for profile in &config.profiles {
        for ep in &profile.endpoints {
            if ep.key_id.is_empty() && ep.key_path.is_empty() {
                continue;
            }
            let normalized_name = if !ep.key_path.trim().is_empty() {
                let p = expand_tilde(&ep.key_path, home_dir);
                p.file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| ep.key_id.clone())
            } else {
                ep.key_id.clone()
            };
            let host_with_port = if ep.port != 22 {
                format!("{}:{}", ep.hostname, ep.port)
            } else {
                ep.hostname.clone()
            };
            let alias_list: Vec<&str> = ep
                .aliases
                .iter()
                .map(|a| a.trim())
                .filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(&ep.hostname))
                .collect();
            let endpoint_label = if alias_list.is_empty() {
                host_with_port
            } else if ep.is_default_host {
                format!("{} · {}", host_with_port, alias_list.join(", "))
            } else {
                format!("{} → {}", alias_list.join(", "), host_with_port)
            };
            map.entry(normalized_name).or_default().push(KeyReference {
                profile_id: profile.id.clone(),
                profile_name: profile.name.clone(),
                profile_color: profile.color.clone(),
                endpoint_id: ep.id.clone(),
                endpoint_label,
            });
        }
    }
    map
}

/// Scan `~/.ssh/` for SSH keys. Strictly NEVER reads private key contents!
pub fn scan_ssh_keys(
    paths: &PathContext,
    config: &ManagedConfig,
    tool_paths: &ToolPaths,
) -> AppResult<Vec<SshKeyMeta>> {
    if !paths.ssh_dir.exists() {
        return Ok(Vec::new());
    }

    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let agent_fps = list_agent_fingerprints(tool_paths);
    let refs_map = build_key_references(config, &paths.home_dir);

    let mut base_names: BTreeMap<String, (Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();

    for entry in fs::read_dir(&paths.ssh_dir)? {
        let entry = entry?;
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_non_key_filename(&name) {
            continue;
        }
        if let Some(stem) = name.strip_suffix(".pub") {
            if is_non_key_filename(stem) {
                continue;
            }
            base_names.entry(stem.to_string()).or_default().1 = Some(path);
        } else {
            // Skip suspiciously large files (SSH private keys are tiny, < 64 KB)
            if meta.len() > 65_536 {
                continue;
            }
            base_names.entry(name).or_default().0 = Some(path);
        }
    }

    let mut keys = Vec::new();
    for (name, (priv_opt, pub_opt)) in base_names {
        let has_private = priv_opt.is_some();
        let likely_key_name = name.starts_with("id_")
            || name.ends_with(".pem")
            || name.ends_with(".key")
            || name.contains("ed25519")
            || name.contains("rsa")
            || name.contains("ecdsa")
            || refs_map.contains_key(&name);

        // Only inspect .pub-less files if they look like a key or pass `ssh-keygen -lf`
        if pub_opt.is_none() && !likely_key_name {
            continue;
        }

        // Read ONLY `.pub` text, NEVER private key bytes!
        let public_key_text = pub_opt
            .as_ref()
            .and_then(|p| fs::read_to_string(p).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let fingerprint_target = pub_opt.as_ref().or(priv_opt.as_ref());
        let (mut bits, mut fingerprint_sha256, mut algorithm, mut comment) =
            (None, None, KeyAlgorithm::Unknown, String::new());

        if let Some(target) = fingerprint_target {
            if let Ok(out) = std_cmd(&keygen_bin)
                .args(["-lf"])
                .arg(target)
                .args(["-E", "sha256"])
                .env("SSH_ASKPASS_REQUIRE", "never")
                .stdin(Stdio::null())
                .output()
            {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    if let Some(first) = stdout.lines().next() {
                        let parsed = parse_keygen_fingerprint_line(first);
                        bits = parsed.0;
                        fingerprint_sha256 = parsed.1;
                        algorithm = parsed.2;
                        comment = parsed.3;
                    }
                }
            }
        }

        // Fallback algorithm & comment parsing from `.pub` content alone
        if let Some(ref pub_txt) = public_key_text {
            let mut parts = pub_txt.splitn(3, ' ');
            if let Some(key_type) = parts.next() {
                if algorithm == KeyAlgorithm::Unknown {
                    algorithm = parse_algorithm_str(key_type);
                }
            }
            let _ = parts.next();
            if comment.is_empty() || comment == "no comment" {
                if let Some(c) = parts.next() {
                    comment = c.trim().to_string();
                }
            }
        }

        // Skip unrecognized non-key files that have neither a valid `.pub` nor fingerprint
        if pub_opt.is_none() && fingerprint_sha256.is_none() && !refs_map.contains_key(&name) {
            continue;
        }

        let primary_path = priv_opt
            .clone()
            .or_else(|| pub_opt.clone())
            .unwrap_or_else(|| paths.ssh_dir.join(&name));

        let (permission_ok, permission_mode, permission_detail) = if let Some(ref p) = priv_opt {
            check_key_permission(p)
        } else {
            (true, "pub-only".to_string(), "Public key only".to_string())
        };

        let has_passphrase = priv_opt
            .as_ref()
            .and_then(|p| probe_key_has_passphrase(&keygen_bin, p));

        let in_ssh_agent = fingerprint_sha256
            .as_ref()
            .map(|fp| agent_fps.contains(fp))
            .unwrap_or(false);

        let modified_at = fs::metadata(&primary_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|st| DateTime::<Utc>::from(st).to_rfc3339());

        let referenced_by = refs_map.get(&name).cloned().unwrap_or_default();

        keys.push(SshKeyMeta {
            id: name.clone(),
            filename: name,
            path: primary_path.to_string_lossy().to_string(),
            display_path: contract_tilde(&primary_path, &paths.home_dir),
            public_key_path: pub_opt.map(|p| p.to_string_lossy().to_string()),
            algorithm,
            bits,
            fingerprint_sha256,
            comment,
            public_key_text,
            has_private_key: has_private,
            permission_ok,
            permission_mode,
            permission_detail,
            has_passphrase,
            in_ssh_agent,
            modified_at,
            referenced_by,
        });
    }

    keys.sort_by(|a, b| {
        b.referenced_by
            .len()
            .cmp(&a.referenced_by.len())
            .then_with(|| a.filename.cmp(&b.filename))
    });

    Ok(keys)
}

pub fn validate_safe_key_filename(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("Key filename cannot be empty".to_string()));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.starts_with('.')
        || trimmed.ends_with(".pub")
        || trimmed.contains(char::is_whitespace)
    {
        return Err(AppError::Validation(
            "Invalid key filename: must be a single name without spaces, slashes, '..' or '.pub'"
                .to_string(),
        ));
    }
    if is_non_key_filename(trimmed) {
        return Err(AppError::Validation(format!(
            "Reserved filename cannot be used for an SSH key: {trimmed}"
        )));
    }
    Ok(trimmed.to_string())
}

pub fn generate_ssh_key(
    paths: &PathContext,
    config: &ManagedConfig,
    tool_paths: &ToolPaths,
    req: &GenerateKeyRequest,
) -> AppResult<SshKeyMeta> {
    let filename = validate_safe_key_filename(&req.filename)?;
    fix_ssh_dir_permission(&paths.ssh_dir)?;

    let target_path = paths.ssh_dir.join(&filename);
    if target_path.exists() || paths.ssh_dir.join(format!("{filename}.pub")).exists() {
        return Err(AppError::Validation(format!(
            "A key named '{filename}' already exists in ~/.ssh/"
        )));
    }

    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let algo_flag = match req.algorithm {
        KeyAlgorithm::Ed25519 => "ed25519",
        KeyAlgorithm::Rsa => "rsa",
        KeyAlgorithm::Ecdsa => "ecdsa",
        _ => "ed25519",
    };

    let mut cmd = std_cmd(&keygen_bin);
    cmd.args(["-t", algo_flag]);
    if req.algorithm == KeyAlgorithm::Rsa {
        let bits = req.bits.unwrap_or(4096).max(2048);
        cmd.args(["-b", &bits.to_string()]);
    } else if req.algorithm == KeyAlgorithm::Ecdsa {
        let bits = match req.bits.unwrap_or(256) {
            384 => 384,
            521 => 521,
            _ => 256,
        };
        cmd.args(["-b", &bits.to_string()]);
    }
    cmd.args(["-C", req.comment.trim()])
        .arg("-f")
        .arg(&target_path)
        .args(["-N", &req.passphrase])
        .stdin(Stdio::null());

    let out = cmd.output()?;
    if !out.status.success() {
        return Err(AppError::CommandFailed {
            cmd: keygen_bin,
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    fix_key_permission(&paths.ssh_dir, &target_path)?;

    // Optionally add to ssh-agent (only non-interactive when passphrase is empty)
    if req.add_to_agent && req.passphrase.is_empty() {
        let add_bin = resolve_bin(&tool_paths.ssh_add, "ssh-add");
        let mut add_cmd = std_cmd(&add_bin);
        #[cfg(target_os = "macos")]
        if req.use_apple_keychain {
            add_cmd.arg("--apple-use-keychain");
        }
        add_cmd
            .arg(&target_path)
            .env("SSH_ASKPASS_REQUIRE", "never")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = add_cmd.status();
    }

    let keys = scan_ssh_keys(paths, config, tool_paths)?;
    keys.into_iter()
        .find(|k| k.filename == filename)
        .ok_or_else(|| AppError::Other("Key generated but failed to re-scan metadata".to_string()))
}

pub fn delete_ssh_key_to_trash(
    paths: &PathContext,
    config: &ManagedConfig,
    key_id: &str,
    confirm_filename: &str,
) -> AppResult<()> {
    let filename = validate_safe_key_filename(key_id)?;
    if confirm_filename.trim() != filename {
        return Err(AppError::Validation(
            "Confirmation filename does not match the key filename".to_string(),
        ));
    }

    let refs = build_key_references(config, &paths.home_dir);
    if let Some(list) = refs.get(&filename) {
        if !list.is_empty() {
            let names: Vec<String> = list
                .iter()
                .map(|r| format!("{} ({})", r.profile_name, r.endpoint_label))
                .collect();
            return Err(AppError::KeyInUse(names.join(", ")));
        }
    }

    let priv_path = paths.ssh_dir.join(&filename);
    let pub_path = paths.ssh_dir.join(format!("{filename}.pub"));

    if !priv_path.exists() && !pub_path.exists() {
        return Err(AppError::NotFound(format!("~/.ssh/{filename}")));
    }

    if priv_path.exists() {
        trash::delete(&priv_path)
            .map_err(|e| AppError::Other(format!("Failed to move private key to Trash: {e}")))?;
    }
    if pub_path.exists() {
        trash::delete(&pub_path)
            .map_err(|e| AppError::Other(format!("Failed to move public key to Trash: {e}")))?;
    }

    Ok(())
}

/// Interpret `ssh -T` output across GitHub / GitLab / Gitee / Bitbucket / Gitea / custom servers.
pub fn classify_ssh_test_output(output: &str, exit_code: Option<i32>) -> (bool, Option<String>, String) {
    let trimmed = output.trim();
    let lower = trimmed.to_lowercase();

    // GitHub / Gitee / Gitea / Forgejo / Codeberg:
    //   "Hi <user>! You've successfully authenticated..."
    //   Gitee variant: "Hi 昵称(@<user>)! You've successfully authenticated..."
    if lower.contains("successfully authenticated") {
        let raw_user = extract_between(trimmed, "Hi ", "!")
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
        let user = extract_between(trimmed, "@", "!")
            .or_else(|| extract_between(trimmed, "GitLab, ", "!"));
        let msg = if let Some(ref u) = user {
            format!("Authenticated to GitLab as @{u}")
        } else {
            "Authenticated to GitLab".to_string()
        };
        return (true, user, msg);
    }

    // Bitbucket: "authenticated via ssh key."
    if lower.contains("authenticated via ssh key") || lower.contains("logged in as ") {
        let user = extract_between(trimmed, "logged in as ", ".")
            .or_else(|| extract_between(trimmed, "logged in as ", "\n"));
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
    if lower.contains("bad permissions") || lower.contains("unprotected private key file") {
        return (false, None, "Private key permissions are too open (run permission fix)".to_string());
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
        .find(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added"))
        .unwrap_or("Connected")
        .to_string()
}

pub async fn test_ssh_connection(
    tool_paths: &ToolPaths,
    profile_id: String,
    endpoint_id: String,
    target_host: String,
    ssh_config_override: Option<&Path>,
) -> SshTestResult {
    let ssh_bin = resolve_bin(&tool_paths.ssh, "ssh");
    let start = Instant::now();
    let tested_at = Utc::now().to_rfc3339();

    let mut cmd = tokio_cmd(&ssh_bin);
    cmd.args([
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-o",
        "NumberOfPasswordPrompts=0",
    ]);
    if let Some(cfg_path) = ssh_config_override {
        if cfg_path.exists() {
            cmd.arg("-F").arg(cfg_path);
        }
    }
    cmd.arg(&target_host)
        .env("SSH_ASKPASS_REQUIRE", "never")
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
        },
    }
}

/// Probe the authenticated platform username for an arbitrary draft `(hostname, port, user, key_path)`
/// WITHOUT reading private key bytes and WITHOUT saving `~/.ssh/config` first.
/// Uses `-F none` so existing `Host github.com` entries in `~/.ssh/config` can never cause a
/// false-positive fallback to another account's key.
pub async fn probe_ssh_identity(
    paths: &PathContext,
    tool_paths: &ToolPaths,
    hostname: &str,
    port: u16,
    user: &str,
    key_path: &str,
    proxy_jump: Option<&str>,
    proxy_command: Option<&str>,
) -> AppResult<SshTestResult> {
    let hn = hostname.trim();
    let usr = if user.trim().is_empty() { "git" } else { user.trim() };
    let kp = key_path.trim();

    if hn.is_empty() || hn.starts_with('-') || hn.chars().any(char::is_whitespace) {
        return Err(AppError::Validation("Invalid hostname for SSH probe".to_string()));
    }
    if usr.starts_with('-') || usr.chars().any(char::is_whitespace) {
        return Err(AppError::Validation("Invalid SSH user".to_string()));
    }
    if kp.is_empty() {
        return Err(AppError::Validation("Please select an SSH private key first".to_string()));
    }

    let expanded_key = expand_tilde(kp, &paths.home_dir);
    if !expanded_key.is_file() {
        return Err(AppError::NotFound(format!("SSH key not found: {kp}")));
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

    let mut cmd = tokio_cmd(&ssh_bin);
    cmd.args([
        "-T",
        "-F",
        "none",
        "-o",
        "IdentitiesOnly=yes",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=8",
        "-o",
        "StrictHostKeyChecking=accept-new",
        "-o",
        "NumberOfPasswordPrompts=0",
        "-i",
    ])
    .arg(&expanded_key);

    if port != 22 && port != 0 {
        cmd.arg("-p").arg(port.to_string());
    }
    if let Some(pj) = proxy_jump.map(str::trim).filter(|s| !s.is_empty() && !s.contains('\n')) {
        cmd.arg("-o").arg(format!("ProxyJump={pj}"));
    }
    if let Some(pc) = proxy_command.map(str::trim).filter(|s| !s.is_empty() && !s.contains('\n')) {
        cmd.arg("-o").arg(format!("ProxyCommand={pc}"));
    }

    cmd.arg("--")
        .arg(&target)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let run = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await;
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
    if trimmed.is_empty() {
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
    cmd.arg(trimmed).stdin(Stdio::null());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_git_versions() {
        assert_eq!(
            parse_git_version("git version 2.39.5 (Apple Git-154)"),
            Some(("2.39.5".to_string(), true))
        );
        assert_eq!(
            parse_git_version("git version 2.35.1"),
            Some(("2.35.1".to_string(), false))
        );
        assert_eq!(
            parse_git_version("git version 2.47.0.windows.1"),
            Some(("2.47.0".to_string(), true))
        );
    }

    #[test]
    fn classifies_ssh_banners() {
        let (ok, user, _) = classify_ssh_test_output(
            "Hi alice! You've successfully authenticated, but GitHub does not provide shell access.",
            Some(1),
        );
        assert!(ok);
        assert_eq!(user.as_deref(), Some("alice"));

        let (ok2, user2, _) = classify_ssh_test_output("Welcome to GitLab, @bob!", Some(0));
        assert!(ok2);
        assert_eq!(user2.as_deref(), Some("bob"));

        let (ok3, _, _) =
            classify_ssh_test_output("git@github.com: Permission denied (publickey).", Some(255));
        assert!(!ok3);
    }
}
