use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, State};
use tokio::task::JoinSet;

use crate::core::diff::{
    build_file_diff, compute_hashes_for_planned, compute_live_hashes, sha256_str, verify_hashes,
};
use crate::core::generator::{
    build_apply_plan, build_rule_pack, compile_rules, prepare_rule_pack_import,
    reject_if_contains_private_key, PathContext,
};
use crate::core::managed_block::{build_segments, split_managed_block};
use crate::core::matcher::{
    attach_ssh_resolved, is_url_input, match_route_with_remotes, read_repo_remote_urls,
};
use crate::core::parser::{
    discover_environment, expand_tilde, extract_host_from_remote_pattern, parse_gitconfig,
    parse_ssh_config, sanitize_profile_id,
};
use crate::core::validator::validate_config;
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::{atomic_write, load_store, save_store};
use crate::infra::cli_runner::{
    delete_ssh_key_to_trash, generate_ssh_key, probe_environment, probe_ssh_identity,
    resolve_ssh_host, scan_ssh_keys, test_ssh_connection, validate_safe_key_filename,
};
use crate::infra::perm_fixer::{fix_key_permission, fix_ssh_dir_permission};
use crate::infra::snapshot::{
    clear_snapshots, create_snapshot, delete_snapshot, diff_snapshot_rollback,
    get_snapshot_storage_info, list_snapshots, load_snapshot_config, rollback_snapshot,
    save_snapshot_config,
};
use crate::models::{
    AppSettings, ApplyResult, BatchRepoActionResult, BootstrapPayload, CloneUrlPreview,
    CloseBehavior, DiffPreview, DiscoveredSshHost, FileChangeKind, FileDiff, FileHashes,
    GenerateKeyRequest, GitIncludeRule, InstalledEditor, IssueSeverity, LocalDirStatus,
    ManagedConfig, OpenTargetApp, PersistedStore, ProtectionMode, Protocol, PublishRepoRequest,
    PublishRepoResult, RawConfigFileView, RepoSwitchMode,
    RewriteUrlPreview, RouteTestResult, RuleKind, RulePackImportMode, RulePackImportPlan,
    ScanReposResult, SmartCloneRequest, SmartCloneResult, SnapshotMeta, SnapshotStorageInfo,
    SshKeyMeta, SshTestResult, StripInstructions,
};
use crate::scanner;
use crate::tray::{detect_system_locale, update_tray_menu};

pub struct AppState {
    pub paths: PathContext,
    pub store: Mutex<PersistedStore>,
    pub should_exit: AtomicBool,
    pub keep_alive_on_close: AtomicBool,
    pub system_locale: String,
}

