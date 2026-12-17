use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(target_os = "macos")]
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tokio::process::Command as TokioCommand;

#[cfg(any(target_os = "macos", target_os = "windows"))]
use crate::core::generator::quote_posix_shell_arg;
use crate::core::generator::{
    contains_control_chars, contains_private_key_header, PathContext,
};
use crate::core::parser::{contract_tilde, expand_tilde, parse_ssh_config};
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::atomic_write;
use crate::infra::perm_fixer::{
    check_key_permission, check_ssh_dir_permission, fix_key_permission, fix_ssh_dir_permission,
};
use crate::models::{
    EnvironmentHealth, GenerateKeyRequest, ImportKeyRequest, ImportKeyResult, InstalledTerminal,
    KeyAlgorithm, KeyHostReference, KeyPurpose, KeyReference, ManagedConfig, PlatformKind,
    RegeneratePublicKeyResult, SshKeyMeta, SshResolvedConfig, SshTestResult, ToolPaths,
};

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

fn std_cmd(program: &str) -> Command {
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

fn tokio_cmd(program: &str) -> TokioCommand {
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

fn resolve_bin(override_path: &Option<String>, default_name: &str) -> String {
    override_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_name)
        .to_string()
}

fn locate_executable(bin: &str) -> Option<String> {
    let trimmed = bin.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || contains_control_chars(trimmed) {
        return None;
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_string_lossy().to_string());
    }
    #[cfg(target_os = "windows")]
    let out = std_cmd("where").arg(trimmed).output().ok()?;
    #[cfg(not(target_os = "windows"))]
    let out = std_cmd("which").arg("--").arg(trimmed).output().ok()?;

    if !out.status.success() {
        return None;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty() && Path::new(s).is_file())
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

#[cfg(unix)]
type PassphraseCacheKey = (PathBuf, u128, u64, u32);
#[cfg(not(unix))]
type PassphraseCacheKey = (PathBuf, u128, u64);

fn passphrase_cache() -> &'static Mutex<HashMap<PassphraseCacheKey, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<PassphraseCacheKey, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Evict cached passphrase probe results for a specific key path or directory subtree.
pub fn invalidate_passphrase_cache(path: &Path) {
    if let Ok(mut guard) = passphrase_cache().lock() {
        guard.retain(|key, _| {
            if key.0 == path || key.0.starts_with(path) {
                return false;
            }
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if key
                .0
                .to_string_lossy()
                .eq_ignore_ascii_case(&path.to_string_lossy())
            {
                return false;
            }
            true
        });
    }
}

/// Checks if a private key requires a passphrase without ever reading key bytes into Rust.
fn probe_key_has_passphrase(keygen_bin: &str, key_path: &Path) -> Option<bool> {
    let cache_key = fs::metadata(key_path).ok().and_then(|meta| {
        let mtime_nanos = meta
            .modified()
            .ok()?
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_nanos();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            Some((
                key_path.to_path_buf(),
                mtime_nanos,
                meta.len(),
                meta.permissions().mode(),
            ))
        }
        #[cfg(not(unix))]
        {
            Some((key_path.to_path_buf(), mtime_nanos, meta.len()))
        }
    });
    if let Some(ref key) = cache_key {
        if let Ok(guard) = passphrase_cache().lock() {
            if let Some(&cached) = guard.get(key) {
                return Some(cached);
            }
        }
    }

    let out = std_cmd(keygen_bin)
        .args(["-y", "-P", "", "-f"])
        .arg(key_path)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    // Exit 0 means unlocked with empty passphrase -> no passphrase.
    // Non-zero means encrypted ONLY when stderr indicates a passphrase/decryption error;
    // permission or format errors return None and are never cached.
    let has_pass = if out.status.success() {
        Some(false)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if looks_like_passphrase_error(&stderr) {
            Some(true)
        } else {
            None
        }
    };
    if let (Some(key), Some(val)) = (cache_key, has_pass) {
        if let Ok(mut guard) = passphrase_cache().lock() {
            if guard.len() >= 512 {
                guard.clear();
            }
            guard.insert(key, val);
        }
    }
    has_pass
}

pub(crate) fn same_key_name(a: &str, b: &str) -> bool {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        a.eq_ignore_ascii_case(b)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        a == b
    }
}

fn key_lookup_name(name: &str) -> String {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        name.to_lowercase()
    } else {
        name.to_string()
    }
}

fn strip_pub_suffix_opt(name: &str) -> Option<&str> {
    let split = name.len().checked_sub(4)?;
    name.get(split..)
        .filter(|tail| tail.eq_ignore_ascii_case(".pub"))
        .map(|_| &name[..split])
}

fn strip_pub_suffix(name: &str) -> &str {
    strip_pub_suffix_opt(name).unwrap_or(name)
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
            map.entry(key_lookup_name(&normalized_name))
                .or_default()
                .push(KeyReference {
                    profile_id: profile.id.clone(),
                    profile_name: profile.name.clone(),
                    profile_color: profile.color.clone(),
                    endpoint_id: ep.id.clone(),
                    endpoint_label,
                    platform: ep.platform,
                });
        }

        if let Some(ref raw_signing) = profile.signing_key_path {
            let trimmed = raw_signing.trim();
            if !trimmed.is_empty() {
                let p = expand_tilde(trimmed, home_dir);
                if let Some(fname) = p.file_name().map(|n| n.to_string_lossy().to_string()) {
                    let base = strip_pub_suffix(&fname);
                    if !base.is_empty() {
                        let first_platform = profile
                            .endpoints
                            .first()
                            .map(|e| e.platform)
                            .unwrap_or(PlatformKind::Custom);
                        map.entry(key_lookup_name(base))
                            .or_default()
                            .push(KeyReference {
                                profile_id: profile.id.clone(),
                                profile_name: profile.name.clone(),
                                profile_color: profile.color.clone(),
                                endpoint_id: format!("{}:signing", profile.id),
                                endpoint_label: "Commit signing key".to_string(),
                                platform: first_platform,
                            });
                    }
                }
            }
        }
    }
    map
}

fn build_key_host_references(
    config: &ManagedConfig,
    home_dir: &Path,
) -> BTreeMap<String, Vec<KeyHostReference>> {
    let mut map: BTreeMap<String, Vec<KeyHostReference>> = BTreeMap::new();
    for host in &config.ssh_hosts {
        if host.key_id.trim().is_empty() && host.key_path.trim().is_empty() {
            continue;
        }
        let normalized_name = if !host.key_path.trim().is_empty() {
            let p = expand_tilde(&host.key_path, home_dir);
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| host.key_id.clone())
        } else {
            host.key_id.clone()
        };
        let base = strip_pub_suffix(&normalized_name);
        if base.is_empty() {
            continue;
        }
        let user = if host.user.trim().is_empty() {
            "root"
        } else {
            host.user.trim()
        };
        let target_label = if host.port != 22 && host.port != 0 {
            format!("{user}@{}:{}", host.hostname.trim(), host.port)
        } else {
            format!("{user}@{}", host.hostname.trim())
        };
        let display_name = if host.name.trim().is_empty() {
            host.alias.trim().to_string()
        } else {
            host.name.trim().to_string()
        };
        map.entry(key_lookup_name(base))
            .or_default()
            .push(KeyHostReference {
                host_id: host.id.clone(),
                host_name: display_name,
                alias: host.alias.trim().to_string(),
                target_label,
            });
    }
    map
}

