use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use super::{resolve_bin, std_cmd};
use crate::core::generator::{
    contains_control_chars, contains_private_key_header, PathContext,
};
use crate::core::parser::{contract_tilde, expand_tilde, parse_ssh_config};
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::atomic_write;
#[cfg(windows)]
use crate::infra::perm_fixer::set_file_mode;
use crate::infra::perm_fixer::{check_key_permission, fix_key_permission, fix_ssh_dir_permission};
use crate::models::{
    GenerateKeyRequest, ImportKeyRequest, ImportKeyResult, KeyAlgorithm, KeyHostReference,
    KeyPurpose, KeyReference, ManagedConfig, PlatformKind, RegeneratePublicKeyResult, SshKeyMeta,
    ToolPaths,
};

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

type FingerprintCacheVal = (Option<u32>, Option<String>, KeyAlgorithm, String);

fn passphrase_cache() -> &'static Mutex<HashMap<PassphraseCacheKey, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<PassphraseCacheKey, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn fingerprint_cache() -> &'static Mutex<HashMap<PassphraseCacheKey, FingerprintCacheVal>> {
    static CACHE: OnceLock<Mutex<HashMap<PassphraseCacheKey, FingerprintCacheVal>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn build_file_cache_key(path: &Path) -> Option<PassphraseCacheKey> {
    let meta = fs::metadata(path).ok()?;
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
            path.to_path_buf(),
            mtime_nanos,
            meta.len(),
            meta.permissions().mode(),
        ))
    }
    #[cfg(not(unix))]
    {
        Some((path.to_path_buf(), mtime_nanos, meta.len()))
    }
}

/// Evict cached passphrase & fingerprint probe results for a specific key path or directory subtree.
pub fn invalidate_passphrase_cache(path: &Path) {
    let matches_target = |key: &PassphraseCacheKey| -> bool {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            key.0 == path || key.0.starts_with(path) || same_dir_components(&key.0, path)
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            key.0 == path || key.0.starts_with(path)
        }
    };
    if let Ok(mut guard) = passphrase_cache().lock() {
        guard.retain(|key, _| !matches_target(key));
    }
    if let Ok(mut guard) = fingerprint_cache().lock() {
        guard.retain(|key, _| !matches_target(key));
    }
}

fn probe_key_fingerprint(keygen_bin: &str, target: &Path) -> FingerprintCacheVal {
    let cache_key = build_file_cache_key(target);
    if let Some(ref key) = cache_key {
        if let Ok(guard) = fingerprint_cache().lock() {
            if let Some(cached) = guard.get(key) {
                return cached.clone();
            }
        }
    }
    if let Ok(out) = std_cmd(keygen_bin)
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
                if let Some(key) = cache_key {
                    if let Ok(mut guard) = fingerprint_cache().lock() {
                        if guard.len() >= 512 {
                            guard.clear();
                        }
                        guard.insert(key, parsed.clone());
                    }
                }
                return parsed;
            }
        }
    }
    (None, None, KeyAlgorithm::Unknown, String::new())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PassphraseProbeOutcome {
    NoPassphrase,
    HasPassphrase,
    BadPermissions,
    Unknown,
}

fn probe_key_passphrase_outcome(keygen_bin: &str, key_path: &Path) -> PassphraseProbeOutcome {
    let cache_key = build_file_cache_key(key_path);
    if let Some(ref key) = cache_key {
        if let Ok(guard) = passphrase_cache().lock() {
            if let Some(&cached) = guard.get(key) {
                return if cached {
                    PassphraseProbeOutcome::HasPassphrase
                } else {
                    PassphraseProbeOutcome::NoPassphrase
                };
            }
        }
    }

    let Ok(out) = std_cmd(keygen_bin)
        .args(["-y", "-P", "", "-f"])
        .arg(key_path)
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .output()
    else {
        return PassphraseProbeOutcome::Unknown;
    };

    // Exit 0 means unlocked with empty passphrase -> no passphrase.
    // Non-zero means encrypted ONLY when stderr indicates a passphrase/decryption error;
    // permission or format errors are never cached.
    let outcome = if out.status.success() {
        PassphraseProbeOutcome::NoPassphrase
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let low = stderr.to_lowercase();
        if low.contains("bad permissions") || low.contains("unprotected private key file") {
            PassphraseProbeOutcome::BadPermissions
        } else if looks_like_passphrase_error(&stderr) {
            PassphraseProbeOutcome::HasPassphrase
        } else {
            PassphraseProbeOutcome::Unknown
        }
    };
    if let Some(key) = cache_key {
        let cache_val = match outcome {
            PassphraseProbeOutcome::NoPassphrase => Some(false),
            PassphraseProbeOutcome::HasPassphrase => Some(true),
            _ => None,
        };
        if let Some(val) = cache_val {
            if let Ok(mut guard) = passphrase_cache().lock() {
                if guard.len() >= 512 {
                    guard.clear();
                }
                guard.insert(key, val);
            }
        }
    }
    outcome
}

