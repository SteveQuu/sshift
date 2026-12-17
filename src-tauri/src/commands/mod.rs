use chrono::Utc;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, State};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::core::diff::{
    build_file_diff, compute_hashes_for_planned, compute_live_hashes, sha256_str, verify_hashes,
};
use crate::core::generator::{
    build_apply_plan, build_rule_pack, compile_rules, contains_control_chars,
    contains_private_key_header, prepare_rule_pack_import, reject_if_contains_private_key,
    PathContext, PlannedFile, GENERATED_IDENTITY_MARKER,
};
use crate::core::managed_block::{build_segments, split_managed_block};
use crate::core::matcher::{
    attach_ssh_resolved, is_url_input, match_route_with_remotes, read_repo_remote_urls,
};
use crate::core::parser::{
    contract_tilde, discover_environment, expand_tilde, extract_host_from_remote_pattern,
    parse_gitconfig, parse_ssh_config, sanitize_profile_id,
};
use crate::core::validator::validate_config;
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::{atomic_write, load_store, save_store};
use crate::infra::cli_runner::{
    delete_ssh_key_to_trash, detect_installed_terminals, generate_ssh_key, import_ssh_key,
    invalidate_passphrase_cache, open_ssh_host_in_terminal, probe_environment, probe_git_health,
    probe_ssh_identity, read_ssh_public_key, regenerate_ssh_public_key, rename_ssh_key_files,
    resolve_ssh_host, same_key_name, scan_ssh_keys, test_ssh_connection,
    test_ssh_host_connectivity, validate_safe_key_filename,
};
use crate::infra::perm_fixer::{fix_key_permission, fix_ssh_dir_permission};
use crate::infra::snapshot::{
    clear_snapshots, create_snapshot, delete_snapshot,
    diff_snapshot_rollback_with_extra_removals, get_snapshot_storage_info,
    is_valid_snapshot_relative_name, list_snapshots, load_snapshot_config, load_snapshot_meta,
    read_snapshot_blob, restore_snapshot_without_backup, rollback_snapshot_with_extra_removals,
    save_snapshot_config,
};
use crate::models::{
    AppSettings, ApplyResult, BatchRepoActionResult, BootstrapPayload, CloneUrlPreview,
    CloseBehavior, DiffPreview, DiscoveredSshHost, FileChangeKind, FileDiff, FileHashes,
    GenerateKeyRequest, GitIncludeRule, ImportKeyRequest, ImportKeyResult, InstalledEditor,
    InstalledTerminal, IssueSeverity,
    KeyPurpose, LocalDirStatus, ManagedConfig, OpenTargetApp, PersistedStore, ProtectionMode,
    Protocol, PublishRepoRequest, PublishRepoResult, RawConfigFileView,
    RegeneratePublicKeyRequest, RegeneratePublicKeyResult, RenameKeyResult,
    RepoSwitchMode, RewriteUrlPreview, RouteStrategy,
    RouteTestResult, RuleKind, RulePackImportMode, RulePackImportPlan, ScanReposResult,
    SmartCloneRequest, SmartCloneResult, SnapshotMeta, SnapshotStorageInfo, SshKeyMeta,
    SshTestResult, StripInstructions,
};
use crate::scanner;
use crate::tray::{detect_system_locale, update_tray_menu};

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
            Err(_) => {
                let backup = backup_corrupt_store(&paths);
                (default_persisted_store(), backup)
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
        .map(|(idx, inc)| {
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
                    let p = inc
                        .condition
                        .strip_prefix("gitdir/i:")
                        .or_else(|| inc.condition.strip_prefix("gitdir:"))
                        .unwrap_or(&inc.condition)
                        .to_string();
                    (RuleKind::Gitdir, p, None)
                };
            let label = inc
                .resolved_email
                .clone()
                .or(inc.resolved_name.clone())
                .unwrap_or_else(|| inc.path.clone());
            let pid = format!("external:{idx}");
            let sort_key = format!("{pid}::{}", inc.condition);
            GitIncludeRule {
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
                enabled: true,
                order_index: idx,
            }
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

#[tauri::command]
pub async fn bootstrap(app: AppHandle, state: State<'_, AppState>) -> AppResult<BootstrapPayload> {
    let paths = state.paths.clone();
    let system_locale = state.system_locale.clone();
    let corrupt_store_backup = state.corrupt_store_backup.clone();
    let (mut config, mut settings, last_tests) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        (
            store.config.clone(),
            store.settings.clone(),
            store.last_tests.clone(),
        )
    };

    let (payload, recovered_pair) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let health = probe_environment(&paths, &settings.tool_paths);
        let ssh_content = fs::read_to_string(&paths.ssh_config_path).ok();
        let git_content = fs::read_to_string(&paths.gitconfig_path).ok();

        let keys_initial = scan_ssh_keys(&paths, &config, &settings.tool_paths)?;
        let discovery = discover_environment(
            ssh_content.as_deref(),
            git_content.as_deref(),
            &paths.home_dir,
            keys_initial.len(),
        );

        // Scenario D reinstall: recover managed blocks when store has not completed onboarding yet.
        let mut did_recover = false;
        if !settings.onboarding_completed && config.profiles.is_empty() {
            if let Some(ref recovered) = discovery.recovered_config {
                config = recovered.clone();
                settings.onboarding_completed = true;
                did_recover = true;
            }
        }

        // Reuse the initial key scan when no recovery altered config references.
        let keys = if did_recover {
            scan_ssh_keys(&paths, &config, &settings.tool_paths)?
        } else {
            keys_initial
        };
        let compiled_rules = compile_rules(&config);
        let (external_hosts, external_rules) = read_external_context(&paths);
        let issues = validate_config(
            &config,
            &compiled_rules,
            &external_hosts,
            &keys,
            &health,
            &paths.home_dir,
        );
        let base_hashes = compute_live_hashes(&tracked_native_paths(&paths, &config));

        let recovered_pair = if did_recover {
            Some((config.clone(), settings.onboarding_completed))
        } else {
            None
        };

        Ok((
            BootstrapPayload {
                health,
                discovery,
                config,
                settings,
                keys,
                compiled_rules,
                external_rules,
                external_hosts,
                issues,
                base_hashes,
                last_tests,
                system_locale,
                corrupt_store_backup,
            },
            recovered_pair,
        ))
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))??;

    if let Some((rec_cfg, rec_onboarded)) = recovered_pair {
        let _write_guard = state.write_lock.lock().await;
        let next_opt = {
            let store = state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
            if !store.settings.onboarding_completed && store.config.profiles.is_empty() {
                let mut next = store.clone();
                next.config = rec_cfg;
                next.settings.onboarding_completed = rec_onboarded;
                Some(next)
            } else {
                None
            }
        };
        if let Some(next_store) = next_opt {
            let paths = state.paths.clone();
            let to_save = next_store.clone();
            let saved = tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
                .await
                .map_err(|e| AppError::Other(e.to_string()))?;
            if saved.is_ok() {
                let mut store = state
                    .store
                    .lock()
                    .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
                *store = next_store;
                drop(store);
                update_tray_menu(&app, &state);
            }
        }
    }

    Ok(payload)
}