fn build_external_key_references(
    ssh_config_path: &Path,
    home_dir: &Path,
) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Ok(text) = fs::read_to_string(ssh_config_path) else {
        return map;
    };
    let parsed = parse_ssh_config(&text, &HashSet::new());
    for host in parsed.into_iter().filter(|h| !h.in_managed_block) {
        let host_label = host
            .patterns
            .iter()
            .find(|p| *p != "*" && !p.starts_with('!'))
            .cloned()
            .unwrap_or_else(|| host.patterns.join(" "));
        if host_label.trim().is_empty() {
            continue;
        }
        for raw_key in &host.identity_files {
            let trimmed = raw_key.trim();
            if trimmed.is_empty() {
                continue;
            }
            let p = expand_tilde(trimmed, home_dir);
            if let Some(fname) = p.file_name().map(|n| n.to_string_lossy().to_string()) {
                let base = strip_pub_suffix(&fname);
                if !base.is_empty() {
                    let entry = map.entry(key_lookup_name(base)).or_default();
                    if !entry.iter().any(|existing| existing.eq_ignore_ascii_case(&host_label)) {
                        entry.push(host_label.clone());
                    }
                }
            }
        }
    }
    map
}

fn build_key_purpose_lookup(config: &ManagedConfig) -> BTreeMap<String, KeyPurpose> {
    let mut map = BTreeMap::new();
    for (k, v) in &config.key_purposes {
        let base = strip_pub_suffix(k.trim());
        if !base.is_empty() {
            map.insert(key_lookup_name(base), *v);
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
    let host_refs_map = build_key_host_references(config, &paths.home_dir);
    let ext_refs_map = build_external_key_references(&paths.ssh_config_path, &paths.home_dir);
    let purpose_map = build_key_purpose_lookup(config);

    let mut base_names: BTreeMap<String, (String, Option<PathBuf>, Option<PathBuf>)> = BTreeMap::new();

    for entry in fs::read_dir(&paths.ssh_dir)? {
        let entry = entry?;
        let ft = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if ft.is_symlink() || !ft.is_file() {
            continue;
        }
        let path = entry.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if is_non_key_filename(&name) {
            continue;
        }
        if let Some(stem) = strip_pub_suffix_opt(&name) {
            if stem.is_empty() || is_non_key_filename(stem) {
                continue;
            }
            let bucket = key_lookup_name(stem);
            let slot = base_names
                .entry(bucket)
                .or_insert_with(|| (stem.to_string(), None, None));
            slot.2 = Some(path);
        } else {
            // Skip suspiciously large files (SSH private keys are tiny, < 64 KB)
            if meta.len() > 65_536 {
                continue;
            }
            let bucket = key_lookup_name(&name);
            let slot = base_names
                .entry(bucket)
                .or_insert_with(|| (name.clone(), None, None));
            // Private key casing takes precedence when coalescing on case-insensitive filesystems
            slot.0 = name;
            slot.1 = Some(path);
        }
    }

    let mut keys = Vec::new();
    for (lookup, (name, priv_opt, pub_opt)) in base_names {
        let has_private = priv_opt.is_some();

        // Read ONLY regular non-symlink `.pub` text, refusing any file with a private key header.
        let public_key_text = pub_opt
            .as_ref()
            .and_then(|p| {
                let m = fs::symlink_metadata(p).ok()?;
                if m.file_type().is_symlink() || !m.is_file() || m.len() > 65_536 {
                    return None;
                }
                fs::read_to_string(p).ok()
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !contains_private_key_header(s));

        let fingerprint_target = pub_opt.as_ref().or(priv_opt.as_ref());
        let (mut bits, mut fingerprint_sha256, mut algorithm, mut comment) =
            (None, None, KeyAlgorithm::Unknown, String::new());

        if let Some(target) = fingerprint_target {
            if let Ok(out) = std_cmd(&keygen_bin)
                .args(["-lf"])
                .arg(target)
                .args(["-E", "sha256"])
                .env("SSH_ASKPASS_REQUIRE", "never")
                .env_remove("DISPLAY")
                .env_remove("SSH_ASKPASS")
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
            if comment.is_empty() || comment.eq_ignore_ascii_case("no comment") {
                if let Some(c) = parts.next() {
                    comment = c.trim().to_string();
                }
            }
        }
        if comment.eq_ignore_ascii_case("no comment") {
            comment.clear();
        }

        let has_passphrase = priv_opt
            .as_ref()
            .and_then(|p| probe_key_has_passphrase(&keygen_bin, p));

        // Skip unrecognized non-key files that have neither a valid `.pub`, fingerprint,
        // verified private-key passphrase probe (e.g. encrypted PEM), nor any config/purpose reference.
        if pub_opt.is_none()
            && fingerprint_sha256.is_none()
            && has_passphrase.is_none()
            && !refs_map.contains_key(&lookup)
            && !host_refs_map.contains_key(&lookup)
            && !ext_refs_map.contains_key(&lookup)
            && !purpose_map.contains_key(&lookup)
        {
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

        let in_ssh_agent = fingerprint_sha256
            .as_ref()
            .map(|fp| agent_fps.contains(fp))
            .unwrap_or(false);

        let modified_at = fs::metadata(&primary_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .map(|st| DateTime::<Utc>::from(st).to_rfc3339());

        let referenced_by = refs_map.get(&lookup).cloned().unwrap_or_default();
        let host_references = host_refs_map.get(&lookup).cloned().unwrap_or_default();
        let external_host_references = ext_refs_map.get(&lookup).cloned().unwrap_or_default();
        let declared_purpose = purpose_map.get(&lookup).copied();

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
            host_references,
            external_host_references,
            declared_purpose,
        });
    }

    keys.sort_by(|a, b| {
        let a_total =
            a.referenced_by.len() + a.host_references.len() + a.external_host_references.len();
        let b_total =
            b.referenced_by.len() + b.host_references.len() + b.external_host_references.len();
        b_total
            .cmp(&a_total)
            .then_with(|| a.filename.cmp(&b.filename))
    });

    Ok(keys)
}

pub fn validate_safe_key_filename(name: &str) -> AppResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("Key filename cannot be empty".to_string()));
    }
    if trimmed.contains("..")
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || strip_pub_suffix_opt(trimmed).is_some()
        || trimmed.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '/' | '\\' | '"' | ':' | '*' | '?' | '<' | '>' | '|')
        })
    {
        return Err(AppError::Validation(
            "Invalid key filename: must be a single name without spaces, control or illegal characters, '..', or '.pub'"
                .to_string(),
        ));
    }
    let stem_upper = trimmed
        .split('.')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_uppercase();
    let is_windows_reserved = matches!(
        stem_upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_windows_reserved || is_non_key_filename(trimmed) {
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
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS")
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
    let host_refs = build_key_host_references(config, &paths.home_dir);
    let lookup = key_lookup_name(&filename);
    let mut blockers: Vec<String> = Vec::new();
    if let Some(list) = refs.get(&lookup) {
        for r in list {
            blockers.push(format!("{} ({})", r.profile_name, r.endpoint_label));
        }
    }
    if let Some(list) = host_refs.get(&lookup) {
        for h in list {
            blockers.push(format!("SSH: {} ({})", h.host_name, h.alias));
        }
    }
    if !blockers.is_empty() {
        return Err(AppError::KeyInUse(blockers.join(", ")));
    }

    let priv_path = paths.ssh_dir.join(&filename);
    let pub_path = paths.ssh_dir.join(format!("{filename}.pub"));

    let check_deletable = |p: &Path, label: &str| -> AppResult<bool> {
        match fs::symlink_metadata(p) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(AppError::Validation(format!(
                        "Refusing to delete non-regular file or symlink: ~/.ssh/{label}"
                    )));
                }
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    };

    let has_priv = check_deletable(&priv_path, &filename)?;
    let has_pub = check_deletable(&pub_path, &format!("{filename}.pub"))?;
    if !has_priv && !has_pub {
        return Err(AppError::NotFound(format!("~/.ssh/{filename}")));
    }

    if has_priv {
        trash::delete(&priv_path)
            .map_err(|e| AppError::Other(format!("Failed to move private key to Trash: {e}")))?;
        invalidate_passphrase_cache(&priv_path);
    }
    if has_pub {
        trash::delete(&pub_path)
            .map_err(|e| AppError::Other(format!("Failed to move public key to Trash: {e}")))?;
    }

    Ok(())
}