/// Checks if a private key requires a passphrase without ever reading key bytes into Rust.
#[cfg(all(test, unix))]
pub(super) fn probe_key_has_passphrase(keygen_bin: &str, key_path: &Path) -> Option<bool> {
    match probe_key_passphrase_outcome(keygen_bin, key_path) {
        PassphraseProbeOutcome::NoPassphrase => Some(false),
        PassphraseProbeOutcome::HasPassphrase => Some(true),
        PassphraseProbeOutcome::BadPermissions | PassphraseProbeOutcome::Unknown => None,
    }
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

fn same_dir_components(a: &Path, b: &Path) -> bool {
    let ac: Vec<_> = a.components().collect();
    let bc: Vec<_> = b.components().collect();
    if ac.len() != bc.len() {
        return false;
    }
    ac.iter().zip(bc.iter()).all(|(x, y)| {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            x.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&y.as_os_str().to_string_lossy())
        } else {
            x == y
        }
    })
}

/// Extract the key filename ONLY if `raw_path` points directly inside `ssh_dir`
/// (preventing external keys such as `/opt/corp/id_ed25519` from colliding with `~/.ssh/id_ed25519`).
fn key_filename_in_ssh_dir(raw_path: &str, home_dir: &Path, ssh_dir: &Path) -> Option<String> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = expand_tilde(trimmed, home_dir);
    let parent = expanded.parent()?;
    if !same_dir_components(parent, ssh_dir) {
        return None;
    }
    expanded
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolve the actual companion `.pub` / `.PUB` path for `filename` inside `ssh_dir`
/// (handling case-sensitive Linux filesystems where a key may pair with uppercase `.PUB`).
fn find_companion_pub_path(ssh_dir: &Path, filename: &str) -> Option<PathBuf> {
    let lower_pub = ssh_dir.join(format!("{filename}.pub"));
    if fs::symlink_metadata(&lower_pub).is_ok() {
        return Some(lower_pub);
    }
    let rd = fs::read_dir(ssh_dir).ok()?;
    for entry in rd.flatten() {
        let ename = entry.file_name().to_string_lossy().to_string();
        if let Some(stem) = strip_pub_suffix_opt(&ename) {
            if same_key_name(stem, filename) {
                return Some(entry.path());
            }
        }
    }
    None
}