#[tauri::command]
pub async fn preview_apply(
    state: State<'_, AppState>,
    draft_config: ManagedConfig,
    strip: Option<StripInstructions>,
) -> AppResult<DiffPreview> {
    let paths = state.paths.clone();
    let (tool_paths, managed_profile_ids) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        (
            store.settings.tool_paths.clone(),
            store.config.managed_profile_ids.clone(),
        )
    };

    tokio::task::spawn_blocking(move || -> AppResult<DiffPreview> {
        let health = probe_git_health(&paths, &tool_paths);
        let keys = scan_ssh_keys(&paths, &draft_config, &tool_paths)?;
        let (mut external_hosts, _) = read_external_context(&paths);

        // Exclude external hosts explicitly selected to be stripped during import from collision check
        if let Some(ref s) = strip {
            if !s.ssh_config_ranges.is_empty() {
                external_hosts.retain(|eh| {
                    !s.ssh_config_ranges
                        .iter()
                        .any(|r| eh.line_range.start >= r.start && eh.line_range.end <= r.end)
                });
            }
        }

        let (planned, compiled_rules) =
            build_apply_plan(&paths, &draft_config, &managed_profile_ids, strip.as_ref())?;

        let base_hashes = compute_hashes_for_planned(&planned);
        let mut files = Vec::new();
        let mut total_changed = 0usize;
        let mut total_additions = 0usize;
        let mut total_deletions = 0usize;

        for pf in &planned {
            let diff = build_file_diff(
                &pf.path,
                &pf.display_path,
                pf.original.as_deref(),
                pf.proposed.as_deref(),
            );
            if diff.change_kind != FileChangeKind::Unchanged {
                total_changed += 1;
                total_additions += diff.additions;
                total_deletions += diff.deletions;
            }
            files.push(diff);
        }

        let issues = validate_config(
            &draft_config,
            &compiled_rules,
            &external_hosts,
            &keys,
            &health,
            &paths.home_dir,
        );
        let has_errors = issues.iter().any(|i| i.severity == IssueSeverity::Error);

        Ok(DiffPreview {
            files,
            total_changed,
            total_additions,
            total_deletions,
            issues,
            has_errors,
            base_hashes,
            compiled_rules,
        })
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn apply_changes(
    app: AppHandle,
    state: State<'_, AppState>,
    mut draft_config: ManagedConfig,
    expected_hashes: FileHashes,
    reason: String,
    strip: Option<StripInstructions>,
    complete_onboarding: Option<bool>,
) -> AppResult<ApplyResult> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let current_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        store.clone()
    };

    let (next_store, result) =
        tokio::task::spawn_blocking(move || -> AppResult<(PersistedStore, ApplyResult)> {
            // Only allow ReadOnly payload when transitioning into ReadOnly or finishing onboarding.
            if draft_config.protection_mode == ProtectionMode::ReadOnly {
                if current_store.config.protection_mode == ProtectionMode::ReadOnly
                    && complete_onboarding != Some(true)
                {
                    return Err(AppError::ReadOnlyMode);
                }
                let mut next = current_store;
                next.config.protection_mode = ProtectionMode::ReadOnly;
                if complete_onboarding == Some(true) {
                    next.settings.onboarding_completed = true;
                }
                save_store(&paths, &next)?;
                let new_hashes = compute_live_hashes(&tracked_native_paths(&paths, &next.config));
                let cfg_out = next.config.clone();
                return Ok((
                    next,
                    ApplyResult {
                        snapshot_id: None,
                        applied_files: Vec::new(),
                        new_hashes,
                        config: cfg_out,
                    },
                ));
            }

            // Probe environment & keys before reading native files to minimize TOCTOU window
            let health = probe_git_health(&paths, &current_store.settings.tool_paths);
            let keys = scan_ssh_keys(&paths, &draft_config, &current_store.settings.tool_paths)?;
            let (mut external_hosts, _) = read_external_context(&paths);
            if let Some(ref s) = strip {
                if !s.ssh_config_ranges.is_empty() {
                    external_hosts.retain(|eh| {
                        !s.ssh_config_ranges
                            .iter()
                            .any(|r| eh.line_range.start >= r.start && eh.line_range.end <= r.end)
                    });
                }
            }

            let (planned, compiled_rules) = build_apply_plan(
                &paths,
                &draft_config,
                &current_store.config.managed_profile_ids,
                strip.as_ref(),
            )?;

            // Verify caller base hashes strictly against freshly built `pf.original` allowlist
            if let Err(changed_path) = verify_hashes(&expected_hashes, &planned) {
                return Err(AppError::ExternalModification(changed_path));
            }

            let issues = validate_config(
                &draft_config,
                &compiled_rules,
                &external_hosts,
                &keys,
                &health,
                &paths.home_dir,
            );
            if let Some(err_issue) = issues.iter().find(|i| i.severity == IssueSeverity::Error) {
                return Err(AppError::Validation(err_issue.message_en.clone()));
            }

            let changed_items: Vec<_> = planned
                .iter()
                .filter(|pf| pf.original != pf.proposed)
                .collect();

            let snapshot_id = if !changed_items.is_empty() {
                let targets = collect_full_snapshot_targets(
                    &paths,
                    &planned,
                    &current_store.config,
                    &draft_config,
                );
                let snap = create_snapshot(&paths, &targets, &reason)?;
                let _ = save_snapshot_config(&paths, &snap.id, &current_store.config);
                Some(snap.id)
            } else {
                None
            };

            let write_outcome = (|| -> AppResult<(PersistedStore, Vec<String>)> {
                let mut applied_files = Vec::new();
                for pf in &changed_items {
                    match &pf.proposed {
                        Some(content) => {
                            atomic_write(&pf.path, content, pf.strict_perm)?;
                            applied_files.push(pf.display_path.clone());
                        }
                        None => {
                            if fs::symlink_metadata(&pf.path).is_ok() {
                                fs::remove_file(&pf.path)?;
                                applied_files.push(pf.display_path.clone());
                            }
                        }
                    }
                }

                // Record currently active managed profile IDs so future removals clean up only SSHift files
                draft_config.managed_profile_ids = draft_config
                    .profiles
                    .iter()
                    .filter(|p| p.enabled)
                    .map(|p| sanitize_profile_id(&p.id))
                    .collect();

                let mut next = current_store;
                next.config = draft_config.clone();
                prune_stale_last_tests(&mut next.last_tests, &next.config);
                if complete_onboarding == Some(true) {
                    next.settings.onboarding_completed = true;
                }
                save_store(&paths, &next)?;
                Ok((next, applied_files))
            })();

            let (next, applied_files) = match write_outcome {
                Ok(pair) => pair,
                Err(err) => {
                    if let Some(ref sid) = snapshot_id {
                        let rollback_note = match restore_snapshot_without_backup(&paths, sid) {
                            Ok(()) => format!("changes were automatically rolled back from snapshot {sid}"),
                            Err(rb_err) => format!(
                                "automatic rollback from snapshot {sid} also encountered an error ({rb_err})"
                            ),
                        };
                        return Err(AppError::Other(format!("{err}; {rollback_note}")));
                    }
                    return Err(err);
                }
            };

            let new_hashes = compute_live_hashes(&tracked_native_paths(&paths, &next.config));
            Ok((
                next,
                ApplyResult {
                    snapshot_id,
                    applied_files,
                    new_hashes,
                    config: draft_config,
                },
            ))
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;

    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    update_tray_menu(&app, &state);
    Ok(result)
}

#[tauri::command]
pub async fn enter_read_only_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    complete_onboarding: bool,
) -> AppResult<ManagedConfig> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let mut next_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        store.clone()
    };
    next_store.config.protection_mode = ProtectionMode::ReadOnly;
    if complete_onboarding {
        next_store.settings.onboarding_completed = true;
    }
    let to_save = next_store.clone();
    tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;

    let cfg = next_store.config.clone();
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    update_tray_menu(&app, &state);
    Ok(cfg)
}

#[tauri::command]
pub async fn list_keys(
    state: State<'_, AppState>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<SshKeyMeta>> {
    let paths = state.paths.clone();
    let (cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        (
            draft_config.unwrap_or_else(|| store.config.clone()),
            store.settings.tool_paths.clone(),
        )
    };
    tokio::task::spawn_blocking(move || scan_ssh_keys(&paths, &cfg, &tool_paths))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn generate_key(
    state: State<'_, AppState>,
    request: GenerateKeyRequest,
) -> AppResult<SshKeyMeta> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let purpose = request.purpose;
    let (cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.config.clone(), store.settings.tool_paths.clone())
    };
    let mut created =
        tokio::task::spawn_blocking(move || generate_ssh_key(&paths, &cfg, &tool_paths, &request))
            .await
            .map_err(|e| AppError::Other(e.to_string()))??;

    if let Some(p) = purpose {
        let paths_save = state.paths.clone();
        let next_store = {
            let store = state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
            let mut copy = store.clone();
            set_key_purpose_in_map(&mut copy.config.key_purposes, &created.filename, Some(p));
            copy
        };
        let to_save = next_store.clone();
        tokio::task::spawn_blocking(move || save_store(&paths_save, &to_save))
            .await
            .map_err(|e| AppError::Other(e.to_string()))??;
        {
            let mut store = state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
            *store = next_store;
        }
        created.declared_purpose = Some(p);
    }

    Ok(created)
}

#[tauri::command]
pub async fn set_key_purpose(
    state: State<'_, AppState>,
    key_id: String,
    purpose: Option<KeyPurpose>,
) -> AppResult<ManagedConfig> {
    let _write_guard = state.write_lock.lock().await;
    let filename = validate_safe_key_filename(&key_id)?;
    let paths = state.paths.clone();
    let next_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        let mut copy = store.clone();
        // Remove any prior casing variant before inserting the canonical filename key
        set_key_purpose_in_map(&mut copy.config.key_purposes, &filename, purpose);
        copy
    };
    let to_save = next_store.clone();
    tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;
    let updated_config = next_store.config.clone();
    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    Ok(updated_config)
}

#[tauri::command]
pub async fn fix_key_permissions(
    state: State<'_, AppState>,
    key_id: String,
) -> AppResult<Vec<SshKeyMeta>> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let (cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.config.clone(), store.settings.tool_paths.clone())
    };
    tokio::task::spawn_blocking(move || -> AppResult<Vec<SshKeyMeta>> {
        if key_id == "__ssh_dir__" {
            fix_ssh_dir_permission(&paths.ssh_dir)?;
            invalidate_passphrase_cache(&paths.ssh_dir);
        } else {
            let filename = validate_safe_key_filename(&key_id)?;
            let key_path = paths.ssh_dir.join(&filename);
            let meta = match fs::symlink_metadata(&key_path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(AppError::NotFound(format!("~/.ssh/{filename}")));
                }
                Err(e) => return Err(e.into()),
            };
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(AppError::Validation(format!(
                    "Refusing to modify permissions on non-regular file: ~/.ssh/{filename}"
                )));
            }
            fix_key_permission(&paths.ssh_dir, &key_path)?;
            invalidate_passphrase_cache(&key_path);
        }
        scan_ssh_keys(&paths, &cfg, &tool_paths)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn delete_key(
    state: State<'_, AppState>,
    key_id: String,
    confirm_filename: String,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<SshKeyMeta>> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let (persisted_cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.config.clone(), store.settings.tool_paths.clone())
    };
    let key_id_for_cleanup = key_id.trim().to_string();
    let paths_cleanup = state.paths.clone();
    let keys = tokio::task::spawn_blocking(move || -> AppResult<Vec<SshKeyMeta>> {
        // Check references in BOTH persisted and draft config (profiles + SSH hosts) to prevent accidental deletion
        if let Some(ref draft) = draft_config {
            let mut combined = persisted_cfg.clone();
            combined.profiles.extend(draft.profiles.clone());
            combined.ssh_hosts.extend(draft.ssh_hosts.clone());
            delete_ssh_key_to_trash(&paths, &combined, &key_id, &confirm_filename)?;
        } else {
            delete_ssh_key_to_trash(&paths, &persisted_cfg, &key_id, &confirm_filename)?;
        }
        let cfg = draft_config.as_ref().unwrap_or(&persisted_cfg);
        scan_ssh_keys(&paths, cfg, &tool_paths)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))??;

    // Prune stale declared purpose entry for the deleted key if present
    let cleaned_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let stale: Vec<String> = store
            .config
            .key_purposes
            .keys()
            .filter(|k| same_key_name(k.trim(), &key_id_for_cleanup))
            .cloned()
            .collect();
        if stale.is_empty() {
            None
        } else {
            let mut copy = store.clone();
            for k in stale {
                copy.config.key_purposes.remove(&k);
            }
            Some(copy)
        }
    };
    if let Some(next_store) = cleaned_store {
        let to_save = next_store.clone();
        let _ = tokio::task::spawn_blocking(move || save_store(&paths_cleanup, &to_save)).await;
        if let Ok(mut store) = state.store.lock() {
            *store = next_store;
        }
    }

    Ok(keys)
}