/// Read the live `~/.ssh/<key_id>.pub` file from disk without ever touching private key bytes.
/// Returns `Ok(None)` when the `.pub` file does not exist or is empty.
pub fn read_ssh_public_key(paths: &PathContext, key_id: &str) -> AppResult<Option<String>> {
    let filename = validate_safe_key_filename(key_id)?;
    let pub_path = paths.ssh_dir.join(format!("{filename}.pub"));
    let meta = match fs::symlink_metadata(&pub_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(AppError::Validation(format!(
            "Refusing to read non-regular public key file: ~/.ssh/{filename}.pub"
        )));
    }
    if meta.len() > 65_536 {
        return Err(AppError::Validation(format!(
            "Public key file is unexpectedly large: ~/.ssh/{filename}.pub"
        )));
    }
    let raw = fs::read_to_string(&pub_path)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if contains_private_key_header(trimmed) {
        return Err(AppError::Validation(format!(
            "Refusing to read ~/.ssh/{filename}.pub because it contains a private key header"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

#[cfg(unix)]
struct TempAskpassGuard {
    path: PathBuf,
}

#[cfg(unix)]
impl TempAskpassGuard {
    fn create(base_dir: &Path) -> AppResult<Self> {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let dir = if !base_dir.as_os_str().is_empty() {
            let ready = if base_dir.is_dir() {
                true
            } else if fs::create_dir_all(base_dir).is_ok() {
                let _ = fs::set_permissions(base_dir, fs::Permissions::from_mode(0o700));
                true
            } else {
                false
            };
            if ready {
                base_dir.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        } else {
            std::env::temp_dir()
        };

        let filename = format!(".sshift-askpass-{}.sh", uuid::Uuid::new_v4());
        let mut path = dir.join(&filename);
        let mut file = match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&path)
        {
            Ok(f) => f,
            Err(_) if dir != std::env::temp_dir() => {
                path = std::env::temp_dir().join(&filename);
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o700)
                    .open(&path)?
            }
            Err(e) => return Err(e.into()),
        };
        file.write_all(b"#!/bin/sh\nprintf '%s\\n' \"$SSHIFT_ASKPASS_SECRET\"\n")?;
        file.sync_all()?;
        Ok(Self { path })
    }
}

#[cfg(unix)]
impl Drop for TempAskpassGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn looks_like_passphrase_error(stderr: &str) -> bool {
    let low = stderr.to_lowercase();
    if low.contains("bad permissions")
        || low.contains("unprotected private key file")
        || low.contains("invalid format")
    {
        return false;
    }
    low.contains("passphrase")
        || low.contains("incorrect")
        || low.contains("decrypt")
        || low.contains("load failed")
}

/// Regenerate a missing `~/.ssh/<key_id>.pub` from its private key via native `ssh-keygen -y`.
/// Never reads private key bytes in Rust, and never overwrites an existing non-empty `.pub` file.
pub fn regenerate_ssh_public_key(
    paths: &PathContext,
    config: &ManagedConfig,
    tool_paths: &ToolPaths,
    key_id: &str,
    passphrase: Option<&str>,
    comment: Option<&str>,
) -> AppResult<RegeneratePublicKeyResult> {
    let filename = validate_safe_key_filename(key_id)?;
    let priv_path = paths.ssh_dir.join(&filename);
    let pub_path = paths.ssh_dir.join(format!("{filename}.pub"));

    let priv_meta = match fs::symlink_metadata(&priv_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(format!("~/.ssh/{filename}")));
        }
        Err(e) => return Err(e.into()),
    };
    if priv_meta.file_type().is_symlink() || !priv_meta.file_type().is_file() {
        return Err(AppError::Validation(format!(
            "Refusing to derive public key from non-regular file: ~/.ssh/{filename}"
        )));
    }

    // Never overwrite an existing non-empty `.pub` file
    if let Some(existing) = read_ssh_public_key(paths, &filename)? {
        let keys = scan_ssh_keys(paths, config, tool_paths)?;
        return Ok(RegeneratePublicKeyResult {
            public_key_text: existing,
            public_key_path: contract_tilde(&pub_path, &paths.home_dir),
            already_existed: true,
            keys,
        });
    }

    let custom_comment = match comment {
        Some(raw) => {
            let trimmed = raw.trim();
            if contains_control_chars(trimmed) {
                return Err(AppError::Validation(
                    "Public key comment must be a single line without control characters"
                        .to_string(),
                ));
            }
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        None => None,
    };

    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let provided_pass = passphrase.unwrap_or("");

    let out = if provided_pass.is_empty() {
        let mut cmd = std_cmd(&keygen_bin);
        cmd.args(["-y", "-P", "", "-f"])
            .arg(&priv_path)
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::null());
        cmd.output()?
    } else {
        #[cfg(unix)]
        {
            let askpass = TempAskpassGuard::create(&paths.app_data_dir)?;
            let mut cmd = std_cmd(&keygen_bin);
            cmd.args(["-y", "-f"])
                .arg(&priv_path)
                .env("SSH_ASKPASS", &askpass.path)
                .env("SSH_ASKPASS_REQUIRE", "force")
                .env("DISPLAY", ":0")
                .env("SSHIFT_ASKPASS_SECRET", provided_pass)
                .stdin(Stdio::null());
            cmd.output()?
        }
        #[cfg(windows)]
        {
            let mut cmd = std_cmd(&keygen_bin);
            cmd.args(["-y", "-P"])
                .arg(provided_pass)
                .arg("-f")
                .arg(&priv_path)
                .env("SSH_ASKPASS_REQUIRE", "never")
                .env_remove("DISPLAY")
                .env_remove("SSH_ASKPASS")
                .stdin(Stdio::null());
            cmd.output()?
        }
    };

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if provided_pass.is_empty() {
            if looks_like_passphrase_error(&stderr) {
                return Err(AppError::PassphraseRequired);
            }
        } else if looks_like_passphrase_error(&stderr) {
            return Err(AppError::Validation(
                "Incorrect passphrase for this private key".to_string(),
            ));
        }
        return Err(AppError::CommandFailed {
            cmd: keygen_bin,
            detail: if stderr.is_empty() {
                "ssh-keygen -y failed to derive public key".to_string()
            } else {
                stderr
            },
        });
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let derived_raw = stdout
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    if derived_raw.is_empty()
        || contains_private_key_header(derived_raw)
        || contains_control_chars(derived_raw)
    {
        return Err(AppError::Other(
            "ssh-keygen produced an invalid public key output".to_string(),
        ));
    }

    let mut parts = derived_raw.split_whitespace();
    let key_type = parts.next().unwrap_or("");
    let key_blob = parts.next().unwrap_or("");
    let valid_prefix = key_type.starts_with("ssh-")
        || key_type.starts_with("ecdsa-")
        || key_type.starts_with("sk-");
    if !valid_prefix || key_blob.is_empty() {
        return Err(AppError::Other(format!(
            "Unexpected public key format returned by ssh-keygen: {key_type}"
        )));
    }

    // Recover original comment embedded in OpenSSH private key metadata when caller didn't specify one
    let recovered_comment = if custom_comment.is_some() {
        custom_comment
    } else {
        std_cmd(&keygen_bin)
            .args(["-lf"])
            .arg(&priv_path)
            .args(["-E", "sha256"])
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| {
                let s = String::from_utf8_lossy(&o.stdout);
                let first = s.lines().next()?;
                let (_, _, _, c) = parse_keygen_fingerprint_line(first);
                let c = c.trim().to_string();
                if c.is_empty() || c.eq_ignore_ascii_case("no comment") || contains_control_chars(&c)
                {
                    None
                } else {
                    Some(c)
                }
            })
    };

    let public_key_text = match recovered_comment {
        Some(c) => format!("{key_type} {key_blob} {c}"),
        None => format!("{key_type} {key_blob}"),
    };

    // Final non-destructive guard before writing
    if let Some(existing) = read_ssh_public_key(paths, &filename)? {
        let keys = scan_ssh_keys(paths, config, tool_paths)?;
        return Ok(RegeneratePublicKeyResult {
            public_key_text: existing,
            public_key_path: contract_tilde(&pub_path, &paths.home_dir),
            already_existed: true,
            keys,
        });
    }

    atomic_write(&pub_path, &format!("{public_key_text}\n"), false)?;
    let keys = scan_ssh_keys(paths, config, tool_paths)?;
    Ok(RegeneratePublicKeyResult {
        public_key_text,
        public_key_path: contract_tilde(&pub_path, &paths.home_dir),
        already_existed: false,
        keys,
    })
}

fn find_valid_sibling_pub(src_path: &Path) -> Option<String> {
    let mut candidates = vec![PathBuf::from(format!("{}.pub", src_path.display()))];
    if let Some(ext) = src_path.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("pem") || ext.eq_ignore_ascii_case("key") {
            let alt = src_path.with_extension("pub");
            if alt != candidates[0] {
                candidates.push(alt);
            }
        }
    }
    for cand in candidates {
        let Ok(meta) = fs::symlink_metadata(&cand) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > 65_536 {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&cand) else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || contains_private_key_header(trimmed) {
            continue;
        }
        let first_tok = trimmed.split_whitespace().next().unwrap_or("");
        if first_tok.starts_with("ssh-")
            || first_tok.starts_with("ecdsa-")
            || first_tok.starts_with("sk-")
        {
            return Some(format!("{trimmed}\n"));
        }
    }
    None
}