fn build_key_references(
    config: &ManagedConfig,
    home_dir: &Path,
    ssh_dir: &Path,
) -> BTreeMap<String, Vec<KeyReference>> {
    let mut map: BTreeMap<String, Vec<KeyReference>> = BTreeMap::new();
    for profile in &config.profiles {
        for ep in &profile.endpoints {
            if ep.key_id.is_empty() && ep.key_path.is_empty() {
                continue;
            }
            let normalized_name = if !ep.key_path.trim().is_empty() {
                let Some(fname) = key_filename_in_ssh_dir(&ep.key_path, home_dir, ssh_dir) else {
                    continue;
                };
                strip_pub_suffix(&fname).to_string()
            } else {
                strip_pub_suffix(&ep.key_id).to_string()
            };
            if normalized_name.is_empty() {
                continue;
            }
            let host_with_port = if ep.port != 22 && ep.port != 0 {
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
            if let Some(fname) = key_filename_in_ssh_dir(raw_signing, home_dir, ssh_dir) {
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
    map
}

fn build_key_host_references(
    config: &ManagedConfig,
    home_dir: &Path,
    ssh_dir: &Path,
) -> BTreeMap<String, Vec<KeyHostReference>> {
    let mut map: BTreeMap<String, Vec<KeyHostReference>> = BTreeMap::new();
    for host in &config.ssh_hosts {
        if host.key_id.trim().is_empty() && host.key_path.trim().is_empty() {
            continue;
        }
        let normalized_name = if !host.key_path.trim().is_empty() {
            let Some(fname) = key_filename_in_ssh_dir(&host.key_path, home_dir, ssh_dir) else {
                continue;
            };
            fname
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

pub(crate) fn build_external_key_references(
    ssh_config_path: &Path,
    home_dir: &Path,
    ssh_dir: &Path,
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
            if let Some(fname) = key_filename_in_ssh_dir(raw_key, home_dir, ssh_dir) {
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
    let refs_map = build_key_references(config, &paths.home_dir, &paths.ssh_dir);
    let host_refs_map = build_key_host_references(config, &paths.home_dir, &paths.ssh_dir);
    let ext_refs_map =
        build_external_key_references(&paths.ssh_config_path, &paths.home_dir, &paths.ssh_dir);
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
        let (bits, fingerprint_sha256, mut algorithm, mut comment) = fingerprint_target
            .map(|target| probe_key_fingerprint(&keygen_bin, target))
            .unwrap_or((None, None, KeyAlgorithm::Unknown, String::new()));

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

        let probe_outcome = priv_opt
            .as_ref()
            .map(|p| probe_key_passphrase_outcome(&keygen_bin, p))
            .unwrap_or(PassphraseProbeOutcome::Unknown);
        let has_passphrase = match probe_outcome {
            PassphraseProbeOutcome::NoPassphrase => Some(false),
            PassphraseProbeOutcome::HasPassphrase => Some(true),
            PassphraseProbeOutcome::BadPermissions | PassphraseProbeOutcome::Unknown => None,
        };
        let recognized_bad_perm_key = probe_outcome == PassphraseProbeOutcome::BadPermissions;

        // Skip unrecognized non-key files that have neither a valid `.pub`, fingerprint,
        // verified private-key probe (incl. 0644 encrypted PEM), nor any config/purpose reference.
        if pub_opt.is_none()
            && fingerprint_sha256.is_none()
            && has_passphrase.is_none()
            && !recognized_bad_perm_key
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
    let trimmed_comment = req.comment.trim();
    if contains_control_chars(trimmed_comment) {
        return Err(AppError::Validation(
            "Key comment must be a single line without control characters".to_string(),
        ));
    }
    if contains_control_chars(&req.passphrase) {
        return Err(AppError::Validation(
            "Key passphrase must be a single line without control characters".to_string(),
        ));
    }
    fix_ssh_dir_permission(&paths.ssh_dir)?;

    let target_path = paths.ssh_dir.join(&filename);
    if fs::symlink_metadata(&target_path).is_ok()
        || find_companion_pub_path(&paths.ssh_dir, &filename).is_some()
    {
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
    cmd.args(["-C", trimmed_comment])
        .arg("-f")
        .arg(&target_path)
        .stdin(Stdio::null());

    // Keep passphrases off process argv (`-N <secret>`): use SSH_ASKPASS + env var when non-empty.
    let _askpass_guard = if req.passphrase.is_empty() {
        cmd.args(["-N", ""])
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS");
        None
    } else {
        let guard = TempAskpassGuard::create(&paths.app_data_dir)?;
        cmd.env("SSH_ASKPASS", &guard.path)
            .env("SSH_ASKPASS_REQUIRE", "force")
            .env("DISPLAY", ":0")
            .env("SSHIFT_ASKPASS_SECRET", &req.passphrase);
        Some(guard)
    };

    let out = cmd.output()?;
    if !out.status.success() {
        return Err(AppError::CommandFailed {
            cmd: keygen_bin,
            detail: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }

    fix_key_permission(&paths.ssh_dir, &target_path)?;
    invalidate_passphrase_cache(&target_path);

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
        .find(|k| same_key_name(&k.filename, &filename))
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

    let refs = build_key_references(config, &paths.home_dir, &paths.ssh_dir);
    let host_refs = build_key_host_references(config, &paths.home_dir, &paths.ssh_dir);
    let ext_refs =
        build_external_key_references(&paths.ssh_config_path, &paths.home_dir, &paths.ssh_dir);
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
    if let Some(list) = ext_refs.get(&lookup) {
        for ext_host in list {
            blockers.push(format!("~/.ssh/config: {ext_host}"));
        }
    }
    if !blockers.is_empty() {
        return Err(AppError::KeyInUse(blockers.join(", ")));
    }

    let priv_path = paths.ssh_dir.join(&filename);
    let pub_path =
        find_companion_pub_path(&paths.ssh_dir, &filename).unwrap_or_else(|| {
            paths.ssh_dir.join(format!("{filename}.pub"))
        });
    let pub_label = pub_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{filename}.pub"));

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
    let has_pub = check_deletable(&pub_path, &pub_label)?;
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
        invalidate_passphrase_cache(&pub_path);
    }

    Ok(())
}

/// Read the live `~/.ssh/<key_id>.pub` (or `.PUB`) file from disk without ever touching private key bytes.
/// Returns `Ok(None)` when the `.pub` file does not exist or is empty.
pub fn read_ssh_public_key(paths: &PathContext, key_id: &str) -> AppResult<Option<String>> {
    let filename = validate_safe_key_filename(key_id)?;
    let Some(pub_path) = find_companion_pub_path(&paths.ssh_dir, &filename) else {
        return Ok(None);
    };
    let pub_label = pub_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{filename}.pub"));
    let meta = match fs::symlink_metadata(&pub_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(AppError::Validation(format!(
            "Refusing to read non-regular public key file: ~/.ssh/{pub_label}"
        )));
    }
    if meta.len() > 65_536 {
        return Err(AppError::Validation(format!(
            "Public key file is unexpectedly large: ~/.ssh/{pub_label}"
        )));
    }
    let raw = fs::read_to_string(&pub_path)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if contains_private_key_header(trimmed) {
        return Err(AppError::Validation(format!(
            "Refusing to read ~/.ssh/{pub_label} because it contains a private key header"
        )));
    }
    Ok(Some(trimmed.to_string()))
}

struct TempAskpassGuard {
    path: PathBuf,
}

impl TempAskpassGuard {
    fn create(base_dir: &Path) -> AppResult<Self> {
        use std::io::Write;

        let dir = if !base_dir.as_os_str().is_empty() {
            let ensure_dir = || -> bool {
                #[cfg(unix)]
                {
                    if fs::create_dir_all(base_dir).is_ok() {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(base_dir, fs::Permissions::from_mode(0o700));
                        true
                    } else {
                        false
                    }
                }
                #[cfg(not(unix))]
                {
                    fs::create_dir_all(base_dir).is_ok()
                }
            };
            if base_dir.is_dir() || ensure_dir() {
                base_dir.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        } else {
            std::env::temp_dir()
        };

        #[cfg(unix)]
        let (filename, body): (String, &[u8]) = (
            format!(".sshift-askpass-{}.sh", uuid::Uuid::new_v4()),
            b"#!/bin/sh\nprintf '%s\\n' \"$SSHIFT_ASKPASS_SECRET\"\n",
        );
        #[cfg(windows)]
        let (filename, body): (String, &[u8]) = (
            format!("sshift-askpass-{}.cmd", uuid::Uuid::new_v4()),
            b"@echo off\r\nsetlocal EnableDelayedExpansion\r\necho(!SSHIFT_ASKPASS_SECRET!\r\n",
        );

        let open_new = |p: &Path| -> std::io::Result<fs::File> {
            let mut opts = fs::OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o700);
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
        file.write_all(body)?;
        file.sync_all()?;
        drop(file);
        #[cfg(windows)]
        {
            if let Err(e) = set_file_mode(&path, true) {
                let _ = fs::remove_file(&path);
                return Err(e);
            }
        }
        Ok(Self { path })
    }
}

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

    // Never overwrite an existing non-empty `.pub` / `.PUB` file
    if let Some(existing) = read_ssh_public_key(paths, &filename)? {
        let actual_pub = find_companion_pub_path(&paths.ssh_dir, &filename)
            .unwrap_or_else(|| pub_path.clone());
        let keys = scan_ssh_keys(paths, config, tool_paths)?;
        return Ok(RegeneratePublicKeyResult {
            public_key_text: existing,
            public_key_path: contract_tilde(&actual_pub, &paths.home_dir),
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
    if contains_control_chars(provided_pass) {
        return Err(AppError::Validation(
            "Key passphrase must be a single line without control characters".to_string(),
        ));
    }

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

#[cfg(unix)]
pub(super) fn has_distinct_unix_target(old_meta: Option<&fs::Metadata>, dst: &Path) -> bool {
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
    let old_pub = find_companion_pub_path(&paths.ssh_dir, &old_name)
        .unwrap_or_else(|| paths.ssh_dir.join(format!("{old_name}.pub")));
    let old_pub_label = old_pub
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| format!("{old_name}.pub"));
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
    let old_pub_meta = check_regular_if_exists(&old_pub, &old_pub_label)?;
    let has_old_priv = old_priv_meta.is_some();
    let has_old_pub = old_pub_meta.is_some();
    if !has_old_priv && !has_old_pub {
        return Err(AppError::NotFound(format!("~/.ssh/{old_name}")));
    }

    let case_only = old_name.eq_ignore_ascii_case(&new_name);
    if !case_only {
        if fs::symlink_metadata(&new_priv).is_ok()
            || fs::symlink_metadata(&new_pub).is_ok()
            || find_companion_pub_path(&paths.ssh_dir, &new_name).is_some()
        {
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