#[tauri::command]
pub async fn rename_key(
    app: AppHandle,
    state: State<'_, AppState>,
    key_id: String,
    new_filename: String,
) -> AppResult<RenameKeyResult> {
    let _write_guard = state.write_lock.lock().await;
    let old_name = validate_safe_key_filename(&key_id)?;
    let new_name = validate_safe_key_filename(&new_filename)?;
    if old_name == new_name {
        return Err(AppError::Validation(
            "New key filename must be different from the current filename".to_string(),
        ));
    }

    let paths = state.paths.clone();
    let current_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        store.clone()
    };

    let (next_store, result) = tokio::task::spawn_blocking(move || -> AppResult<_> {
        let mut next_config = current_store.config.clone();
        let new_priv_path = paths.ssh_dir.join(&new_name);
        let new_display_path = contract_tilde(&new_priv_path, &paths.home_dir);
        let new_pub_display = format!("{new_display_path}.pub");
        let old_priv_path = paths.ssh_dir.join(&old_name);
        let old_pub_path = paths.ssh_dir.join(format!("{old_name}.pub"));

        let path_matches = |raw: &str, target: &Path, expected_fname: &str| -> bool {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return false;
            }
            let expanded = expand_tilde(trimmed, &paths.home_dir);
            if expanded == target {
                return true;
            }
            expanded
                .parent()
                .zip(expanded.file_name())
                .map(|(par, fname)| {
                    same_path_dir(par, &paths.ssh_dir)
                        && same_key_name(&fname.to_string_lossy(), expected_fname)
                })
                .unwrap_or(false)
        };

        let mut updated_endpoints = 0usize;
        let mut updated_signing = 0usize;
        let mut updated_hosts = 0usize;
        let old_pub_fname = format!("{old_name}.pub");

        for profile in &mut next_config.profiles {
            for ep in &mut profile.endpoints {
                let id_match = ep.key_path.trim().is_empty()
                    && !ep.key_id.trim().is_empty()
                    && same_key_name(ep.key_id.trim(), &old_name);
                let path_match = path_matches(&ep.key_path, &old_priv_path, &old_name);
                if id_match || path_match {
                    ep.key_id = new_name.clone();
                    ep.key_path = new_display_path.clone();
                    updated_endpoints += 1;
                }
            }
            if let Some(ref raw_signing) = profile.signing_key_path {
                if path_matches(raw_signing, &old_pub_path, &old_pub_fname)
                    || path_matches(raw_signing, &old_priv_path, &old_name)
                {
                    profile.signing_key_path = Some(new_pub_display.clone());
                    updated_signing += 1;
                }
            }
        }

        for host in &mut next_config.ssh_hosts {
            let id_match = host.key_path.trim().is_empty()
                && !host.key_id.trim().is_empty()
                && same_key_name(host.key_id.trim(), &old_name);
            let path_match = path_matches(&host.key_path, &old_priv_path, &old_name);
            if id_match || path_match {
                host.key_id = new_name.clone();
                host.key_path = new_display_path.clone();
                updated_hosts += 1;
            }
        }

        // Migrate declared purpose tag if present
        let old_purpose_keys: Vec<String> = next_config
            .key_purposes
            .keys()
            .filter(|k| same_key_name(k.trim(), &old_name))
            .cloned()
            .collect();
        let mut migrated_purpose = None;
        for k in old_purpose_keys {
            if let Some(p) = next_config.key_purposes.remove(&k) {
                migrated_purpose = Some(p);
            }
        }
        if let Some(p) = migrated_purpose {
            set_key_purpose_in_map(&mut next_config.key_purposes, &new_name, Some(p));
        }

        let has_managed_refs = updated_endpoints > 0 || updated_hosts > 0 || updated_signing > 0;
        let (planned_all, planned_changes) = if has_managed_refs {
            let prev_managed = current_store.config.managed_profile_ids.clone();
            let (planned, _rules) = build_apply_plan(&paths, &next_config, &prev_managed, None)?;
            let changed: Vec<_> = planned
                .iter()
                .filter(|pf| pf.original != pf.proposed)
                .cloned()
                .collect();
            (planned, changed)
        } else {
            (Vec::new(), Vec::new())
        };

        // Rename key files on disk BEFORE creating any snapshot so a failed rename never leaves an orphan snapshot
        rename_ssh_key_files(&paths, &old_name, &new_name)?;

        let mut snapshot_id: Option<String> = None;
        if !planned_changes.is_empty() {
            let targets = collect_full_snapshot_targets(
                &paths,
                &planned_all,
                &current_store.config,
                &next_config,
            );
            let reason = format!("Rename SSH key {old_name} -> {new_name}");
            match create_snapshot(&paths, &targets, &reason) {
                Ok(snap) => {
                    let _ = save_snapshot_config(&paths, &snap.id, &current_store.config);
                    snapshot_id = Some(snap.id);
                }
                Err(err) => {
                    let _ = rename_ssh_key_files(&paths, &new_name, &old_name);
                    return Err(err);
                }
            }
        }

        // Write updated native config files & persisted store; roll back both on any failure
        let write_outcome = (|| -> AppResult<PersistedStore> {
            for pf in &planned_changes {
                match &pf.proposed {
                    Some(content) => atomic_write(&pf.path, content, pf.strict_perm)?,
                    None => {
                        if fs::symlink_metadata(&pf.path).is_ok() {
                            fs::remove_file(&pf.path)?;
                        }
                    }
                }
            }
            let mut next = current_store.clone();
            next.config = next_config.clone();
            save_store(&paths, &next)?;
            Ok(next)
        })();

        let next = match write_outcome {
            Ok(store) => store,
            Err(err) => {
                let _ = rename_ssh_key_files(&paths, &new_name, &old_name);
                if let Some(ref sid) = snapshot_id {
                    let _ = restore_snapshot_without_backup(&paths, sid);
                }
                return Err(err);
            }
        };

        let keys = scan_ssh_keys(&paths, &next.config, &next.settings.tool_paths)?;
        Ok((
            next.clone(),
            RenameKeyResult {
                config: next.config,
                keys,
                updated_endpoints,
                updated_hosts,
                updated_signing,
                snapshot_id,
            },
        ))
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))??;

    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    update_tray_menu(&app, &state);
    Ok(result)
}

#[tauri::command]
pub async fn read_public_key(
    state: State<'_, AppState>,
    key_id: String,
) -> AppResult<Option<String>> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || read_ssh_public_key(&paths, &key_id))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn regenerate_public_key(
    state: State<'_, AppState>,
    request: RegeneratePublicKeyRequest,
) -> AppResult<RegeneratePublicKeyResult> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let (persisted_cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.config.clone(), store.settings.tool_paths.clone())
    };
    tokio::task::spawn_blocking(move || {
        let cfg = request.draft_config.as_ref().unwrap_or(&persisted_cfg);
        regenerate_ssh_public_key(
            &paths,
            cfg,
            &tool_paths,
            &request.key_id,
            request.passphrase.as_deref(),
            request.comment.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn import_key(
    state: State<'_, AppState>,
    request: ImportKeyRequest,
) -> AppResult<ImportKeyResult> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let purpose = request.purpose;
    let (persisted_cfg, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.config.clone(), store.settings.tool_paths.clone())
    };

    let mut imported = tokio::task::spawn_blocking(move || {
        let mut cfg = request.draft_config.clone().unwrap_or(persisted_cfg);
        if let Some(p) = request.purpose {
            if let Ok(safe_name) = validate_safe_key_filename(&request.filename) {
                set_key_purpose_in_map(&mut cfg.key_purposes, &safe_name, Some(p));
            }
        }
        import_ssh_key(&paths, &cfg, &tool_paths, &request)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))??;

    if let Some(p) = purpose {
        let paths_save = state.paths.clone();
        let key_fname = imported.key.filename.clone();
        let next_store = {
            let store = state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
            let mut copy = store.clone();
            set_key_purpose_in_map(&mut copy.config.key_purposes, &key_fname, Some(p));
            copy
        };
        let to_save = next_store.clone();
        tokio::task::spawn_blocking(move || save_store(&paths_save, &to_save))
            .await
            .map_err(|e| AppError::Other(e.to_string()))??;
        {
            let mut store = state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
            *store = next_store;
        }
        imported.key.declared_purpose = Some(p);
        for k in &mut imported.keys {
            if k.filename == key_fname {
                k.declared_purpose = Some(p);
            }
        }
    }

    Ok(imported)
}

#[tauri::command]
pub async fn open_ssh_host_terminal(
    state: State<'_, AppState>,
    host_id: String,
) -> AppResult<()> {
    let home_dir = state.paths.home_dir.clone();
    let (alias, tool_paths, preferred_terminal) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let host = store
            .config
            .ssh_hosts
            .iter()
            .find(|h| h.id == host_id)
            .ok_or_else(|| {
                AppError::Validation(
                    "This SSH host is not yet applied to ~/.ssh/config; apply pending changes first"
                        .to_string(),
                )
            })?;
        if !host.enabled {
            return Err(AppError::Validation(
                "This SSH host is currently disabled; enable and apply it before connecting"
                    .to_string(),
            ));
        }
        (
            host.alias.clone(),
            store.settings.tool_paths.clone(),
            store.settings.preferred_terminal.clone(),
        )
    };
    tokio::task::spawn_blocking(move || {
        open_ssh_host_in_terminal(
            &alias,
            &tool_paths,
            &home_dir,
            preferred_terminal.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn test_ssh_host(
    state: State<'_, AppState>,
    host_id: String,
    verbose: Option<bool>,
) -> AppResult<SshTestResult> {
    let verbose = verbose.unwrap_or(false);
    let (alias, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let host = store
            .config
            .ssh_hosts
            .iter()
            .find(|h| h.id == host_id)
            .ok_or_else(|| {
                AppError::Validation(
                    "This SSH host is not yet applied to ~/.ssh/config; apply pending changes first"
                        .to_string(),
                )
            })?;
        if !host.enabled {
            return Err(AppError::Validation(
                "This SSH host is currently disabled; enable and apply it before testing"
                    .to_string(),
            ));
        }
        (host.alias.clone(), store.settings.tool_paths.clone())
    };
    let cfg_path = state.paths.ssh_config_path.clone();
    let res = test_ssh_host_connectivity(&tool_paths, host_id.clone(), alias, Some(&cfg_path), verbose).await;
    let _write_guard = state.write_lock.lock().await;
    let next_opt = state.store.lock().ok().and_then(|s| {
        if !s.config.ssh_hosts.iter().any(|h| h.id == host_id) {
            return None;
        }
        let key = format!("ssh_host:{host_id}");
        if let Some(existing) = s.last_tests.get(&key) {
            if is_newer_tested_at(&existing.tested_at, &res.tested_at) {
                return None;
            }
        }
        let mut next = s.clone();
        next.last_tests.insert(key, res.clone());
        Some(next)
    });
    if let Some(next_store) = next_opt {
        let paths = state.paths.clone();
        let to_save = next_store.clone();
        if tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false)
        {
            if let Ok(mut store) = state.store.lock() {
                *store = next_store;
            }
        }
    }
    Ok(res)
}

#[tauri::command]
pub async fn test_endpoint_ssh(
    state: State<'_, AppState>,
    profile_id: String,
    endpoint_id: String,
    target_host: String,
    verbose: Option<bool>,
) -> AppResult<SshTestResult> {
    let verbose = verbose.unwrap_or(false);
    let (tool_paths, read_only, direct_probe) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let direct = store
            .config
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .and_then(|p| {
                let ep = p.endpoints.iter().find(|e| e.id == endpoint_id)?;
                let first_alias = ep
                    .aliases
                    .iter()
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty());
                if p.route_strategy == RouteStrategy::SshCommand
                    && !ep.is_default_host
                    && first_alias.is_none()
                    && !ep.hostname.trim().is_empty()
                {
                    Some((
                        ep.hostname.trim().to_string(),
                        ep.port,
                        ep.user.clone(),
                        ep.key_path.clone(),
                        ep.proxy_jump.clone(),
                        ep.proxy_command.clone(),
                    ))
                } else {
                    None
                }
            });
        (
            store.settings.tool_paths.clone(),
            store.config.protection_mode == ProtectionMode::ReadOnly,
            direct,
        )
    };
    let paths = state.paths.clone();
    let cfg_path = state.paths.ssh_config_path.clone();
    let res = if let Some((hostname, port, user, key_path, proxy_jump, proxy_command)) = direct_probe
    {
        match probe_ssh_identity(
            &paths,
            &tool_paths,
            &hostname,
            port,
            &user,
            &key_path,
            proxy_jump.as_deref(),
            proxy_command.as_deref(),
            read_only,
            verbose,
        )
        .await
        {
            Ok(mut r) => {
                r.profile_id = profile_id;
                r.endpoint_id = endpoint_id.clone();
                r
            }
            Err(e) => SshTestResult {
                endpoint_id: endpoint_id.clone(),
                profile_id,
                target_host: hostname.clone(),
                success: false,
                authenticated_user: None,
                exit_code: None,
                latency_ms: 0,
                summary: e.to_string(),
                raw_output: e.to_string(),
                tested_at: Utc::now().to_rfc3339(),
                command: format!("ssh {} {}", if verbose { "-Tv" } else { "-T" }, hostname),
                verbose,
            },
        }
    } else {
        test_ssh_connection(
            &tool_paths,
            profile_id,
            endpoint_id.clone(),
            target_host,
            Some(&cfg_path),
            read_only,
            verbose,
        )
        .await
    };

    let _write_guard = state.write_lock.lock().await;
    let next_opt = state.store.lock().ok().map(|s| {
        let mut next = s.clone();
        next.last_tests.insert(endpoint_id, res.clone());
        next
    });
    if let Some(next_store) = next_opt {
        let paths = state.paths.clone();
        let to_save = next_store.clone();
        if tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false)
        {
            if let Ok(mut store) = state.store.lock() {
                *store = next_store;
            }
        }
    }
    Ok(res)
}