/// Safely import an existing external SSH private key (`.pem`, `.key`, or extensionless OpenSSH key)
/// by copying it into `~/.ssh/<filename>` with `0600` permissions, never reading private key bytes
/// into Rust Strings and never deleting or modifying the source file.
pub fn import_ssh_key(
    paths: &PathContext,
    config: &ManagedConfig,
    tool_paths: &ToolPaths,
    req: &ImportKeyRequest,
) -> AppResult<ImportKeyResult> {
    let filename = validate_safe_key_filename(&req.filename)?;
    let trimmed_src = req.source_path.trim();
    if trimmed_src.is_empty() || contains_control_chars(trimmed_src) {
        return Err(AppError::Validation(
            "Please select a valid private key file path".to_string(),
        ));
    }

    let src_path = expand_tilde(trimmed_src, &paths.home_dir);
    let src_name = src_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let src_lower = src_name.to_lowercase();
    if src_lower.ends_with(".ppk") {
        return Err(AppError::Validation(
            "PuTTY .ppk files are not directly supported by OpenSSH. Please convert it to OpenSSH format (e.g. via PuTTYgen) first.".to_string(),
        ));
    }
    if src_lower.ends_with(".pub") {
        return Err(AppError::Validation(
            "Selected file is a .pub public key. Please choose the corresponding private key file instead.".to_string(),
        ));
    }
    if src_lower.ends_with(".zip")
        || src_lower.ends_with(".tar")
        || src_lower.ends_with(".gz")
        || src_lower.ends_with(".7z")
        || src_lower.ends_with(".rar")
    {
        return Err(AppError::Validation(
            "Compressed archives are not supported directly. Extract the private key file first, then import it.".to_string(),
        ));
    }

    let src_meta = match fs::symlink_metadata(&src_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(trimmed_src.to_string()));
        }
        Err(e) => return Err(e.into()),
    };
    if src_meta.file_type().is_symlink() || !src_meta.file_type().is_file() {
        return Err(AppError::Validation(
            "Refusing to import a symlink or non-regular file".to_string(),
        ));
    }
    if src_meta.len() == 0 || src_meta.len() > 131_072 {
        return Err(AppError::Validation(
            "File size does not look like a valid SSH private key".to_string(),
        ));
    }

    fix_ssh_dir_permission(&paths.ssh_dir)?;
    let target_priv = paths.ssh_dir.join(&filename);
    let target_pub = paths.ssh_dir.join(format!("{filename}.pub"));

    // Reject name collisions (including case-insensitive matches on macOS/Windows and dangling symlinks)
    if fs::symlink_metadata(&target_priv).is_ok() || fs::symlink_metadata(&target_pub).is_ok() {
        return Err(AppError::Validation(format!(
            "A key named '{filename}' already exists in ~/.ssh/"
        )));
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Ok(entries) = fs::read_dir(&paths.ssh_dir) {
        let pub_lower = format!("{filename}.pub").to_lowercase();
        for entry in entries.flatten() {
            let existing = entry.file_name().to_string_lossy().to_lowercase();
            if existing == filename.to_lowercase() || existing == pub_lower {
                return Err(AppError::Validation(format!(
                    "A key named '{filename}' already exists in ~/.ssh/"
                )));
            }
        }
    }

    // Copy private key into a 0600 temp file inside `~/.ssh/` FIRST so `ssh-keygen -y`
    // can validate real-world 0644 downloaded `.pem`/`.key` files without `bad permissions`.
    let tmp_priv = paths
        .ssh_dir
        .join(format!(".sshift-import-{}", uuid::Uuid::new_v4()));
    let keygen_bin = resolve_bin(&tool_paths.ssh_keygen, "ssh-keygen");
    let stage_res = (|| -> AppResult<()> {
        let mut src_file = fs::File::open(&src_path)?;
        let mut dst_opts = fs::OpenOptions::new();
        dst_opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            dst_opts.mode(0o600);
        }
        let mut dst_file = dst_opts.open(&tmp_priv)?;
        std::io::copy(&mut src_file, &mut dst_file)?;
        dst_file.sync_all()?;
        drop(dst_file);

        // Enforce strict owner-only permissions/ACLs before running `ssh-keygen -y`
        fix_key_permission(&paths.ssh_dir, &tmp_priv)?;

        // Validate genuine SSH private key format via native `ssh-keygen -y` (zero private key bytes read in Rust)
        let probe_out = std_cmd(&keygen_bin)
            .args(["-y", "-P", "", "-f"])
            .arg(&tmp_priv)
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::null())
            .output()?;
        if !probe_out.status.success() {
            let stderr = String::from_utf8_lossy(&probe_out.stderr);
            if !looks_like_passphrase_error(&stderr) {
                return Err(AppError::Validation(
                    "Selected file is not a valid OpenSSH or PEM private key".to_string(),
                ));
            }
        }

        fs::rename(&tmp_priv, &target_priv)?;
        Ok(())
    })();
    if let Err(e) = stage_res {
        let _ = fs::remove_file(&tmp_priv);
        return Err(e);
    }

    let mut copied_sibling_pub = false;
    let mut generated_pub = false;
    let mut needs_passphrase_for_pub = false;
    let supplied_passphrase = req.passphrase.as_deref().is_some_and(|p| !p.is_empty());

    if let Some(sibling_pub_content) = find_valid_sibling_pub(&src_path) {
        if atomic_write(&target_pub, &sibling_pub_content, false).is_ok() {
            copied_sibling_pub = true;
        }
    } else {
        match regenerate_ssh_public_key(
            paths,
            config,
            tool_paths,
            &filename,
            req.passphrase.as_deref(),
            None,
        ) {
            Ok(_) => generated_pub = true,
            Err(AppError::PassphraseRequired) => needs_passphrase_for_pub = true,
            Err(e @ AppError::Validation(_)) if supplied_passphrase => {
                let _ = fs::remove_file(&target_priv);
                let _ = fs::remove_file(&target_pub);
                invalidate_passphrase_cache(&target_priv);
                return Err(e);
            }
            Err(_) => {}
        }
    }

    let keys = match scan_ssh_keys(paths, config, tool_paths) {
        Ok(k) => k,
        Err(e) => {
            let _ = fs::remove_file(&target_priv);
            let _ = fs::remove_file(&target_pub);
            invalidate_passphrase_cache(&target_priv);
            return Err(e);
        }
    };
    let Some(key) = keys
        .iter()
        .find(|k| same_key_name(&k.filename, &filename))
        .cloned()
    else {
        let _ = fs::remove_file(&target_priv);
        let _ = fs::remove_file(&target_pub);
        invalidate_passphrase_cache(&target_priv);
        return Err(AppError::Other(
            "Key imported but failed to re-scan metadata".to_string(),
        ));
    };

    Ok(ImportKeyResult {
        key,
        keys,
        copied_sibling_pub,
        generated_pub,
        needs_passphrase_for_pub,
    })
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

