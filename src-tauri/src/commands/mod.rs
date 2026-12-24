mod config;
mod keys;
mod repos;
mod snapshots;
mod ssh;
#[cfg(test)]
mod tests;

pub use config::*;
pub use keys::*;
pub use repos::*;
pub use snapshots::*;
pub use ssh::*;

use chrono::Utc;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use uuid::Uuid;

use crate::core::generator::{read_optional_utf8, PathContext, PlannedFile};
use crate::core::parser::{
    extract_host_from_remote_pattern, parse_gitconfig, parse_ssh_config, sanitize_profile_id,
};
use crate::error::AppError;
use crate::infra::atomic_fs::load_store;
use crate::infra::cli_runner::same_key_name;
use crate::models::{
    AppSettings, CloseBehavior, DiscoveredSshHost, GitIncludeRule, IssueSeverity, KeyPurpose,
    ManagedConfig, PersistedStore, Protocol, RuleKind, SshTestResult, ValidationIssue,
};
use crate::tray::detect_system_locale;

pub struct AppState {
    pub paths: PathContext,
    pub store: Mutex<PersistedStore>,
    pub write_lock: tokio::sync::Mutex<()>,
    pub corrupt_store_backup: Option<String>,
    pub should_exit: AtomicBool,
    pub keep_alive_on_close: AtomicBool,
    pub system_locale: String,
}

fn default_persisted_store() -> PersistedStore {
    PersistedStore {
        version: 1,
        config: ManagedConfig::default(),
        settings: AppSettings::default(),
        last_tests: BTreeMap::new(),
    }
}

fn backup_corrupt_store(paths: &PathContext) -> Option<String> {
    let store_path = paths.store_path();
    let ts = Utc::now().format("%Y%m%dT%H%M%SZ");
    let mut backup_path = paths.app_data_dir.join(format!("state.json.corrupt.{ts}"));
    if backup_path.exists() {
        let short = &Uuid::new_v4().simple().to_string()[..8];
        backup_path = paths
            .app_data_dir
            .join(format!("state.json.corrupt.{ts}.{short}"));
    }
    if fs::rename(&store_path, &backup_path).is_ok() {
        return Some(backup_path.to_string_lossy().to_string());
    }
    if fs::copy(&store_path, &backup_path).is_ok() {
        return Some(backup_path.to_string_lossy().to_string());
    }
    None
}

impl AppState {
    pub fn new(paths: PathContext) -> Self {
        let (store, corrupt_store_backup) = match load_store(&paths) {
            Ok(Some(s)) => (s, None),
            Ok(None) => (default_persisted_store(), None),
            Err(AppError::Json(_)) => {
                let backup = backup_corrupt_store(&paths);
                (default_persisted_store(), backup)
            }
            Err(AppError::Io(ref e)) if e.kind() == std::io::ErrorKind::InvalidData => {
                let backup = backup_corrupt_store(&paths);
                (default_persisted_store(), backup)
            }
            Err(_) => {
                // Transient I/O lock (e.g. Windows antivirus): do not rename/wipe the user's state.json
                (default_persisted_store(), None)
            }
        };
        Self {
            paths,
            store: Mutex::new(store),
            write_lock: tokio::sync::Mutex::new(()),
            corrupt_store_backup,
            should_exit: AtomicBool::new(false),
            keep_alive_on_close: AtomicBool::new(false),
            system_locale: detect_system_locale(),
        }
    }

    pub fn close_behavior(&self) -> CloseBehavior {
        self.store
            .lock()
            .map(|g| g.settings.close_behavior)
            .unwrap_or(CloseBehavior::Tray)
    }

    pub fn should_exit(&self) -> bool {
        self.should_exit.load(Ordering::SeqCst)
    }

    pub fn mark_keep_alive_on_close(&self) {
        self.keep_alive_on_close.store(true, Ordering::SeqCst);
    }

    pub fn clear_keep_alive_on_close(&self) {
        self.keep_alive_on_close.store(false, Ordering::SeqCst);
    }