#[tauri::command]
pub async fn test_all_endpoints_ssh(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<Vec<SshTestResult>> {
    enum EndpointProbeTarget {
        HostAlias {
            profile_id: String,
            endpoint_id: String,
            target_host: String,
        },
        DirectSshCommand {
            profile_id: String,
            endpoint_id: String,
            hostname: String,
            port: u16,
            user: String,
            key_path: String,
            proxy_jump: Option<String>,
            proxy_command: Option<String>,
        },
    }

    let (tool_paths, read_only, targets) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let mut list = Vec::new();
        for p in store.config.profiles.iter().filter(|p| p.enabled) {
            for ep in &p.endpoints {
                let first_alias = ep
                    .aliases
                    .iter()
                    .map(|s| s.trim())
                    .find(|s| !s.is_empty())
                    .map(str::to_string);
                if p.route_strategy == RouteStrategy::SshCommand
                    && !ep.is_default_host
                    && first_alias.is_none()
                {
                    if !ep.hostname.trim().is_empty() {
                        list.push(EndpointProbeTarget::DirectSshCommand {
                            profile_id: p.id.clone(),
                            endpoint_id: ep.id.clone(),
                            hostname: ep.hostname.trim().to_string(),
                            port: ep.port,
                            user: ep.user.clone(),
                            key_path: ep.key_path.clone(),
                            proxy_jump: ep.proxy_jump.clone(),
                            proxy_command: ep.proxy_command.clone(),
                        });
                    }
                    continue;
                }
                let target = if ep.is_default_host {
                    ep.hostname.trim().to_string()
                } else {
                    first_alias.unwrap_or_else(|| ep.hostname.trim().to_string())
                };
                if !target.is_empty() {
                    list.push(EndpointProbeTarget::HostAlias {
                        profile_id: p.id.clone(),
                        endpoint_id: ep.id.clone(),
                        target_host: target,
                    });
                }
            }
        }
        (
            store.settings.tool_paths.clone(),
            store.config.protection_mode == ProtectionMode::ReadOnly,
            list,
        )
    };

    let paths = state.paths.clone();
    let cfg_path = state.paths.ssh_config_path.clone();
    let mut set = JoinSet::new();
    for item in targets {
        let tp = tool_paths.clone();
        let cp = cfg_path.clone();
        let p_ctx = paths.clone();
        set.spawn(async move {
            match item {
                EndpointProbeTarget::HostAlias {
                    profile_id,
                    endpoint_id,
                    target_host,
                } => test_ssh_connection(&tp, profile_id, endpoint_id, target_host, Some(&cp), read_only, false).await,
                EndpointProbeTarget::DirectSshCommand {
                    profile_id,
                    endpoint_id,
                    hostname,
                    port,
                    user,
                    key_path,
                    proxy_jump,
                    proxy_command,
                } => match probe_ssh_identity(
                    &p_ctx,
                    &tp,
                    &hostname,
                    port,
                    &user,
                    &key_path,
                    proxy_jump.as_deref(),
                    proxy_command.as_deref(),
                    read_only,
                    false,
                )
                .await
                {
                    Ok(mut res) => {
                        res.profile_id = profile_id;
                        res.endpoint_id = endpoint_id;
                        res
                    }
                    Err(e) => SshTestResult {
                        endpoint_id,
                        profile_id,
                        target_host: hostname.clone(),
                        success: false,
                        authenticated_user: None,
                        exit_code: None,
                        latency_ms: 0,
                        summary: e.to_string(),
                        raw_output: e.to_string(),
                        tested_at: Utc::now().to_rfc3339(),
                        command: format!("ssh -T {hostname}"),
                        verbose: false,
                    },
                },
            }
        });
    }

    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(res) = joined {
            let _ = app.emit("ssh-test-progress", &res);
            results.push(res);
        }
    }

    let _write_guard = state.write_lock.lock().await;
    let next_opt = state.store.lock().ok().and_then(|s| {
        let valid_endpoints: HashSet<&str> = s
            .config
            .profiles
            .iter()
            .flat_map(|p| p.endpoints.iter().map(|e| e.id.as_str()))
            .collect();
        let mut next = s.clone();
        let mut changed = false;
        for r in &results {
            if !valid_endpoints.contains(r.endpoint_id.as_str()) {
                continue;
            }
            if let Some(existing) = next.last_tests.get(&r.endpoint_id) {
                if is_newer_tested_at(&existing.tested_at, &r.tested_at) {
                    continue;
                }
            }
            next.last_tests.insert(r.endpoint_id.clone(), r.clone());
            changed = true;
        }
        changed.then_some(next)
    });
    if let Some(next_store) = next_opt {
        let save_paths = state.paths.clone();
        let to_save = next_store.clone();
        if tokio::task::spawn_blocking(move || save_store(&save_paths, &to_save))
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false)
        {
            if let Ok(mut store) = state.store.lock() {
                *store = next_store;
            }
        }
    }

    Ok(results)
}

#[tauri::command]
pub async fn detect_ssh_owner(
    state: State<'_, AppState>,
    hostname: String,
    port: u16,
    user: String,
    key_path: String,
    proxy_jump: Option<String>,
    proxy_command: Option<String>,
) -> AppResult<SshTestResult> {
    let (tool_paths, read_only) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        (
            store.settings.tool_paths.clone(),
            store.config.protection_mode == ProtectionMode::ReadOnly,
        )
    };
    let paths = state.paths.clone();
    probe_ssh_identity(
        &paths,
        &tool_paths,
        &hostname,
        port,
        &user,
        &key_path,
        proxy_jump.as_deref(),
        proxy_command.as_deref(),
        read_only,
        false,
    )
    .await
}

#[tauri::command]
pub fn test_route_match(
    state: State<'_, AppState>,
    input: String,
    draft_config: ManagedConfig,
) -> AppResult<RouteTestResult> {
    let tool_paths = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .settings
        .tool_paths
        .clone();
    let compiled = compile_rules(&draft_config);
    let (_, external_rules) = read_external_context(&state.paths);
    let repo_remotes = if is_url_input(&input) {
        Vec::new()
    } else {
        let expanded = expand_tilde(input.trim(), &state.paths.home_dir);
        read_repo_remote_urls(&expanded)
    };
    let mut result = match_route_with_remotes(
        &input,
        &draft_config,
        &compiled,
        &external_rules,
        &state.paths.home_dir,
        &repo_remotes,
        None,
    );
    let should_query_ssh = (result.detected_kind == "remote_url"
        || result.detected_remote_url.is_some())
        && result.ssh_via.as_deref() != Some("https");
    let ssh_resolved = if should_query_ssh {
        result
            .effective_host_alias
            .as_deref()
            .or(result.extracted_host.as_deref())
            .and_then(|h| resolve_ssh_host(&tool_paths, h, Some(&state.paths.ssh_config_path)))
    } else {
        None
    };
    attach_ssh_resolved(&mut result, &draft_config, ssh_resolved);
    Ok(result)
}