/// Probe the authenticated platform username for an arbitrary draft `(hostname, port, user, key_path)`
/// WITHOUT reading private key bytes and WITHOUT saving `~/.ssh/config` first.
/// Uses `-F none` so existing `Host github.com` entries in `~/.ssh/config` can never cause a
/// false-positive fallback to another account's key.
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
    if let Some(pj) = proxy_jump.map(str::trim).filter(|s| !s.is_empty()) {
        if contains_control_chars(pj) {
            return Err(AppError::Validation("Invalid ProxyJump value".to_string()));
        }
        cmd.arg("-o").arg(format!("ProxyJump={pj}"));
    }
    if let Some(pc) = proxy_command.map(str::trim).filter(|s| !s.is_empty()) {
        if contains_control_chars(pc) {
            return Err(AppError::Validation("Invalid ProxyCommand value".to_string()));
        }
        cmd.arg("-o").arg(format!("ProxyCommand={pc}"));
    }

    cmd.arg("--")
        .arg(&target)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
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
fn format_windows_cmd_k_raw_arg(ssh_bin: &str, safe_alias: &str) -> String {
    // Wrap the entire command line in outer quotes so `cmd.exe /K` always strips ONLY
    // the outer pair and preserves inner quotes around paths like `C:\Program Files (x86)\...`.
    let clean_ssh = ssh_bin.trim().trim_matches('"');
    format!("\"\"{clean_ssh}\" -- {safe_alias}\"")
}