impl AppState {
    pub fn new(paths: PathContext) -> Self {
        let store = load_store(&paths)
            .ok()
            .flatten()
            .unwrap_or_else(|| PersistedStore {
                version: 1,
                config: ManagedConfig::default(),
                settings: AppSettings::default(),
                last_tests: BTreeMap::new(),
            });
        Self {
            paths,
            store: Mutex::new(store),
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

#[tauri::command]
pub async fn bootstrap(state: State<'_, AppState>) -> AppResult<BootstrapPayload> {
    let paths = state.paths.clone();
    let system_locale = state.system_locale.clone();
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
            },
            recovered_pair,
        ))
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))??;

    if let Some((rec_cfg, rec_onboarded)) = recovered_pair {
        let mut store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        if !store.settings.onboarding_completed && store.config.profiles.is_empty() {
            store.config = rec_cfg;
            store.settings.onboarding_completed = rec_onboarded;
            let _ = save_store(&state.paths, &store);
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
        let health = probe_environment(&paths, &tool_paths);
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
            build_apply_plan(&paths, &draft_config, &managed_profile_ids, strip.as_ref());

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
pub fn apply_changes(
    app: AppHandle,
    state: State<'_, AppState>,
    mut draft_config: ManagedConfig,
    expected_hashes: FileHashes,
    reason: String,
    strip: Option<StripInstructions>,
    complete_onboarding: Option<bool>,
) -> AppResult<ApplyResult> {
    let mut store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;

    // Only allow ReadOnly payload when transitioning into ReadOnly or finishing onboarding.
    let entering_read_only = draft_config.protection_mode == ProtectionMode::ReadOnly;
    if entering_read_only {
        if store.config.protection_mode == ProtectionMode::ReadOnly
            && complete_onboarding != Some(true)
        {
            return Err(AppError::ReadOnlyMode);
        }
        store.config.protection_mode = ProtectionMode::ReadOnly;
        if complete_onboarding == Some(true) {
            store.settings.onboarding_completed = true;
        }
        save_store(&state.paths, &store)?;
        let new_hashes = compute_live_hashes(&tracked_native_paths(&state.paths, &store.config));
        drop(store);
        update_tray_menu(&app, &state);
        return Ok(ApplyResult {
            snapshot_id: None,
            applied_files: Vec::new(),
            new_hashes,
            config: state
                .store
                .lock()
                .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
                .config
                .clone(),
        });
    }

    // Verify external file modification hashes BEFORE touching disk
    if let Err(changed_path) = verify_hashes(&expected_hashes) {
        return Err(AppError::ExternalModification(changed_path));
    }

    // Validate before writing
    let health = probe_environment(&state.paths, &store.settings.tool_paths);
    let keys = scan_ssh_keys(&state.paths, &draft_config, &store.settings.tool_paths)?;
    let (mut external_hosts, _) = read_external_context(&state.paths);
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
        &state.paths,
        &draft_config,
        &store.config.managed_profile_ids,
        strip.as_ref(),
    );

    let issues = validate_config(
        &draft_config,
        &compiled_rules,
        &external_hosts,
        &keys,
        &health,
        &state.paths.home_dir,
    );
    if let Some(err_issue) = issues.iter().find(|i| i.severity == IssueSeverity::Error) {
        return Err(AppError::Validation(err_issue.message_en.clone()));
    }

    let changed_items: Vec<_> = planned
        .iter()
        .filter(|pf| pf.original != pf.proposed)
        .collect();

    let snapshot_id = if !changed_items.is_empty() {
        let targets: Vec<PathBuf> = changed_items.iter().map(|pf| pf.path.clone()).collect();
        let snap = create_snapshot(&state.paths, &targets, &reason)?;
        let _ = save_snapshot_config(&state.paths, &snap.id, &store.config);
        Some(snap.id)
    } else {
        None
    };

    let mut applied_files = Vec::new();
    for pf in changed_items {
        match &pf.proposed {
            Some(content) => {
                atomic_write(&pf.path, content, pf.strict_perm)?;
                applied_files.push(pf.display_path.clone());
            }
            None => {
                if pf.path.exists() {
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

    store.config = draft_config.clone();
    if complete_onboarding == Some(true) {
        store.settings.onboarding_completed = true;
    }
    save_store(&state.paths, &store)?;

    let new_hashes = compute_live_hashes(&tracked_native_paths(&state.paths, &store.config));
    drop(store);
    update_tray_menu(&app, &state);

    Ok(ApplyResult {
        snapshot_id,
        applied_files,
        new_hashes,
        config: draft_config,
    })
}

#[tauri::command]
pub fn enter_read_only_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    complete_onboarding: bool,
) -> AppResult<ManagedConfig> {
    let mut store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    store.config.protection_mode = ProtectionMode::ReadOnly;
    if complete_onboarding {
        store.settings.onboarding_completed = true;
    }
    save_store(&state.paths, &store)?;
    let cfg = store.config.clone();
    drop(store);
    update_tray_menu(&app, &state);
    Ok(cfg)
}

#[tauri::command]
pub fn list_keys(
    state: State<'_, AppState>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<SshKeyMeta>> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    let cfg = draft_config.as_ref().unwrap_or(&store.config);
    scan_ssh_keys(&state.paths, cfg, &store.settings.tool_paths)
}

#[tauri::command]
pub fn generate_key(
    state: State<'_, AppState>,
    request: GenerateKeyRequest,
) -> AppResult<SshKeyMeta> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.settings.onboarding_completed && store.config.protection_mode == ProtectionMode::ReadOnly
    {
        return Err(AppError::ReadOnlyMode);
    }
    generate_ssh_key(&state.paths, &store.config, &store.settings.tool_paths, &request)
}

#[tauri::command]
pub fn fix_key_permissions(state: State<'_, AppState>, key_id: String) -> AppResult<Vec<SshKeyMeta>> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.settings.onboarding_completed && store.config.protection_mode == ProtectionMode::ReadOnly
    {
        return Err(AppError::ReadOnlyMode);
    }
    if key_id == "__ssh_dir__" {
        fix_ssh_dir_permission(&state.paths.ssh_dir)?;
    } else {
        let filename = validate_safe_key_filename(&key_id)?;
        let key_path = state.paths.ssh_dir.join(&filename);
        if !key_path.exists() {
            return Err(AppError::NotFound(format!("~/.ssh/{filename}")));
        }
        fix_key_permission(&state.paths.ssh_dir, &key_path)?;
    }
    scan_ssh_keys(&state.paths, &store.config, &store.settings.tool_paths)
}

#[tauri::command]
pub fn delete_key(
    state: State<'_, AppState>,
    key_id: String,
    confirm_filename: String,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<SshKeyMeta>> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.settings.onboarding_completed && store.config.protection_mode == ProtectionMode::ReadOnly
    {
        return Err(AppError::ReadOnlyMode);
    }
    // Check references in BOTH persisted and draft config to prevent accidental deletion
    if let Some(ref draft) = draft_config {
        let mut combined = store.config.clone();
        combined.profiles.extend(draft.profiles.clone());
        delete_ssh_key_to_trash(&state.paths, &combined, &key_id, &confirm_filename)?;
    } else {
        delete_ssh_key_to_trash(&state.paths, &store.config, &key_id, &confirm_filename)?;
    }
    let cfg = draft_config.as_ref().unwrap_or(&store.config);
    scan_ssh_keys(&state.paths, cfg, &store.settings.tool_paths)
}

#[tauri::command]
pub async fn test_endpoint_ssh(
    state: State<'_, AppState>,
    profile_id: String,
    endpoint_id: String,
    target_host: String,
) -> AppResult<SshTestResult> {
    let tool_paths = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .settings
        .tool_paths
        .clone();
    let cfg_path = state.paths.ssh_config_path.clone();
    let res = test_ssh_connection(&tool_paths, profile_id, endpoint_id.clone(), target_host, Some(&cfg_path)).await;

    if let Ok(mut store) = state.store.lock() {
        store.last_tests.insert(endpoint_id, res.clone());
        let _ = save_store(&state.paths, &store);
    }
    Ok(res)
}

#[tauri::command]
pub async fn test_all_endpoints_ssh(state: State<'_, AppState>) -> AppResult<Vec<SshTestResult>> {
    let (tool_paths, targets) = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        let mut list = Vec::new();
        for p in store.config.profiles.iter().filter(|p| p.enabled) {
            for ep in &p.endpoints {
                let target = if ep.is_default_host {
                    ep.hostname.clone()
                } else {
                    ep.aliases
                        .first()
                        .cloned()
                        .unwrap_or_else(|| ep.hostname.clone())
                };
                if !target.trim().is_empty() {
                    list.push((p.id.clone(), ep.id.clone(), target));
                }
            }
        }
        (store.settings.tool_paths.clone(), list)
    };

    let cfg_path = state.paths.ssh_config_path.clone();
    let mut set = JoinSet::new();
    for (pid, eid, host) in targets {
        let tp = tool_paths.clone();
        let cp = cfg_path.clone();
        set.spawn(async move { test_ssh_connection(&tp, pid, eid, host, Some(&cp)).await });
    }

    let mut results = Vec::new();
    while let Some(joined) = set.join_next().await {
        if let Ok(res) = joined {
            results.push(res);
        }
    }

    if let Ok(mut store) = state.store.lock() {
        for r in &results {
            store.last_tests.insert(r.endpoint_id.clone(), r.clone());
        }
        let _ = save_store(&state.paths, &store);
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
    let tool_paths = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .settings
        .tool_paths
        .clone();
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
            let exists = path.exists();
            let full_content = fs::read_to_string(&path).unwrap_or_default();
            let split = split_managed_block(&full_content);
            let sha256 = if exists {
                sha256_str(&full_content)
            } else {
                String::new()
            };
            views.push(RawConfigFileView {
                id,
                display_path: paths.display_path(&path),
                path: path.to_string_lossy().to_string(),
                exists,
                has_managed_block: split.has_block,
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
                    if entry.metadata().map(|m| m.is_file()).unwrap_or(false) {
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
        let candidates: &[(&str, &str, &[&str], &[(&str, &str)])] = &[
            ("cursor", "Cursor", &["cursor.cmd", "cursor.exe"], &[("local", "Programs/cursor/Cursor.exe")]),
            ("vscode", "VS Code", &["code.cmd", "code.exe"], &[("local", "Programs/Microsoft VS Code/Code.exe"), ("prog", "Microsoft VS Code/Code.exe")]),
            ("notepadpp", "Notepad++", &["notepad++.exe"], &[("prog", "Notepad++/notepad++.exe")]),
            ("sublime", "Sublime Text", &["subl.exe", "sublime_text.exe"], &[("prog", "Sublime Text/sublime_text.exe")]),
            ("idea", "IntelliJ IDEA", &["idea64.exe", "idea.cmd"], &[]),
            ("webstorm", "WebStorm", &["webstorm64.exe", "webstorm.cmd"], &[]),
        ];
        for (id, name, bins, fallbacks) in candidates {
            let mut hit = find_in_path(bins);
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
            Command::new("open").arg("-R").arg(&target).status()?
        } else if let Some(ref app_bundle) = chosen_app {
            Command::new("open").arg("-a").arg(app_bundle).arg(&target).status()?
        } else {
            // `-t` opens extensionless dotfiles (like `.gitconfig` & `config`) in the default text editor
            let s = Command::new("open").arg("-t").arg(&target).status()?;
            if s.success() {
                s
            } else {
                Command::new("open").arg(&target).status()?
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
        if reveal_mode {
            Command::new("explorer")
                .arg(format!("/select,{}", target.display()))
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: "explorer".to_string(),
                    detail: e.to_string(),
                })?;
        } else if let Some(ref exe) = chosen_app {
            Command::new(exe)
                .arg(&target)
                .spawn()
                .map_err(|e| AppError::CommandFailed {
                    cmd: exe.display().to_string(),
                    detail: e.to_string(),
                })?;
        } else {
            Command::new("notepad")
                .arg(&target)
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
            let dir = target.parent().unwrap_or(target.as_path());
            Command::new("xdg-open").arg(dir).spawn().map_err(|e| AppError::CommandFailed {
                cmd: "xdg-open".to_string(),
                detail: e.to_string(),
            })?;
        } else if let Some(ref bin) = chosen_app {
            Command::new(bin).arg(&target).spawn().map_err(|e| AppError::CommandFailed {
                cmd: bin.display().to_string(),
                detail: e.to_string(),
            })?;
        } else {
            Command::new("xdg-open").arg(&target).spawn().map_err(|e| AppError::CommandFailed {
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
pub fn delete_snapshot_item(state: State<'_, AppState>, snapshot_id: String) -> AppResult<()> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    delete_snapshot(&state.paths, &snapshot_id)
}

#[tauri::command]
pub fn clear_all_snapshots(
    state: State<'_, AppState>,
    keep_latest: Option<usize>,
) -> AppResult<usize> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    clear_snapshots(&state.paths, keep_latest.unwrap_or(0))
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

#[tauri::command]
pub fn preview_snapshot_rollback(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<Vec<FileDiff>> {
    diff_snapshot_rollback(&state.paths, &snapshot_id)
}

#[tauri::command]
pub fn apply_snapshot_rollback(
    app: AppHandle,
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<SnapshotMeta> {
    let mut store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }

    let prev_config = store.config.clone();
    let saved_target_config = load_snapshot_config(&state.paths, &snapshot_id).ok().flatten();
    let backup = rollback_snapshot(&state.paths, &snapshot_id)?;
    let _ = save_snapshot_config(&state.paths, &backup.id, &prev_config);

    // Keep persisted state.json aligned with the restored native config files.
    if let Some(restored_cfg) = saved_target_config {
        store.config = restored_cfg;
    } else {
        let ssh_content = fs::read_to_string(&state.paths.ssh_config_path).ok();
        let git_content = fs::read_to_string(&state.paths.gitconfig_path).ok();
        let discovery = discover_environment(
            ssh_content.as_deref(),
            git_content.as_deref(),
            &state.paths.home_dir,
            0,
        );
        if let Some(recovered) = discovery.recovered_config {
            store.config = recovered;
        } else {
            store.config.profiles.clear();
            store.config.custom_rules.clear();
            store.config.managed_profile_ids.clear();
            store.config.disabled_rule_conditions.clear();
            store.config.rule_order.clear();
            store.config.default_profile_id = None;
        }
    }
    save_store(&state.paths, &store)?;
    drop(store);
    update_tray_menu(&app, &state);
    Ok(backup)
}

#[tauri::command]
pub fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: AppSettings,
) -> AppResult<AppSettings> {
    let mut store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    store.settings = settings.clone();
    save_store(&state.paths, &store)?;
    drop(store);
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
pub fn switch_repos_account(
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
        .ok_or_else(|| AppError::NotFound(format!("Profile {profile_id}")))?;
    let ep = endpoint_id
        .as_deref()
        .and_then(|eid| profile.endpoints.iter().find(|e| e.id == eid))
        .or_else(|| profile.endpoints.first());

    Ok(scanner::apply_repo_switch_batch(
        &repo_paths,
        mode,
        remote_name.as_deref().unwrap_or("origin"),
        profile,
        ep,
        preferred_alias.as_deref(),
        prefer_ssh_scheme.unwrap_or(false),
        write_ssh_command.unwrap_or(false),
        &store.settings.tool_paths,
    ))
}

#[tauri::command]
pub fn clear_repos_local_override(
    state: State<'_, AppState>,
    repo_paths: Vec<String>,
    clear_ssh_command: Option<bool>,
) -> AppResult<BatchRepoActionResult> {
    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    Ok(scanner::clear_local_override_batch(
        &repo_paths,
        clear_ssh_command.unwrap_or(true),
        &store.settings.tool_paths,
    ))
}

#[tauri::command]
pub fn open_repo_external(repo_path: String, target: OpenTargetApp) -> AppResult<()> {
    scanner::open_repo_in_app(&repo_path, target)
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

#[tauri::command]
pub fn save_rule_pack_file(
    state: State<'_, AppState>,
    target_path: String,
    draft_config: Option<ManagedConfig>,
) -> AppResult<String> {
    let path = PathBuf::from(target_path.trim());
    if path.as_os_str().is_empty() {
        return Err(AppError::Validation("Target path cannot be empty".to_string()));
    }
    let json = export_rule_pack_json(state, draft_config)?;
    atomic_write(&path, &json, false)?;
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn preview_rule_pack_import(
    state: State<'_, AppState>,
    raw_json: Option<String>,
    file_path: Option<String>,
    mode: RulePackImportMode,
    draft_config: Option<ManagedConfig>,
) -> AppResult<RulePackImportPlan> {
    let content = match (raw_json, file_path) {
        (Some(txt), _) if !txt.trim().is_empty() => txt,
        (_, Some(fp)) if !fp.trim().is_empty() => {
            let p = PathBuf::from(fp.trim());
            let meta = fs::metadata(&p)?;
            if meta.len() > 2 * 1024 * 1024 {
                return Err(AppError::Validation(
                    "Rule pack file exceeds 2 MB limit".to_string(),
                ));
            }
            fs::read_to_string(&p)?
        }
        _ => {
            return Err(AppError::Validation(
                "Provide either rule pack JSON text or a file path".to_string(),
            ))
        }
    };

    let store = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
    if store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    let current = draft_config.as_ref().unwrap_or(&store.config);
    prepare_rule_pack_import(current, &content, mode)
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
        };

        let (planned, _rules) = build_apply_plan(&ctx, &cfg, &[], None);
        let hashes = compute_hashes_for_planned(&planned);
        assert!(verify_hashes(&hashes).is_ok());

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
        assert!(verify_hashes(&hashes).is_err());

        // Rollback restores exact original state and removes created sub-file
        rollback_snapshot(&ctx, &snap.id).unwrap();
        assert!(fs::read_to_string(&ctx.gitconfig_path)
            .unwrap()
            .contains("Old Global"));
        assert!(!ctx.gitconfig_d_dir.join("work").exists());
    }
}