#[tauri::command]
pub async fn get_raw_config_files(state: State<'_, AppState>) -> AppResult<Vec<RawConfigFileView>> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || -> AppResult<Vec<RawConfigFileView>> {
        let mut views = Vec::new();

        let push_view = |id: String, path: PathBuf, views: &mut Vec<RawConfigFileView>| {
            let meta_opt = fs::symlink_metadata(&path).ok();
            let is_regular = meta_opt
                .as_ref()
                .is_some_and(|m| !m.file_type().is_symlink() && m.file_type().is_file());
            let (exists, full_content, has_managed_block, sha256) = if is_regular {
                match fs::read_to_string(&path) {
                    Ok(raw) if contains_private_key_header(&raw) => (
                        true,
                        "# [Blocked by SSHift: private key header detected]".to_string(),
                        false,
                        String::new(),
                    ),
                    Ok(raw) => {
                        let split = split_managed_block(&raw);
                        let hash = sha256_str(&raw);
                        (true, raw, split.has_block, hash)
                    }
                    Err(_) => (true, String::new(), false, String::new()),
                }
            } else {
                (false, String::new(), false, String::new())
            };
            views.push(RawConfigFileView {
                id,
                display_path: paths.display_path(&path),
                path: path.to_string_lossy().to_string(),
                exists,
                has_managed_block,
                sha256,
                segments: build_segments(&full_content),
                full_content,
            });
        };

        push_view(
            "ssh_config".to_string(),
            paths.ssh_config_path.clone(),
            &mut views,
        );
        push_view(
            "gitconfig".to_string(),
            paths.gitconfig_path.clone(),
            &mut views,
        );

        if paths.gitconfig_d_dir.exists() {
            let mut sub_files = Vec::new();
            if let Ok(rd) = fs::read_dir(&paths.gitconfig_d_dir) {
                for entry in rd.flatten() {
                    let is_regular = entry
                        .file_type()
                        .map(|ft| !ft.is_symlink() && ft.is_file())
                        .unwrap_or(false);
                    if is_regular {
                        let name = entry.file_name().to_string_lossy().to_string();
                        if !name.starts_with('.') {
                            sub_files.push((name, entry.path()));
                        }
                    }
                }
            }
            sub_files.sort_by(|a, b| a.0.cmp(&b.0));
            for (name, path) in sub_files {
                push_view(format!("gitconfig_d:{name}"), path, &mut views);
            }
        }

        Ok(views)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

struct DetectedEditor {
    id: &'static str,
    name: &'static str,
    target: Option<PathBuf>,
}

fn detect_installed_editors(home_dir: &std::path::Path) -> Vec<DetectedEditor> {
    let mut found = vec![DetectedEditor {
        id: "default",
        name: "Default",
        target: None,
    }];

    #[cfg(target_os = "macos")]
    {
        let roots = [
            PathBuf::from("/Applications"),
            home_dir.join("Applications"),
            home_dir.join("Applications/JetBrains Toolbox"),
        ];
        let candidates: &[(&str, &str, &[&str])] = &[
            ("cursor", "Cursor", &["Cursor.app"]),
            ("vscode", "VS Code", &["Visual Studio Code.app"]),
            ("vscode_insiders", "VS Code Insiders", &["Visual Studio Code - Insiders.app"]),
            ("antigravity", "Antigravity", &["Antigravity.app"]),
            ("zed", "Zed", &["Zed.app"]),
            ("windsurf", "Windsurf", &["Windsurf.app"]),
            ("trae", "Trae", &["Trae.app"]),
            (
                "idea",
                "IntelliJ IDEA",
                &[
                    "IntelliJ IDEA.app",
                    "IntelliJ IDEA Ultimate.app",
                    "IntelliJ IDEA CE.app",
                ],
            ),
            ("webstorm", "WebStorm", &["WebStorm.app"]),
            ("pycharm", "PyCharm", &["PyCharm.app", "PyCharm CE.app"]),
            ("goland", "GoLand", &["GoLand.app"]),
            ("sublime", "Sublime Text", &["Sublime Text.app"]),
            ("coteditor", "CotEditor", &["CotEditor.app"]),
            ("bbedit", "BBEdit", &["BBEdit.app"]),
            ("nova", "Nova", &["Nova.app"]),
            ("xcode", "Xcode", &["Xcode.app"]),
        ];
        'outer: for (id, name, bundles) in candidates {
            for root in &roots {
                for bundle in *bundles {
                    let candidate_path = root.join(bundle);
                    if candidate_path.exists() {
                        found.push(DetectedEditor {
                            id,
                            name,
                            target: Some(candidate_path),
                        });
                        continue 'outer;
                    }
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        let _ = home_dir;
        let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        let find_in_path = |names: &[&str]| -> Option<PathBuf> {
            for dir in &path_dirs {
                for n in names {
                    let p = dir.join(n);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
            None
        };
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let prog = std::env::var_os("ProgramFiles").map(PathBuf::from);
        let candidates: &[(&str, &str, &[&str], &[&str], &[(&str, &str)])] = &[
            ("cursor", "Cursor", &["cursor.exe"], &["cursor.cmd"], &[("local", "Programs/cursor/Cursor.exe")]),
            ("vscode", "VS Code", &["Code.exe", "code.exe"], &["code.cmd"], &[("local", "Programs/Microsoft VS Code/Code.exe"), ("prog", "Microsoft VS Code/Code.exe")]),
            ("notepadpp", "Notepad++", &["notepad++.exe"], &[], &[("prog", "Notepad++/notepad++.exe")]),
            ("sublime", "Sublime Text", &["subl.exe", "sublime_text.exe"], &[], &[("prog", "Sublime Text/sublime_text.exe")]),
            ("idea", "IntelliJ IDEA", &["idea64.exe"], &["idea.cmd"], &[]),
            ("webstorm", "WebStorm", &["webstorm64.exe"], &["webstorm.cmd"], &[]),
        ];
        for (id, name, exe_bins, cmd_bins, fallbacks) in candidates {
            let mut hit = find_in_path(exe_bins);
            if hit.is_none() {
                for (kind, rel) in *fallbacks {
                    let base = if *kind == "local" { local.as_ref() } else { prog.as_ref() };
                    if let Some(b) = base {
                        let p = b.join(rel);
                        if p.is_file() {
                            hit = Some(p);
                            break;
                        }
                    }
                }
            }
            if hit.is_none() {
                hit = find_in_path(cmd_bins);
            }
            if let Some(target) = hit {
                found.push(DetectedEditor { id, name, target: Some(target) });
            }
        }
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = home_dir;
        let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|v| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        let candidates: &[(&str, &str, &str)] = &[
            ("cursor", "Cursor", "cursor"),
            ("vscode", "VS Code", "code"),
            ("zed", "Zed", "zed"),
            ("sublime", "Sublime Text", "subl"),
            ("kate", "Kate", "kate"),
            ("gedit", "gedit", "gedit"),
        ];
        for (id, name, bin) in candidates {
            if let Some(p) = path_dirs.iter().map(|d| d.join(bin)).find(|p| p.is_file()) {
                found.push(DetectedEditor { id, name, target: Some(p) });
            }
        }
    }

    found
}

#[tauri::command]
pub async fn list_installed_editors(state: State<'_, AppState>) -> AppResult<Vec<InstalledEditor>> {
    let home = state.paths.home_dir.clone();
    tokio::task::spawn_blocking(move || {
        detect_installed_editors(&home)
            .into_iter()
            .map(|e| InstalledEditor {
                id: e.id.to_string(),
                name: e.name.to_string(),
            })
            .collect()
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))
}

#[tauri::command]
pub async fn list_installed_terminals(
    state: State<'_, AppState>,
) -> AppResult<Vec<InstalledTerminal>> {
    let home = state.paths.home_dir.clone();
    tokio::task::spawn_blocking(move || detect_installed_terminals(&home))
        .await
        .map_err(|e| AppError::Other(e.to_string()))
}

#[tauri::command]
pub fn open_config_file_external(
    state: State<'_, AppState>,
    path: String,
    reveal: Option<bool>,
    editor_id: Option<String>,
) -> AppResult<()> {
    let target = PathBuf::from(path.trim());
    if !target.exists() {
        return Err(AppError::NotFound(path));
    }

    // Strict allowlist: only permit ~/.ssh/config, ~/.gitconfig, or files inside ~/.gitconfig.d/
    let canon_target = fs::canonicalize(&target)?;
    let matches_exact = |allowed: &PathBuf| -> bool {
        allowed.exists()
            && fs::canonicalize(allowed)
                .map(|c| c == canon_target)
                .unwrap_or(false)
    };
    let in_gitconfig_d = state.paths.gitconfig_d_dir.exists()
        && canon_target
            .parent()
            .zip(fs::canonicalize(&state.paths.gitconfig_d_dir).ok())
            .map(|(tp, gd)| tp == gd)
            .unwrap_or(false)
        && canon_target.is_file();

    if !matches_exact(&state.paths.ssh_config_path)
        && !matches_exact(&state.paths.gitconfig_path)
        && !in_gitconfig_d
    {
        return Err(AppError::Validation(
            "Only ~/.ssh/config, ~/.gitconfig, and ~/.gitconfig.d/* can be opened here".to_string(),
        ));
    }

    let reveal_mode = reveal.unwrap_or(false);
    let chosen_app = editor_id
        .as_deref()
        .filter(|id| !id.is_empty() && *id != "default")
        .and_then(|wanted| {
            detect_installed_editors(&state.paths.home_dir)
                .into_iter()
                .find(|e| e.id == wanted)
                .and_then(|e| e.target)
        });

    #[cfg(target_os = "macos")]
    {
        let status = if reveal_mode {
            Command::new("open").arg("-R").arg(&canon_target).status()?
        } else if let Some(ref app_bundle) = chosen_app {
            Command::new("open")
                .arg("-a")
                .arg(app_bundle)
                .arg(&canon_target)
                .status()?
        } else {
            // `-t` opens extensionless dotfiles (like `.gitconfig` & `config`) in the default text editor
            let s = Command::new("open").arg("-t").arg(&canon_target).status()?;
            if s.success() {
                s
            } else {
                Command::new("open").arg(&canon_target).status()?
            }
        };
        if !status.success() {
            return Err(AppError::CommandFailed {
                cmd: "open".to_string(),
                detail: "macOS failed to open the config file".to_string(),
            });
        }
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let launch_target = windows_launch_path(&canon_target);

        if reveal_mode {
            Command::new("explorer")
                .arg(format!("/select,{}", launch_target.display()))
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: "explorer".to_string(),
                    detail: e.to_string(),
                })?;
        } else if let Some(ref exe) = chosen_app {
            let is_batch = exe
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
            let mut cmd = Command::new(exe);
            cmd.arg(&launch_target);
            if is_batch {
                cmd.creation_flags(CREATE_NO_WINDOW);
            }
            cmd.spawn().map_err(|e| AppError::CommandFailed {
                cmd: exe.display().to_string(),
                detail: e.to_string(),
            })?;
        } else {
            Command::new("notepad")
                .arg(&launch_target)
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: "notepad".to_string(),
                    detail: e.to_string(),
                })?;
        }
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        if reveal_mode {
            let dir = canon_target.parent().unwrap_or(canon_target.as_path());
            Command::new("xdg-open").arg(dir).spawn().map_err(|e| AppError::CommandFailed {
                cmd: "xdg-open".to_string(),
                detail: e.to_string(),
            })?;
        } else if let Some(ref bin) = chosen_app {
            Command::new(bin)
                .arg(&canon_target)
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: bin.display().to_string(),
                    detail: e.to_string(),
                })?;
        } else {
            Command::new("xdg-open")
                .arg(&canon_target)
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: "xdg-open".to_string(),
                    detail: e.to_string(),
                })?;
        }
    }

    Ok(())
}

#[tauri::command]
pub async fn get_snapshots(state: State<'_, AppState>) -> AppResult<Vec<SnapshotMeta>> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || list_snapshots(&paths))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn get_snapshot_storage(state: State<'_, AppState>) -> AppResult<SnapshotStorageInfo> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || get_snapshot_storage_info(&paths))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn delete_snapshot_item(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<()> {
    let _write_guard = state.write_lock.lock().await;
    {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
    }
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || delete_snapshot(&paths, &snapshot_id))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn clear_all_snapshots(
    state: State<'_, AppState>,
    keep_latest: Option<usize>,
) -> AppResult<usize> {
    let _write_guard = state.write_lock.lock().await;
    {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
    }
    let paths = state.paths.clone();
    let keep = keep_latest.unwrap_or(0);
    tokio::task::spawn_blocking(move || clear_snapshots(&paths, keep))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub fn open_snapshots_dir(state: State<'_, AppState>) -> AppResult<()> {
    let dir = state.paths.snapshots_dir();
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
    }
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("open").arg(&dir).status()?;
        if !status.success() {
            return Err(AppError::CommandFailed {
                cmd: "open".to_string(),
                detail: "Failed to open snapshots folder".to_string(),
            });
        }
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(&dir)
            .spawn()
            .map_err(|e| AppError::CommandFailed {
                cmd: "explorer".to_string(),
                detail: e.to_string(),
            })?;
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        Command::new("xdg-open")
            .arg(&dir)
            .spawn()
            .map_err(|e| AppError::CommandFailed {
                cmd: "xdg-open".to_string(),
                detail: e.to_string(),
            })?;
    }
    Ok(())
}