    pub fn take_keep_alive_on_close(&self) -> bool {
        self.keep_alive_on_close.swap(false, Ordering::SeqCst)
    }
}

fn read_external_context(paths: &PathContext) -> (Vec<DiscoveredSshHost>, Vec<GitIncludeRule>) {
    let git_txt = fs::read_to_string(&paths.gitconfig_path).unwrap_or_default();
    let parsed_git = parse_gitconfig(&git_txt, &paths.home_dir);
    let inc_hosts: HashSet<String> = parsed_git
        .include_ifs
        .iter()
        .filter_map(|i| extract_host_from_remote_pattern(&i.condition))
        .collect();

    let ssh_txt = fs::read_to_string(&paths.ssh_config_path).unwrap_or_default();
    let external_hosts: Vec<DiscoveredSshHost> = parse_ssh_config(&ssh_txt, &inc_hosts)
        .into_iter()
        .filter(|h| !h.in_managed_block)
        .collect();

    let external_rules: Vec<GitIncludeRule> = parsed_git
        .include_ifs
        .into_iter()
        .filter(|i| !i.in_managed_block)
        .enumerate()
        .filter_map(|(idx, inc)| {
            let (kind, pattern, protocol) =
                if let Some(p) = inc.condition.strip_prefix("hasconfig:remote.*.url:") {
                    let proto = if p.starts_with("ssh://") {
                        Some(Protocol::Ssh)
                    } else if p.starts_with("https://") || p.starts_with("http://") {
                        Some(Protocol::Https)
                    } else {
                        Some(Protocol::Scp)
                    };
                    (RuleKind::RemoteUrl, p.to_string(), proto)
                } else {
                    // Ignore non-gitdir / non-remote-url conditions (e.g. `onbranch:`) rather
                    // than misclassifying them as `RuleKind::Gitdir`.
                    let p = inc
                        .condition
                        .strip_prefix("gitdir/i:")
                        .or_else(|| inc.condition.strip_prefix("gitdir:"))?;
                    (RuleKind::Gitdir, p.to_string(), None)
                };
            let label = inc
                .resolved_email
                .clone()
                .or(inc.resolved_name.clone())
                .unwrap_or_else(|| inc.path.clone());
            let pid = format!("external:{idx}");
            let sort_key = format!("{pid}::{}", inc.condition);
            Some(GitIncludeRule {
                id: format!("ext-{idx}"),
                sort_key,
                profile_id: pid,
                profile_name: label,
                profile_color: "#64748b".to_string(),
                scope_id: None,
                kind,
                condition: inc.condition,
                pattern,
                target_path: inc.path,
                protocol,
                auto_generated: false,
                external: true,
                after_managed_block: inc.after_managed_block,
                resolved_name: inc.resolved_name,
                resolved_email: inc.resolved_email,
                enabled: true,
                order_index: idx,
            })
        })
        .collect();

    (external_hosts, external_rules)
}

fn tracked_native_paths(paths: &PathContext, config: &ManagedConfig) -> Vec<PathBuf> {
    let mut set: HashSet<PathBuf> = HashSet::new();
    set.insert(paths.ssh_config_path.clone());
    set.insert(paths.gitconfig_path.clone());
    for p in &config.profiles {
        set.insert(paths.gitconfig_d_dir.join(sanitize_profile_id(&p.id)));
    }
    for id in &config.managed_profile_ids {
        set.insert(paths.gitconfig_d_dir.join(sanitize_profile_id(id)));
    }
    let mut vec: Vec<PathBuf> = set.into_iter().collect();
    vec.sort();
    vec
}