#[cfg(target_os = "windows")]
fn spawn_windows_cmd_ssh(ssh_bin: &str, safe_alias: &str) -> std::io::Result<std::process::Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x00000010;
    let raw = format_windows_cmd_k_raw_arg(ssh_bin, safe_alias);
    Command::new("cmd.exe")
        .arg("/K")
        .raw_arg(raw)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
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
                        Command::new(bin)
                            .args(["run", &ssh_bin, "--", &safe_alias])
                            .spawn()
                            .map(|_| ())
                            .map_err(AppError::from)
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
                            Command::new(bin)
                                .args(["-e", &ssh_bin, "--", &safe_alias])
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
                        })
                    }),
                "wezterm" => {
                    let cli_bin = find_macos_app(home_dir, &["WezTerm.app"])
                        .map(|p| p.join("Contents/MacOS/wezterm"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["wezterm"]));
                    cli_bin.map(|bin| {
                        Command::new(bin)
                            .args(["start", "--", &ssh_bin, "--", &safe_alias])
                            .spawn()
                            .map(|_| ())
                            .map_err(AppError::from)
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
                        Some(
                            Command::new(bin)
                                .args([&ssh_bin, "--", &safe_alias])
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from),
                        )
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
                            Command::new(bin)
                                .args(["-e", &ssh_bin, "--", &safe_alias])
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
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
                            Command::new(bin)
                                .args(["-e", &ssh_bin, "--", &safe_alias])
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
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

        let ps_cmd = format!(
            "& '{}' -- '{}'",
            ssh_bin.replace('\'', "''"),
            safe_alias
        );

        let spawned = match chosen {
            Some("wt") => find_windows_terminal_exe(
                &["wt.exe"],
                &[("LOCALAPPDATA", "Microsoft/WindowsApps/wt.exe")],
            )
            .map(|exe| Command::new(exe).args(["new-tab", &ssh_bin, "--", &safe_alias]).spawn()),
            Some("pwsh") => find_windows_terminal_exe(
                &["pwsh.exe"],
                &[("ProgramFiles", "PowerShell/7/pwsh.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["-NoExit", "-Command", &ps_cmd])
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            }),
            Some("powershell") => find_windows_terminal_exe(&["powershell.exe"], &[]).map(|exe| {
                Command::new(exe)
                    .args(["-NoExit", "-Command", &ps_cmd])
                    .creation_flags(CREATE_NEW_CONSOLE)
                    .spawn()
            }),
            Some("cmd") => Some(spawn_windows_cmd_ssh(&ssh_bin, &safe_alias)),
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
                    quote_posix_shell_arg(&ssh_bin.replace('\\', "/")),
                    safe_alias
                );
                Command::new(exe).args(["-c", &sh_cmd]).spawn()
            }),
            Some("wezterm") => find_windows_terminal_exe(
                &["wezterm-gui.exe", "wezterm.exe"],
                &[("ProgramFiles", "WezTerm/wezterm-gui.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["start", "--", &ssh_bin, "--", &safe_alias])
                    .spawn()
            }),
            Some("alacritty") => find_windows_terminal_exe(
                &["alacritty.exe"],
                &[("ProgramFiles", "Alacritty/alacritty.exe")],
            )
            .map(|exe| {
                Command::new(exe)
                    .args(["-e", &ssh_bin, "--", &safe_alias])
                    .spawn()
            }),
            _ => None,
        };

        if let Some(res) = spawned {
            res.map_err(|e| AppError::CommandFailed {
                cmd: "ssh".to_string(),
                detail: e.to_string(),
            })?;
            return Ok(());
        }

        Command::new("wt")
            .args(["new-tab", &ssh_bin, "--", &safe_alias])
            .spawn()
            .or_else(|_| spawn_windows_cmd_ssh(&ssh_bin, &safe_alias))
            .map_err(|e| AppError::CommandFailed {
                cmd: "ssh".to_string(),
                detail: e.to_string(),
            })?;
        Ok(())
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
                if Command::new(prog).args(*args).spawn().is_ok() {
                    return Ok(());
                }
            }
        }
        for (_, prog, args) in all_candidates {
            if Command::new(prog).args(*args).spawn().is_ok() {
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
                            Command::new(bin)
                                .arg("open")
                                .arg(dir)
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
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
                            Command::new(bin)
                                .arg(arg)
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
                        })
                    }),
                "wezterm" => {
                    let cli = find_macos_app(home_dir, &["WezTerm.app"])
                        .map(|p| p.join("Contents/MacOS/wezterm"))
                        .filter(|p| p.is_file())
                        .or_else(|| find_in_path_any(&["wezterm"]));
                    cli.map(|bin| {
                        Command::new(bin)
                            .args(["start", "--cwd"])
                            .arg(dir)
                            .spawn()
                            .map(|_| ())
                            .map_err(AppError::from)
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
                        Some(
                            Command::new(bin)
                                .arg("--directory")
                                .arg(dir)
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from),
                        )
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
                            Command::new(bin)
                                .arg("--working-directory")
                                .arg(dir)
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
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
                            Command::new(bin)
                                .arg("--working-dir")
                                .arg(dir)
                                .spawn()
                                .map(|_| ())
                                .map_err(AppError::from)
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
            cmd.current_dir(dir).spawn().is_ok()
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

#[cfg(unix)]
fn has_distinct_unix_target(old_meta: Option<&fs::Metadata>, dst: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (old_meta, fs::symlink_metadata(dst)) {
        (Some(om), Ok(nm)) => (om.dev(), om.ino()) != (nm.dev(), nm.ino()),
        (None, Ok(_)) => true,
        (_, Err(_)) => false,
    }
}

/// Safely rename an SSH key pair (`<old>` and `<old>.pub`) in `~/.ssh/` without reading private key contents.
/// Rejects symlinks, existing collisions, and handles case-only renames safely across both
/// case-insensitive and case-sensitive filesystems.
pub fn rename_ssh_key_files(
    paths: &PathContext,
    old_filename: &str,
    new_filename: &str,
) -> AppResult<()> {
    let old_name = validate_safe_key_filename(old_filename)?;
    let new_name = validate_safe_key_filename(new_filename)?;
    if old_name == new_name {
        return Err(AppError::Validation(
            "New key filename must be different from the current filename".to_string(),
        ));
    }

    let old_priv = paths.ssh_dir.join(&old_name);
    let old_pub = paths.ssh_dir.join(format!("{old_name}.pub"));
    let new_priv = paths.ssh_dir.join(&new_name);
    let new_pub = paths.ssh_dir.join(format!("{new_name}.pub"));

    let check_regular_if_exists = |p: &Path, label: &str| -> AppResult<Option<fs::Metadata>> {
        match fs::symlink_metadata(p) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                    return Err(AppError::Validation(format!(
                        "Refusing to rename non-regular file or symlink: ~/.ssh/{label}"
                    )));
                }
                Ok(Some(meta))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    };

    let old_priv_meta = check_regular_if_exists(&old_priv, &old_name)?;
    let old_pub_meta = check_regular_if_exists(&old_pub, &format!("{old_name}.pub"))?;
    let has_old_priv = old_priv_meta.is_some();
    let has_old_pub = old_pub_meta.is_some();
    if !has_old_priv && !has_old_pub {
        return Err(AppError::NotFound(format!("~/.ssh/{old_name}")));
    }

    let case_only = old_name.eq_ignore_ascii_case(&new_name);
    if !case_only {
        if fs::symlink_metadata(&new_priv).is_ok() || fs::symlink_metadata(&new_pub).is_ok() {
            return Err(AppError::Validation(format!(
                "A key named '{new_name}' already exists in ~/.ssh/"
            )));
        }
    } else {
        // On case-sensitive filesystems, a case-only target may be a distinct existing file.
        #[cfg(unix)]
        {
            if has_distinct_unix_target(old_priv_meta.as_ref(), &new_priv)
                || has_distinct_unix_target(old_pub_meta.as_ref(), &new_pub)
            {
                return Err(AppError::Validation(format!(
                    "A key named '{new_name}' already exists in ~/.ssh/"
                )));
            }
        }
        #[cfg(not(unix))]
        {
            let new_pub_name = format!("{new_name}.pub");
            if let Ok(entries) = fs::read_dir(&paths.ssh_dir) {
                for entry in entries.flatten() {
                    let existing = entry.file_name().to_string_lossy().to_string();
                    if existing == new_name || existing == new_pub_name {
                        return Err(AppError::Validation(format!(
                            "A key named '{new_name}' already exists in ~/.ssh/"
                        )));
                    }
                }
            }
        }
    }

    let rename_one = |src: &Path, dst: &Path| -> AppResult<()> {
        if case_only {
            let tmp = paths.ssh_dir.join(format!(
                ".sshift-rename-{}",
                uuid::Uuid::new_v4()
            ));
            fs::rename(src, &tmp)?;
            if let Err(e) = fs::rename(&tmp, dst) {
                let _ = fs::rename(&tmp, src);
                return Err(e.into());
            }
        } else {
            fs::rename(src, dst)?;
        }
        Ok(())
    };

    if has_old_priv {
        rename_one(&old_priv, &new_priv)?;
    }
    if has_old_pub {
        if let Err(e) = rename_one(&old_pub, &new_pub) {
            if has_old_priv {
                let _ = rename_one(&new_priv, &old_priv);
            }
            return Err(e);
        }
    }

    invalidate_passphrase_cache(&old_priv);
    invalidate_passphrase_cache(&new_priv);
    Ok(())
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

        // Verbose -Tv GitLab output with `@openssh.com` cipher lines must still extract `@bob`
        let verbose_gitlab = "\
OpenSSH_9.7p1, LibreSSL 3.3.6
debug1: kex: algorithm: sntrup761x25519-sha512@openssh.com
debug1: kex: host key algorithm: ssh-ed25519
debug1: kex: server->client cipher: chacha20-poly1305@openssh.com MAC: <implicit>
Welcome to GitLab, @bob!
debug1: Exit status 0";
        let (ok_gl, user_gl, _) = classify_ssh_test_output(verbose_gitlab, Some(0));
        assert!(ok_gl);
        assert_eq!(user_gl.as_deref(), Some("bob"));

        // Bad permissions must take precedence over subsequent Permission denied (publickey)
        let bad_perm_out = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
@         WARNING: UNPROTECTED PRIVATE KEY FILE!          @
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
Permissions 0644 for '/Users/alice/.ssh/id_ed25519' are too open.
Load key \"/Users/alice/.ssh/id_ed25519\": bad permissions
git@github.com: Permission denied (publickey).";
        let (ok_bp, _, msg_bp) = classify_ssh_test_output(bad_perm_out, Some(255));
        assert!(!ok_bp);
        assert!(
            msg_bp.to_lowercase().contains("permissions"),
            "expected bad permissions classification, got: {msg_bp}"
        );
    }

    #[test]
    fn validates_safe_key_filenames_across_platforms() {
        assert_eq!(validate_safe_key_filename("id_ed25519_work").unwrap(), "id_ed25519_work");
        assert_eq!(validate_safe_key_filename("cloud-vps.pem").unwrap(), "cloud-vps.pem");
        for bad in [
            "",
            "has space",
            "a/b",
            "a\\b",
            "a..b",
            ".hidden",
            "trailing.",
            "key.pub",
            "key.PUB",
            "key\nname",
            "key\x07bell",
            "bad\"quote",
            "bad:colon",
            "bad*star",
            "bad?mark",
            "bad<lt",
            "bad>gt",
            "bad|pipe",
            "CON",
            "con.pem",
            "PRN",
            "aux.key",
            "NUL",
            "nul.pem",
            "COM1",
            "com9.key",
            "LPT1",
            "lpt9.pem",
            "config",
            "known_hosts",
        ] {
            assert!(
                validate_safe_key_filename(bad).is_err(),
                "expected filename {bad:?} to be rejected"
            );
        }
    }

    #[test]
    fn formats_windows_cmd_k_raw_arg_with_outer_quotes() {
        let raw = format_windows_cmd_k_raw_arg(
            r"C:\Program Files (x86)\Git\usr\bin\ssh.exe",
            "vps-tokyo",
        );
        assert_eq!(
            raw,
            "\"\"C:\\Program Files (x86)\\Git\\usr\\bin\\ssh.exe\" -- vps-tokyo\""
        );
    }

    #[test]
    fn validates_safe_ssh_aliases() {
        assert_eq!(validate_safe_ssh_alias("vps-tokyo").unwrap(), "vps-tokyo");
        assert_eq!(validate_safe_ssh_alias("203.0.113.10").unwrap(), "203.0.113.10");
        assert!(validate_safe_ssh_alias("").is_err());
        assert!(validate_safe_ssh_alias("-oProxyCommand=id").is_err());
        assert!(validate_safe_ssh_alias("host;id").is_err());
        assert!(validate_safe_ssh_alias("host name").is_err());
    }

    #[test]
    fn renames_ssh_key_pair_safely_and_rejects_collisions_and_symlinks() {
        let tmp = tempfile::TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        fs::write(ctx.ssh_dir.join("id_ed25519_amit"), "fake-priv").unwrap();
        fs::write(ctx.ssh_dir.join("id_ed25519_amit.pub"), "ssh-ed25519 AAAA").unwrap();

        // Standard rename moves both private and .pub
        rename_ssh_key_files(&ctx, "id_ed25519_amit", "id_ed25519_dmit").unwrap();
        assert!(!ctx.ssh_dir.join("id_ed25519_amit").exists());
        assert!(!ctx.ssh_dir.join("id_ed25519_amit.pub").exists());
        assert!(ctx.ssh_dir.join("id_ed25519_dmit").is_file());
        assert!(ctx.ssh_dir.join("id_ed25519_dmit.pub").is_file());

        // Case-only rename works on case-insensitive macOS/Windows too
        rename_ssh_key_files(&ctx, "id_ed25519_dmit", "id_ed25519_DMIT").unwrap();
        assert!(ctx.ssh_dir.join("id_ed25519_DMIT").is_file());
        assert!(ctx.ssh_dir.join("id_ed25519_DMIT.pub").is_file());

        // Collision rejected
        fs::write(ctx.ssh_dir.join("id_ed25519_other"), "other").unwrap();
        assert!(rename_ssh_key_files(&ctx, "id_ed25519_DMIT", "id_ed25519_other").is_err());

        // Symlink rejected
        #[cfg(unix)]
        {
            let target = tmp.path().join("outside");
            fs::write(&target, "outside").unwrap();
            std::os::unix::fs::symlink(&target, ctx.ssh_dir.join("id_ed25519_link")).unwrap();
            assert!(rename_ssh_key_files(&ctx, "id_ed25519_link", "id_ed25519_new").is_err());
        }

        // Case-only distinct-file collision guard
        #[cfg(unix)]
        {
            let file_a = ctx.ssh_dir.join("guard_a");
            let file_b = ctx.ssh_dir.join("guard_b");
            fs::write(&file_a, "alpha").unwrap();
            fs::write(&file_b, "beta").unwrap();
            let meta_a = fs::symlink_metadata(&file_a).unwrap();
            // Same inode -> not a distinct collision
            assert!(!has_distinct_unix_target(Some(&meta_a), &file_a));
            // Distinct inode -> collision!
            assert!(has_distinct_unix_target(Some(&meta_a), &file_b));
            // Missing source but existing target -> collision!
            assert!(has_distinct_unix_target(None, &file_b));
            // Missing target -> no collision
            assert!(!has_distinct_unix_target(
                Some(&meta_a),
                &ctx.ssh_dir.join("guard_missing")
            ));

            // On case-sensitive filesystems, also verify end-to-end rename rejects distinct case peer
            let lower_p = ctx.ssh_dir.join("id_ed25519_cs_test");
            let upper_p = ctx.ssh_dir.join("id_ed25519_CS_TEST");
            fs::write(&lower_p, "lower-key").unwrap();
            if fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&upper_p)
                .is_ok()
            {
                fs::write(&upper_p, "upper-key").unwrap();
                assert!(
                    rename_ssh_key_files(&ctx, "id_ed25519_cs_test", "id_ed25519_CS_TEST").is_err()
                );
                assert_eq!(fs::read_to_string(&lower_p).unwrap(), "lower-key");
                assert_eq!(fs::read_to_string(&upper_p).unwrap(), "upper-key");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn open_644_unencrypted_key_is_not_misclassified_as_passphrase_and_recovers_after_fix() {
        use std::os::unix::fs::PermissionsExt;

        if std_cmd("ssh-keygen").arg("-?").output().is_err() {
            return;
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        let cfg = ManagedConfig::default();
        let tools = ToolPaths::default();

        let key_path = ctx.ssh_dir.join("id_ed25519_open644");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "perm@example.com", "-f"])
            .arg(&key_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        fs::remove_file(ctx.ssh_dir.join("id_ed25519_open644.pub")).unwrap();
        fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).unwrap();
        invalidate_passphrase_cache(&key_path);

        // Must NOT misclassify 0644 unencrypted key as passphrase-protected
        assert_eq!(probe_key_has_passphrase("ssh-keygen", &key_path), None);
        let scanned_before = scan_ssh_keys(&ctx, &cfg, &tools).unwrap();
        let meta_before = scanned_before
            .iter()
            .find(|k| k.filename == "id_ed25519_open644")
            .expect("expected 0644 key to be scanned");
        assert!(!meta_before.permission_ok);
        assert_eq!(meta_before.has_passphrase, None);

        // regenerate_ssh_public_key must return COMMAND_FAILED (bad permissions), NOT PASSPHRASE_REQUIRED
        let err = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_open644", None, None)
            .unwrap_err();
        assert_eq!(err.code(), "COMMAND_FAILED");

        // After fixing permissions, passphrase probe returns Some(false) and regeneration succeeds
        fix_key_permission(&ctx.ssh_dir, &key_path).unwrap();
        invalidate_passphrase_cache(&key_path);
        assert_eq!(probe_key_has_passphrase("ssh-keygen", &key_path), Some(false));
        let regenerated =
            regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_open644", None, None)
                .unwrap();
        assert!(!regenerated.already_existed);
        let meta_after = regenerated
            .keys
            .iter()
            .find(|k| k.filename == "id_ed25519_open644")
            .expect("expected fixed key in scan");
        assert!(meta_after.permission_ok);
        assert_eq!(meta_after.has_passphrase, Some(false));
    }

    #[test]
    fn scans_uppercase_pub_suffix_and_coalesces_case_variants() {
        if std_cmd("ssh-keygen").arg("-?").output().is_err() {
            return;
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        let cfg = ManagedConfig::default();
        let tools = ToolPaths::default();

        let key_path = ctx.ssh_dir.join("id_ed25519_casepub");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "pub@example.com", "-f"])
            .arg(&key_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        let pub_orig = ctx.ssh_dir.join("id_ed25519_casepub.pub");
        let pub_upper = ctx.ssh_dir.join("id_ed25519_casepub.PUB");
        let tmp_pub = ctx.ssh_dir.join(".tmp_upper_pub");
        fs::rename(&pub_orig, &tmp_pub).unwrap();
        fs::rename(&tmp_pub, &pub_upper).unwrap();

        let scanned = scan_ssh_keys(&ctx, &cfg, &tools).unwrap();
        assert_eq!(scanned.len(), 1);
        assert_eq!(scanned[0].filename, "id_ed25519_casepub");
        assert!(scanned[0].has_private_key);
        assert!(scanned[0].public_key_text.is_some());
    }

    #[test]
    fn regenerates_missing_pub_key_without_overwriting_existing_and_handles_passphrase() {
        // Skip only if ssh-keygen binary is absent in the test environment
        if std_cmd("ssh-keygen").arg("-?").output().is_err() {
            return;
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        let cfg = ManagedConfig::default();
        let tools = ToolPaths::default();

        // 1. Unencrypted key: delete .pub, verify read returns None, then regenerate and verify comment + key match
        let plain_path = ctx.ssh_dir.join("id_ed25519_plain");
        let status = std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "alice@example.com", "-f"])
            .arg(&plain_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let orig_plain_pub = fs::read_to_string(ctx.ssh_dir.join("id_ed25519_plain.pub"))
            .unwrap()
            .trim()
            .to_string();

        fs::remove_file(ctx.ssh_dir.join("id_ed25519_plain.pub")).unwrap();
        assert_eq!(read_ssh_public_key(&ctx, "id_ed25519_plain").unwrap(), None);

        let restored = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_plain", None, None)
            .unwrap();
        assert!(!restored.already_existed);
        assert_eq!(restored.public_key_text, orig_plain_pub);
        assert_eq!(
            read_ssh_public_key(&ctx, "id_ed25519_plain").unwrap().as_deref(),
            Some(orig_plain_pub.as_str())
        );

        // 2. Existing .pub must NOT be overwritten even if custom comment was manually edited
        let custom_existing = format!(
            "{} custom-manual-note",
            orig_plain_pub.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
        );
        fs::write(
            ctx.ssh_dir.join("id_ed25519_plain.pub"),
            format!("{custom_existing}\n"),
        )
        .unwrap();
        let skipped = regenerate_ssh_public_key(
            &ctx,
            &cfg,
            &tools,
            "id_ed25519_plain",
            None,
            Some("should-not-overwrite"),
        )
        .unwrap();
        assert!(skipped.already_existed);
        assert_eq!(skipped.public_key_text, custom_existing);

        // 3. Encrypted key with passphrase: empty pass -> PassphraseRequired, wrong pass -> Err, right pass -> exact match
        let enc_path = ctx.ssh_dir.join("id_ed25519_enc");
        let enc_pass = "t3st-p@ss!#'\"$word";
        let status_enc = std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", enc_pass, "-C", "vault@example.com", "-f"])
            .arg(&enc_path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status_enc.success());
        let orig_enc_pub = fs::read_to_string(ctx.ssh_dir.join("id_ed25519_enc.pub"))
            .unwrap()
            .trim()
            .to_string();
        fs::remove_file(ctx.ssh_dir.join("id_ed25519_enc.pub")).unwrap();

        let err_missing = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_enc", None, None)
            .unwrap_err();
        assert_eq!(err_missing.code(), "PASSPHRASE_REQUIRED");

        let err_wrong = regenerate_ssh_public_key(
            &ctx,
            &cfg,
            &tools,
            "id_ed25519_enc",
            Some("wrong-passphrase"),
            None,
        )
        .unwrap_err();
        assert_eq!(err_wrong.code(), "VALIDATION_ERROR");

        let restored_enc = regenerate_ssh_public_key(
            &ctx,
            &cfg,
            &tools,
            "id_ed25519_enc",
            Some(enc_pass),
            None,
        )
        .unwrap();
        assert!(!restored_enc.already_existed);
        let orig_enc_key_only = orig_enc_pub
            .split_whitespace()
            .take(2)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            restored_enc.public_key_text == orig_enc_pub
                || restored_enc.public_key_text == orig_enc_key_only
        );

        // Passing an explicit comment appends it to the restored .pub cleanly
        fs::remove_file(ctx.ssh_dir.join("id_ed25519_enc.pub")).unwrap();
        let restored_enc_comment = regenerate_ssh_public_key(
            &ctx,
            &cfg,
            &tools,
            "id_ed25519_enc",
            Some(enc_pass),
            Some("vault@example.com"),
        )
        .unwrap();
        assert!(!restored_enc_comment.already_existed);
        assert_eq!(restored_enc_comment.public_key_text, orig_enc_pub);
    }

    #[test]
    fn imports_external_private_key_and_rejects_invalid_formats() {
        if std_cmd("ssh-keygen").arg("-?").output().is_err() {
            return;
        }
        let tmp = tempfile::TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        let ext_dir = tmp.path().join("downloads");
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        fs::create_dir_all(&ext_dir).unwrap();
        let cfg = ManagedConfig::default();
        let tools = ToolPaths::default();

        // 1. External .pem key with real-world 0644 download permissions & no sibling .pub
        //    -> copies to 0600 temp file BEFORE validation, imports cleanly, and auto-generates .pub
        let pem_src = ext_dir.join("cloud-vps.pem");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "vps@example.com", "-f"])
            .arg(&pem_src)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        let orig_pem_pub = fs::read_to_string(ext_dir.join("cloud-vps.pem.pub"))
            .unwrap()
            .trim()
            .to_string();
        fs::remove_file(ext_dir.join("cloud-vps.pem.pub")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&pem_src, fs::Permissions::from_mode(0o644)).unwrap();
        }

        let imported = import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: pem_src.to_string_lossy().to_string(),
                filename: "id_ed25519_vps".to_string(),
                purpose: Some(KeyPurpose::SshHost),
                passphrase: None,
                draft_config: None,
            },
        )
        .unwrap();
        assert!(!imported.copied_sibling_pub);
        assert!(imported.generated_pub);
        assert!(!imported.needs_passphrase_for_pub);
        assert!(imported.key.has_private_key);
        assert!(imported.key.permission_ok);
        assert_eq!(imported.key.public_key_text.as_deref(), Some(orig_pem_pub.as_str()));
        assert!(pem_src.is_file(), "source file must remain untouched");

        // 2. Collision rejected
        assert!(import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: pem_src.to_string_lossy().to_string(),
                filename: "id_ed25519_vps".to_string(),
                purpose: None,
                passphrase: None,
                draft_config: None,
            },
        )
        .is_err());

        // 3. External key pair WITH sibling .pub -> copies sibling .pub verbatim
        let pair_src = ext_dir.join("id_ed25519_pair");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "", "-C", "pair@example.com", "-f"])
            .arg(&pair_src)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        let imported_pair = import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: pair_src.to_string_lossy().to_string(),
                filename: "id_ed25519_imported_pair".to_string(),
                purpose: Some(KeyPurpose::Git),
                passphrase: None,
                draft_config: None,
            },
        )
        .unwrap();
        assert!(imported_pair.copied_sibling_pub);
        assert!(!imported_pair.generated_pub);

        // 4. Encrypted key without sibling .pub: wrong supplied passphrase fails & cleans up target_priv,
        //    while empty passphrase imports cleanly and flags needs_passphrase_for_pub
        let enc_src = ext_dir.join("vault.key");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "ed25519", "-N", "s3cr3t!", "-C", "", "-f"])
            .arg(&enc_src)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        fs::remove_file(ext_dir.join("vault.key.pub")).unwrap();
        let wrong_pass_err = import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: enc_src.to_string_lossy().to_string(),
                filename: "id_ed25519_wrongpass".to_string(),
                purpose: None,
                passphrase: Some("incorrect-pass".to_string()),
                draft_config: None,
            },
        )
        .unwrap_err();
        assert_eq!(wrong_pass_err.code(), "VALIDATION_ERROR");
        assert!(
            !ctx.ssh_dir.join("id_ed25519_wrongpass").exists(),
            "wrong passphrase import must clean up target private key"
        );

        let imported_enc = import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: enc_src.to_string_lossy().to_string(),
                filename: "id_ed25519_vault".to_string(),
                purpose: None,
                passphrase: None,
                draft_config: None,
            },
        )
        .unwrap();
        assert!(imported_enc.needs_passphrase_for_pub);
        assert!(imported_enc.key.has_private_key);
        assert!(imported_enc.key.public_key_text.is_none());

        // 4b. Encrypted legacy PEM key with 0644 permissions, custom filename, and no purpose
        //     must import cleanly and remain visible in scan_ssh_keys
        let enc_pem_src = ext_dir.join("legacy-rsa.pem");
        assert!(std_cmd("ssh-keygen")
            .args(["-t", "rsa", "-b", "2048", "-m", "PEM", "-N", "p3m-s3cr3t!", "-f"])
            .arg(&enc_pem_src)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success());
        fs::remove_file(ext_dir.join("legacy-rsa.pem.pub")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&enc_pem_src, fs::Permissions::from_mode(0o644)).unwrap();
        }
        let imported_enc_pem = import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: enc_pem_src.to_string_lossy().to_string(),
                filename: "prod_bastion".to_string(),
                purpose: None,
                passphrase: None,
                draft_config: None,
            },
        )
        .unwrap();
        assert!(imported_enc_pem.needs_passphrase_for_pub);
        assert_eq!(imported_enc_pem.key.filename, "prod_bastion");
        assert_eq!(imported_enc_pem.key.has_passphrase, Some(true));

        // 5. Reject .ppk, .pub, .zip, and non-key text files
        let fake_ppk = ext_dir.join("legacy.ppk");
        let fake_txt = ext_dir.join("notes.pem");
        let fake_pub = ext_dir.join("id_ed25519_pair.pub");
        fs::write(&fake_ppk, "PuTTY-User-Key-File-3: ssh-ed25519\n").unwrap();
        fs::write(&fake_txt, "not a key file at all").unwrap();
        for bad in [&fake_ppk, &fake_txt, &fake_pub] {
            assert!(import_ssh_key(
                &ctx,
                &cfg,
                &tools,
                &ImportKeyRequest {
                    source_path: bad.to_string_lossy().to_string(),
                    filename: "id_ed25519_bad".to_string(),
                    purpose: None,
                    passphrase: None,
                    draft_config: None,
                },
            )
            .is_err());
        }
    }
}