fn find_orphan_managed_snippets(
    paths: &PathContext,
    current_managed_ids: &[String],
    snapshot_id: &str,
) -> AppResult<Vec<PathBuf>> {
    let meta = load_snapshot_meta(paths, snapshot_id)?;
    let snap_paths: HashSet<PathBuf> = meta
        .files
        .iter()
        .map(|f| PathBuf::from(&f.original_path))
        .collect();

    let restored_ids: HashSet<String> =
        if let Some(saved_cfg) = load_snapshot_config(paths, snapshot_id).ok().flatten() {
            saved_cfg
                .profiles
                .iter()
                .filter(|p| p.enabled)
                .map(|p| sanitize_profile_id(&p.id))
                .collect()
        } else {
            match meta
                .files
                .iter()
                .find(|f| Path::new(&f.original_path) == paths.gitconfig_path)
            {
                // Legacy snapshot did not touch ~/.gitconfig, so existing active includes stay intact.
                None => return Ok(Vec::new()),
                Some(git_entry) if !git_entry.existed => HashSet::new(),
                Some(git_entry) => {
                    if !is_valid_snapshot_relative_name(&git_entry.relative_name) {
                        return Err(AppError::Validation(format!(
                            "Invalid snapshot artifact path: {}",
                            git_entry.relative_name
                        )));
                    }
                    let snap_dir = paths.snapshots_dir().join(snapshot_id);
                    let txt = read_snapshot_blob(&snap_dir, &git_entry.relative_name)?;
                    parse_gitconfig(&txt, &paths.home_dir)
                        .include_ifs
                        .into_iter()
                        .filter(|inc| inc.in_managed_block)
                        .filter_map(|inc| {
                            Path::new(&inc.path)
                                .file_name()
                                .map(|n| sanitize_profile_id(&n.to_string_lossy()))
                        })
                        .collect()
                }
            }
        };

    let mut orphans = Vec::new();
    let mut seen = HashSet::new();
    for raw_id in current_managed_ids {
        let pid = sanitize_profile_id(raw_id);
        if restored_ids.contains(&pid) || !seen.insert(pid.clone()) {
            continue;
        }
        let candidate = paths.gitconfig_d_dir.join(&pid);
        if snap_paths.contains(&candidate) {
            continue;
        }
        let Ok(file_meta) = fs::symlink_metadata(&candidate) else {
            continue;
        };
        if file_meta.file_type().is_symlink() || !file_meta.file_type().is_file() {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&candidate) {
            if content.starts_with(GENERATED_IDENTITY_MARKER) {
                orphans.push(candidate);
            }
        }
    }
    orphans.sort();
    Ok(orphans)
}

#[tauri::command]
pub fn preview_snapshot_rollback(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<Vec<FileDiff>> {
    let managed_ids = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .config
        .managed_profile_ids
        .clone();
    let orphans = find_orphan_managed_snippets(&state.paths, &managed_ids, &snapshot_id)?;
    diff_snapshot_rollback_with_extra_removals(&state.paths, &snapshot_id, &orphans)
}

#[tauri::command]
pub async fn apply_snapshot_rollback(
    app: AppHandle,
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<SnapshotMeta> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let current_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        store.clone()
    };

    let (next_store, backup) =
        tokio::task::spawn_blocking(move || -> AppResult<(PersistedStore, SnapshotMeta)> {
            let prev_config = current_store.config.clone();
            let saved_target_config = load_snapshot_config(&paths, &snapshot_id).ok().flatten();
            let orphans = find_orphan_managed_snippets(
                &paths,
                &prev_config.managed_profile_ids,
                &snapshot_id,
            )?;
            let backup = rollback_snapshot_with_extra_removals(&paths, &snapshot_id, &orphans)?;
            let _ = save_snapshot_config(&paths, &backup.id, &prev_config);

            let mut next = current_store;
            // Keep persisted state.json aligned with the restored native config files.
            if let Some(restored_cfg) = saved_target_config {
                next.config = restored_cfg;
            } else {
                let ssh_content = fs::read_to_string(&paths.ssh_config_path).ok();
                let git_content = fs::read_to_string(&paths.gitconfig_path).ok();
                let discovery = discover_environment(
                    ssh_content.as_deref(),
                    git_content.as_deref(),
                    &paths.home_dir,
                    0,
                );
                if let Some(recovered) = discovery.recovered_config {
                    next.config = recovered;
                } else {
                    next.config.profiles.clear();
                    next.config.ssh_hosts.clear();
                    next.config.custom_rules.clear();
                    next.config.managed_profile_ids.clear();
                    next.config.disabled_rule_conditions.clear();
                    next.config.rule_order.clear();
                    next.config.default_profile_id = None;
                }
            }
            prune_stale_last_tests(&mut next.last_tests, &next.config);
            save_store(&paths, &next)?;
            Ok((next, backup))
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;

    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    update_tray_menu(&app, &state);
    Ok(backup)
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> AppResult<AppSettings> {
    let _write_guard = state.write_lock.lock().await;
    let paths = state.paths.clone();
    let mut next_store = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        store.clone()
    };
    next_store.settings = settings.clone();
    let to_save = next_store.clone();
    tokio::task::spawn_blocking(move || save_store(&paths, &to_save))
        .await
        .map_err(|e| AppError::Other(e.to_string()))??;

    {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        *store = next_store;
    }
    update_tray_menu(&app, &state);
    Ok(settings)
}

#[tauri::command]
pub fn quit_app(app: AppHandle, state: State<'_, AppState>) {
    state.should_exit.store(true, Ordering::SeqCst);
    app.exit(0);
}

#[tauri::command]
pub fn is_updater_configured(app: AppHandle) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|v| v.get("pubkey"))
        .and_then(|v| v.as_str())
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
}

#[tauri::command]
pub fn set_update_restart_pending(state: State<'_, AppState>, pending: bool) {
    state.should_exit.store(pending, Ordering::SeqCst);
    if pending {
        state.clear_keep_alive_on_close();
    }
}

// ── Phase 2 Commands: Repo Scanner, Batch Actions & Smart Clone ────────────

#[tauri::command]
pub async fn scan_repos(
    state: State<'_, AppState>,
    roots: Option<Vec<String>>,
    max_depth: Option<u32>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<ScanReposResult> {
    let (tool_paths, cfg, scan_roots, depth) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let r = roots.unwrap_or_else(|| store.settings.scan_roots.clone());
        let d = max_depth.unwrap_or(store.settings.scan_max_depth);
        let c = draft_config.unwrap_or_else(|| store.config.clone());
        (store.settings.tool_paths.clone(), c, r, d)
    };
    let paths = state.paths.clone();
    let (_, external_rules) = read_external_context(&paths);
    scanner::scan_repositories(&paths, &tool_paths, &cfg, &external_rules, &scan_roots, depth).await
}

#[tauri::command]
pub fn preview_repo_rewrite(
    state: State<'_, AppState>,
    repo_paths: Vec<String>,
    remote_name: String,
    profile_id: String,
    endpoint_id: Option<String>,
    preferred_alias: Option<String>,
    prefer_ssh_scheme: Option<bool>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<RewriteUrlPreview>> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    let cfg = draft_config.as_ref().unwrap_or(&store.config);
    let profile = cfg
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .ok_or_else(|| AppError::NotFound(format!("Profile {profile_id}")))?;
    let ep = endpoint_id
        .as_deref()
        .and_then(|eid| profile.endpoints.iter().find(|e| e.id == eid))
        .or_else(|| profile.endpoints.first())
        .ok_or_else(|| AppError::Validation("Target profile has no SSH endpoint".to_string()))?;

    Ok(scanner::preview_rewrite_remotes(
        &repo_paths,
        &remote_name,
        ep,
        preferred_alias.as_deref(),
        prefer_ssh_scheme.unwrap_or(false),
        &store.settings.tool_paths,
    ))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn switch_repos_account(
    state: State<'_, AppState>,
    repo_paths: Vec<String>,
    mode: RepoSwitchMode,
    remote_name: Option<String>,
    profile_id: String,
    endpoint_id: Option<String>,
    preferred_alias: Option<String>,
    prefer_ssh_scheme: Option<bool>,
    write_ssh_command: Option<bool>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<BatchRepoActionResult> {
    let _write_guard = state.write_lock.lock().await;
    let (profile, ep, tool_paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        let cfg = draft_config.as_ref().unwrap_or(&store.config);
        let profile = cfg
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("Profile {profile_id}")))?;
        let ep = endpoint_id
            .as_deref()
            .and_then(|eid| profile.endpoints.iter().find(|e| e.id == eid))
            .or_else(|| profile.endpoints.first())
            .cloned();
        (profile, ep, store.settings.tool_paths.clone())
    };

    tokio::task::spawn_blocking(move || {
        scanner::apply_repo_switch_batch(
            &repo_paths,
            mode,
            remote_name.as_deref().unwrap_or("origin"),
            &profile,
            ep.as_ref(),
            preferred_alias.as_deref(),
            prefer_ssh_scheme.unwrap_or(false),
            write_ssh_command.unwrap_or(false),
            &tool_paths,
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))
}

#[tauri::command]
pub async fn clear_repos_local_override(
    state: State<'_, AppState>,
    repo_paths: Vec<String>,
    clear_ssh_command: Option<bool>,
) -> AppResult<BatchRepoActionResult> {
    let _write_guard = state.write_lock.lock().await;
    let tool_paths = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        store.settings.tool_paths.clone()
    };
    tokio::task::spawn_blocking(move || {
        scanner::clear_local_override_batch(
            &repo_paths,
            clear_ssh_command.unwrap_or(true),
            &tool_paths,
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))
}

#[tauri::command]
pub async fn open_repo_external(
    state: State<'_, AppState>,
    repo_path: String,
    target: OpenTargetApp,
) -> AppResult<()> {
    let home_dir = state.paths.home_dir.clone();
    let preferred_terminal = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        store.settings.preferred_terminal.clone()
    };
    tokio::task::spawn_blocking(move || {
        scanner::open_repo_in_app(
            &repo_path,
            target,
            &home_dir,
            preferred_terminal.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub fn preview_smart_clone(
    state: State<'_, AppState>,
    raw_url: String,
    profile_id: Option<String>,
    endpoint_id: Option<String>,
    preferred_alias: Option<String>,
    prefer_ssh_scheme: Option<bool>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<CloneUrlPreview> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    let cfg = draft_config.as_ref().unwrap_or(&store.config);
    Ok(scanner::preview_clone_url(
        &raw_url,
        cfg,
        profile_id.as_deref(),
        endpoint_id.as_deref(),
        preferred_alias.as_deref(),
        prefer_ssh_scheme.unwrap_or(false),
    ))
}

#[tauri::command]
pub async fn run_smart_clone(
    app: AppHandle,
    state: State<'_, AppState>,
    request: SmartCloneRequest,
) -> AppResult<SmartCloneResult> {
    let (tool_paths, cfg) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.settings.tool_paths.clone(), store.config.clone())
    };
    let paths = state.paths.clone();
    let (_, external_rules) = read_external_context(&paths);
    scanner::execute_smart_clone(&app, &paths, &tool_paths, &cfg, &external_rules, request).await
}

#[tauri::command]
pub async fn inspect_local_dir_for_publish(
    state: State<'_, AppState>,
    dir_path: String,
) -> AppResult<LocalDirStatus> {
    let (tool_paths, paths) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        (store.settings.tool_paths.clone(), state.paths.clone())
    };
    Ok(scanner::inspect_local_dir(&paths, &tool_paths, &dir_path).await)
}

#[tauri::command]
pub async fn run_publish_repo(
    app: AppHandle,
    state: State<'_, AppState>,
    request: PublishRepoRequest,
) -> AppResult<PublishRepoResult> {
    let (tool_paths, cfg) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        (store.settings.tool_paths.clone(), store.config.clone())
    };
    let paths = state.paths.clone();
    let (_, external_rules) = read_external_context(&paths);
    scanner::execute_publish_repo(&app, &paths, &tool_paths, &cfg, &external_rules, request).await
}