/// Collect the full deduplicated tracked native file set (`~/.ssh/config`, `~/.gitconfig`, and all
/// `~/.gitconfig.d/*` from `planned`, previous managed IDs, and current/next profiles) so rolling
/// back any snapshot with `store_config.json` restores a 100% consistent cross-file state.
fn collect_full_snapshot_targets(
    paths: &PathContext,
    planned: &[PlannedFile],
    current_config: &ManagedConfig,
    next_config: &ManagedConfig,
) -> Vec<PathBuf> {
    let mut set: HashSet<PathBuf> = HashSet::new();
    set.insert(paths.ssh_config_path.clone());
    set.insert(paths.gitconfig_path.clone());
    for pf in planned {
        set.insert(pf.path.clone());
    }
    for p in tracked_native_paths(paths, current_config) {
        set.insert(p);
    }
    for p in tracked_native_paths(paths, next_config) {
        set.insert(p);
    }
    let mut vec: Vec<PathBuf> = set.into_iter().collect();
    vec.sort();
    vec
}

fn prune_stale_last_tests(
    last_tests: &mut BTreeMap<String, SshTestResult>,
    config: &ManagedConfig,
) {
    let valid_endpoints: HashSet<&str> = config
        .profiles
        .iter()
        .flat_map(|p| p.endpoints.iter().map(|e| e.id.as_str()))
        .collect();
    let valid_hosts: HashSet<&str> = config.ssh_hosts.iter().map(|h| h.id.as_str()).collect();
    last_tests.retain(|key, _| {
        if let Some(host_id) = key.strip_prefix("ssh_host:") {
            valid_hosts.contains(host_id)
        } else {
            valid_endpoints.contains(key.as_str())
        }
    });
}

fn is_newer_tested_at(existing: &str, candidate: &str) -> bool {
    match (
        chrono::DateTime::parse_from_rfc3339(existing),
        chrono::DateTime::parse_from_rfc3339(candidate),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => existing > candidate,
    }
}

fn set_key_purpose_in_map(
    map: &mut BTreeMap<String, KeyPurpose>,
    filename: &str,
    purpose: Option<KeyPurpose>,
) {
    let to_remove: Vec<String> = map
        .keys()
        .filter(|k| same_key_name(k.trim(), filename))
        .cloned()
        .collect();
    for k in to_remove {
        map.remove(&k);
    }
    if let Some(p) = purpose {
        map.insert(filename.to_string(), p);
    }
}

fn same_path_dir(a: &Path, b: &Path) -> bool {
    let a_comps: Vec<_> = a.components().collect();
    let b_comps: Vec<_> = b.components().collect();
    if a_comps.len() != b_comps.len() {
        return false;
    }
    a_comps.iter().zip(b_comps.iter()).all(|(ac, bc)| {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            ac.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&bc.as_os_str().to_string_lossy())
        } else {
            ac == bc
        }
    })
}

#[cfg(target_os = "windows")]
fn windows_launch_path(canon: &Path) -> PathBuf {
    let raw = canon.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix(r"\\?\") {
        if stripped.len() >= 2 && stripped.as_bytes()[1] == b':' {
            return PathBuf::from(stripped);
        }
    }
    canon.to_path_buf()
}

fn read_bootstrap_config(
    path: &Path,
    display_path: &str,
    extra_issues: &mut Vec<ValidationIssue>,
) -> Option<String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            extra_issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                code: "CONFIG_SYMLINK_UNSUPPORTED".to_string(),
                message_zh: format!(
                    "{display_path} 是符号链接（常见于 dotfiles 管理工具），SSHift 为保护原链接不会覆盖符号链接文件"
                ),
                message_en: format!(
                    "{display_path} is a symbolic link; SSHift does not overwrite symlinked config files to protect dotfile managers"
                ),
                profile_id: None,
                endpoint_id: None,
                host: None,
            });
        }
    }
    match read_optional_utf8(path) {
        Ok(opt) => opt,
        Err(err) => {
            extra_issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "CONFIG_READ_ERROR".to_string(),
                message_zh: format!(
                    "读取 {display_path} 失败（可能包含非 UTF-8 编码字符或无读取权限）：{err}"
                ),
                message_en: format!(
                    "Failed to read {display_path} as UTF-8 (file may use legacy encoding or restricted permissions): {err}"
                ),
                profile_id: None,
                endpoint_id: None,
                host: None,
            });
            // Read lossy bytes so discovery does not misclassify an existing non-UTF-8 file as Blank
            fs::read(path)
                .ok()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}