// ── Phase 3 Commands: JSON Rule Pack Import / Export (Zero Private Keys) ───

#[tauri::command]
pub fn export_rule_pack_json(
    state: State<'_, AppState>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<String> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    let cfg = draft_config.as_ref().unwrap_or(&store.config);
    let pack = build_rule_pack(cfg, &state.paths.home_dir, env!("CARGO_PKG_VERSION"));
    let json = serde_json::to_string_pretty(&pack)?;
    reject_if_contains_private_key(&json)?;
    Ok(json)
}

fn resolve_canonical_with_tail(path: &Path) -> AppResult<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !existing.exists() {
        if fs::symlink_metadata(&existing).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(AppError::Validation(
                "Refusing to traverse a dangling symlink path".to_string(),
            ));
        }
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        let Some(parent) = existing.parent() else {
            break;
        };
        existing = parent.to_path_buf();
    }
    let base = if existing.exists() {
        fs::canonicalize(&existing)?
    } else {
        existing
    };
    let mut out = base;
    for part in tail.into_iter().rev() {
        out.push(part);
    }
    Ok(out)
}

fn path_is_same_or_inside(candidate: &Path, root: &Path) -> bool {
    let cand_comps: Vec<_> = candidate.components().collect();
    let root_comps: Vec<_> = root.components().collect();
    if root_comps.is_empty() || cand_comps.len() < root_comps.len() {
        return false;
    }
    root_comps.iter().zip(cand_comps.iter()).all(|(r, c)| {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            r.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&c.as_os_str().to_string_lossy())
        } else {
            r == c
        }
    })
}

fn resolve_blocked_root(path: &Path) -> PathBuf {
    resolve_canonical_with_tail(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn validate_rule_pack_save_path(paths: &PathContext, raw_path: &str) -> AppResult<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || contains_control_chars(trimmed) {
        return Err(AppError::Validation("Target path is empty or invalid".to_string()));
    }
    let raw_pb = PathBuf::from(trimmed);
    let path = if raw_pb.is_absolute() {
        raw_pb
    } else {
        std::env::current_dir()?.join(raw_pb)
    };
    if path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(AppError::Validation(
            "Target path cannot contain parent directory segments ('..')".to_string(),
        ));
    }
    let has_json_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    if !has_json_ext || path.file_name().is_none() {
        return Err(AppError::Validation(
            "Rule pack export file must have a .json filename".to_string(),
        ));
    }
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() || meta.is_dir() {
            return Err(AppError::Validation(
                "Refusing to overwrite a symlink or directory with a rule pack export".to_string(),
            ));
        }
    }
    let resolved = resolve_canonical_with_tail(&path)?;
    let blocked_gitconfig = resolve_blocked_root(&paths.gitconfig_path);
    let blocked_ssh = resolve_blocked_root(&paths.ssh_dir);
    let blocked_gitconfig_d = resolve_blocked_root(&paths.gitconfig_d_dir);
    let blocked_app_data = resolve_blocked_root(&paths.app_data_dir);

    if path_is_same_or_inside(&resolved, &blocked_gitconfig)
        || path_is_same_or_inside(&resolved, &blocked_ssh)
        || path_is_same_or_inside(&resolved, &blocked_gitconfig_d)
        || path_is_same_or_inside(&resolved, &blocked_app_data)
    {
        return Err(AppError::Validation(
            "Refusing to export rule pack into ~/.ssh, ~/.gitconfig, ~/.gitconfig.d, or app data directory"
                .to_string(),
        ));
    }
    Ok(resolved)
}

pub(crate) fn validate_rule_pack_read_path(paths: &PathContext, raw_path: &str) -> AppResult<PathBuf> {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() || contains_control_chars(trimmed) {
        return Err(AppError::Validation("File path is empty or invalid".to_string()));
    }
    let p = PathBuf::from(trimmed);
    let meta = fs::symlink_metadata(&p)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(AppError::Validation(
            "Rule pack import path must be a regular non-symlink file".to_string(),
        ));
    }
    if meta.len() > 2 * 1024 * 1024 {
        return Err(AppError::Validation(
            "Rule pack file exceeds 2 MB limit".to_string(),
        ));
    }
    let resolved = fs::canonicalize(&p)?;
    let blocked_ssh = resolve_blocked_root(&paths.ssh_dir);
    let blocked_app_data = resolve_blocked_root(&paths.app_data_dir);
    if path_is_same_or_inside(&resolved, &blocked_ssh)
        || path_is_same_or_inside(&resolved, &blocked_app_data)
    {
        return Err(AppError::Validation(
            "Refusing to read rule pack from ~/.ssh or app data directory".to_string(),
        ));
    }
    Ok(resolved)
}

#[tauri::command]
pub fn save_rule_pack_file(
    state: State<'_, AppState>,
    target_path: String,
    draft_config: Option<ManagedConfig>,
) -> AppResult<String> {
    let validated = validate_rule_pack_save_path(&state.paths, &target_path)?;
    let json = export_rule_pack_json(state, draft_config)?;
    atomic_write(&validated, &json, false)?;
    Ok(validated.to_string_lossy().to_string())
}

#[tauri::command]
pub fn preview_rule_pack_import(
    state: State<'_, AppState>,
    raw_json: Option<String>,
    file_path: Option<String>,
    mode: RulePackImportMode,
    draft_config: Option<ManagedConfig>,
) -> AppResult<RulePackImportPlan> {
    // Enforce read-only mode BEFORE touching or reading any user-supplied file path
    let current = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if store.config.protection_mode == ProtectionMode::ReadOnly {
            return Err(AppError::ReadOnlyMode);
        }
        draft_config.unwrap_or_else(|| store.config.clone())
    };

    let content = match (raw_json, file_path) {
        (Some(txt), _) if !txt.trim().is_empty() => txt,
        (_, Some(fp)) if !fp.trim().is_empty() => {
            let validated = validate_rule_pack_read_path(&state.paths, &fp)?;
            fs::read_to_string(&validated)?
        }
        _ => {
            return Err(AppError::Validation(
                "Provide either rule pack JSON text or a file path".to_string(),
            ))
        }
    };

    prepare_rule_pack_import(&current, &content, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MatchScope, PlatformKind, Profile, RouteStrategy, ScopeKind, SshEndpoint};
    use tempfile::TempDir;

    #[test]
    fn full_non_destructive_apply_and_hash_conflict_flow() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));

        // Seed existing non-Git SSH host + git LFS config
        atomic_write(
            &ctx.ssh_config_path,
            "Host prod-bastion\n    HostName 10.9.8.7\n    User root\n",
            true,
        )
        .unwrap();
        atomic_write(
            &ctx.gitconfig_path,
            "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n[user]\n\tname = Old Global\n\temail = old@example.com\n",
            false,
        )
        .unwrap();

        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![Profile {
                id: "work".to_string(),
                name: "Company GitLab".to_string(),
                color: "#10b981".to_string(),
                git_user_name: "Bob".to_string(),
                git_user_email: "bob@corp.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![SshEndpoint {
                    id: "ep-work".to_string(),
                    key_id: "id_ed25519_work".to_string(),
                    key_path: "~/.ssh/id_ed25519_work".to_string(),
                    platform: PlatformKind::Gitlab,
                    hostname: "git.corp.com".to_string(),
                    port: 2000,
                    user: "git".to_string(),
                    aliases: vec!["gitlab-corp".to_string()],
                    is_default_host: true,
                    identities_only: true,
                    use_keychain: false,
                    add_keys_to_agent: true,
                    proxy_jump: None,
                    proxy_command: None,
                    custom_key_settings_url: None,
                }],
                scopes: vec![MatchScope {
                    id: "sc-1".to_string(),
                    endpoint_id: Some("ep-work".to_string()),
                    kind: ScopeKind::AllHost,
                    values: vec![],
                    protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                }],
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            }],
            custom_rules: vec![],
            managed_profile_ids: vec![],
            disabled_rule_conditions: vec![],
            rule_order: vec![],
            ..Default::default()
        };

        let (planned, _rules) = build_apply_plan(&ctx, &cfg, &[], None).unwrap();
        let hashes = compute_hashes_for_planned(&planned);
        assert!(verify_hashes(&hashes, &planned).is_ok());

        // Reject arbitrary unallowlisted path and reject empty hashes when files are changing
        let mut evil_hashes = hashes.clone();
        evil_hashes
            .files
            .insert(ctx.ssh_dir.join("id_ed25519").to_string_lossy().to_string(), String::new());
        assert!(verify_hashes(&evil_hashes, &planned).is_err());
        assert!(verify_hashes(&FileHashes::default(), &planned).is_err());

        // Snapshot and write
        let targets: Vec<_> = planned.iter().map(|p| p.path.clone()).collect();
        let snap = create_snapshot(&ctx, &targets, "initial apply").unwrap();
        for pf in &planned {
            if let Some(ref content) = pf.proposed {
                atomic_write(&pf.path, content, pf.strict_perm).unwrap();
            }
        }

        // Verify original external entries preserved and old global user stripped in strict mode
        let ssh_after = fs::read_to_string(&ctx.ssh_config_path).unwrap();
        assert!(ssh_after.contains("Host prod-bastion"));
        assert!(ssh_after.contains("Host git.corp.com gitlab-corp"));
        assert!(ssh_after.contains("Port 2000"));

        let git_after = fs::read_to_string(&ctx.gitconfig_path).unwrap();
        assert!(git_after.contains("[filter \"lfs\"]"));
        assert!(!git_after.contains("Old Global"));
        assert!(git_after.contains("useConfigOnly = true"));
        assert!(git_after.contains("ssh://git@git.corp.com:2000/**"));

        let work_sub = fs::read_to_string(ctx.gitconfig_d_dir.join("work")).unwrap();
        assert!(work_sub.contains("email = bob@corp.com"));

        // Verify stale hashes are rejected!
        let (planned_after, _) = build_apply_plan(&ctx, &cfg, &[], None).unwrap();
        assert!(verify_hashes(&hashes, &planned_after).is_err());

        // Rollback restores exact original state and removes created sub-file
        rollback_snapshot_with_extra_removals(&ctx, &snap.id, &[]).unwrap();
        assert!(fs::read_to_string(&ctx.gitconfig_path)
            .unwrap()
            .contains("Old Global"));
        assert!(!ctx.gitconfig_d_dir.join("work").exists());
    }

    #[test]
    fn guards_rule_pack_save_and_read_paths() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.ssh_dir).unwrap();
        fs::create_dir_all(&ctx.gitconfig_d_dir).unwrap();
        fs::create_dir_all(&ctx.app_data_dir).unwrap();
        let exports_dir = tmp.path().join("exports");
        fs::create_dir_all(&exports_dir).unwrap();

        let ok_path = exports_dir.join("rules.json");
        assert!(validate_rule_pack_save_path(&ctx, ok_path.to_str().unwrap()).is_ok());

        // Reject non-json extension and sensitive locations
        assert!(validate_rule_pack_save_path(&ctx, exports_dir.join("rules.txt").to_str().unwrap()).is_err());
        assert!(validate_rule_pack_save_path(&ctx, ctx.gitconfig_path.to_str().unwrap()).is_err());
        assert!(validate_rule_pack_save_path(&ctx, ctx.ssh_dir.join("pack.json").to_str().unwrap()).is_err());
        assert!(validate_rule_pack_save_path(&ctx, ctx.gitconfig_d_dir.join("pack.json").to_str().unwrap()).is_err());
        assert!(validate_rule_pack_save_path(&ctx, ctx.app_data_dir.join("pack.json").to_str().unwrap()).is_err());

        // Reject symlink parent escaping into ~/.ssh
        #[cfg(unix)]
        {
            let link_dir = tmp.path().join("link-ssh");
            std::os::unix::fs::symlink(&ctx.ssh_dir, &link_dir).unwrap();
            assert!(validate_rule_pack_save_path(&ctx, link_dir.join("pack.json").to_str().unwrap()).is_err());
        }

        // Read guard refuses ~/.ssh and app_data_dir
        let ssh_json = ctx.ssh_dir.join("pack.json");
        fs::write(&ssh_json, "{}").unwrap();
        assert!(validate_rule_pack_read_path(&ctx, ssh_json.to_str().unwrap()).is_err());
        let app_json = ctx.app_data_dir.join("state.json");
        fs::write(&app_json, "{}").unwrap();
        assert!(validate_rule_pack_read_path(&ctx, app_json.to_str().unwrap()).is_err());
        fs::write(&ok_path, "{}").unwrap();
        assert!(validate_rule_pack_read_path(&ctx, ok_path.to_str().unwrap()).is_ok());
    }

    #[test]
    fn backs_up_corrupt_store_json_on_startup() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        fs::create_dir_all(&ctx.app_data_dir).unwrap();
        fs::write(ctx.store_path(), "{corrupt json").unwrap();

        let state = AppState::new(ctx.clone());
        let backup = state.corrupt_store_backup.expect("expected corrupt backup path");
        assert!(Path::new(&backup).is_file());
        assert_eq!(fs::read_to_string(&backup).unwrap(), "{corrupt json");
    }

    #[test]
    fn redacts_passphrase_in_generate_key_request_debug() {
        let req = GenerateKeyRequest {
            filename: "id_ed25519_test".to_string(),
            algorithm: crate::models::KeyAlgorithm::Ed25519,
            bits: None,
            comment: "alice@example.com".to_string(),
            passphrase: "super-secret-passphrase".to_string(),
            add_to_agent: false,
            use_apple_keychain: false,
            purpose: None,
        };
        let dbg = format!("{req:?}");
        assert!(!dbg.contains("super-secret-passphrase"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[test]
    fn collects_full_deduplicated_snapshot_target_set() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));

        let prev_cfg = ManagedConfig {
            managed_profile_ids: vec!["legacy-id".to_string()],
            profiles: vec![Profile {
                id: "work".to_string(),
                name: "Work".to_string(),
                color: "#10b981".to_string(),
                git_user_name: "Alice".to_string(),
                git_user_email: "alice@corp.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![],
                scopes: vec![],
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            }],
            ..Default::default()
        };

        let mut next_cfg = prev_cfg.clone();
        next_cfg.profiles.push(Profile {
            id: "personal".to_string(),
            name: "Personal".to_string(),
            color: "#3b82f6".to_string(),
            git_user_name: "Alice".to_string(),
            git_user_email: "alice@example.com".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![],
            scopes: vec![],
            sign_commits: false,
            signing_key_path: None,
            notes: None,
        });

        let planned = vec![PlannedFile {
            path: ctx.ssh_config_path.clone(),
            display_path: "~/.ssh/config".to_string(),
            original: None,
            proposed: Some("Host x\n".to_string()),
            strict_perm: true,
        }];

        let targets = collect_full_snapshot_targets(&ctx, &planned, &prev_cfg, &next_cfg);
        assert!(targets.contains(&ctx.ssh_config_path));
        assert!(targets.contains(&ctx.gitconfig_path));
        assert!(targets.contains(&ctx.gitconfig_d_dir.join("legacy-id")));
        assert!(targets.contains(&ctx.gitconfig_d_dir.join("work")));
        assert!(targets.contains(&ctx.gitconfig_d_dir.join("personal")));
        let unique: HashSet<_> = targets.iter().collect();
        assert_eq!(unique.len(), targets.len());
    }

    #[test]
    fn prunes_stale_last_tests_and_compares_tested_at_timestamps() {
        use crate::models::SshHost;

        let make_res = |id: &str, ts: &str| SshTestResult {
            endpoint_id: id.to_string(),
            profile_id: "p1".to_string(),
            target_host: "github.com".to_string(),
            success: true,
            authenticated_user: None,
            exit_code: Some(0),
            latency_ms: 10,
            summary: "ok".to_string(),
            raw_output: String::new(),
            tested_at: ts.to_string(),
            command: "ssh -T github.com".to_string(),
            verbose: false,
        };

        assert!(is_newer_tested_at(
            "2026-12-17T06:15:00.500+00:00",
            "2026-12-17T06:15:00.100Z"
        ));
        assert!(!is_newer_tested_at(
            "2026-12-17T06:14:59Z",
            "2026-12-17T06:15:00Z"
        ));

        let mut cfg = ManagedConfig::default();
        cfg.profiles.push(Profile {
            id: "p1".to_string(),
            name: "P1".to_string(),
            color: "#3b82f6".to_string(),
            git_user_name: "A".to_string(),
            git_user_email: "a@b.c".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![SshEndpoint {
                id: "ep-live".to_string(),
                key_id: String::new(),
                key_path: String::new(),
                platform: PlatformKind::Github,
                hostname: "github.com".to_string(),
                port: 22,
                user: "git".to_string(),
                aliases: vec![],
                is_default_host: true,
                identities_only: true,
                use_keychain: false,
                add_keys_to_agent: false,
                proxy_jump: None,
                proxy_command: None,
                custom_key_settings_url: None,
            }],
            scopes: vec![],
            sign_commits: false,
            signing_key_path: None,
            notes: None,
        });
        cfg.ssh_hosts.push(SshHost {
            id: "h-live".to_string(),
            name: "Live".to_string(),
            alias: "live".to_string(),
            hostname: "1.2.3.4".to_string(),
            port: 22,
            user: "root".to_string(),
            key_id: String::new(),
            key_path: String::new(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: None,
            proxy_jump: None,
            proxy_command: None,
            notes: None,
            enabled: true,
        });

        let mut last_tests = BTreeMap::new();
        last_tests.insert("ep-live".to_string(), make_res("ep-live", "2026-12-17T06:00:00Z"));
        last_tests.insert("ep-deleted".to_string(), make_res("ep-deleted", "2026-12-17T06:00:00Z"));
        last_tests.insert(
            "ssh_host:h-live".to_string(),
            make_res("h-live", "2026-12-17T06:00:00Z"),
        );
        last_tests.insert(
            "ssh_host:h-deleted".to_string(),
            make_res("h-deleted", "2026-12-17T06:00:00Z"),
        );

        prune_stale_last_tests(&mut last_tests, &cfg);
        assert!(last_tests.contains_key("ep-live"));
        assert!(!last_tests.contains_key("ep-deleted"));
        assert!(last_tests.contains_key("ssh_host:h-live"));
        assert!(!last_tests.contains_key("ssh_host:h-deleted"));
    }

    #[test]
    fn key_purposes_and_parent_dir_respect_platform_case_sensitivity() {
        let mut map = BTreeMap::new();
        map.insert("id_ed25519_Work".to_string(), KeyPurpose::Git);
        set_key_purpose_in_map(&mut map, "id_ed25519_work", Some(KeyPurpose::SshHost));

        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            assert_eq!(map.len(), 1);
            assert_eq!(map.get("id_ed25519_work"), Some(&KeyPurpose::SshHost));
            assert!(same_path_dir(
                Path::new("/Users/Alice/.ssh"),
                Path::new("/users/alice/.SSH")
            ));
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            assert_eq!(map.len(), 2);
            assert_eq!(map.get("id_ed25519_Work"), Some(&KeyPurpose::Git));
            assert_eq!(map.get("id_ed25519_work"), Some(&KeyPurpose::SshHost));
            assert!(!same_path_dir(
                Path::new("/home/Alice/.ssh"),
                Path::new("/home/alice/.ssh")
            ));
        }
    }
}
