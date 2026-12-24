use tauri::{AppHandle, State};

use super::{read_external_context, AppState};
use crate::error::{AppError, AppResult};
use crate::models::{
    BatchRepoActionResult, CloneUrlPreview, LocalDirStatus, ManagedConfig, OpenTargetApp,
    ProtectionMode, PublishRepoRequest, PublishRepoResult, RepoSwitchMode, RewriteUrlPreview,
    ScanReposResult, SmartCloneRequest, SmartCloneResult,
};
use crate::scanner;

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
    let paths_ctx = paths.clone();
    let (_, external_rules) = tokio::task::spawn_blocking(move || read_external_context(&paths_ctx))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?;
    scanner::scan_repositories(&paths, &tool_paths, &cfg, &external_rules, &scan_roots, depth).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn preview_repo_rewrite(
    state: State<'_, AppState>,
    repo_paths: Vec<String>,
    remote_name: String,
    profile_id: String,
    endpoint_id: Option<String>,
    preferred_alias: Option<String>,
    prefer_ssh_scheme: Option<bool>,
    draft_config: Option<ManagedConfig>,
) -> AppResult<Vec<RewriteUrlPreview>> {
    let (ep, tool_paths) = {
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
            .cloned()
            .ok_or_else(|| AppError::Validation("Target profile has no SSH endpoint".to_string()))?;
        (ep, store.settings.tool_paths.clone())
    };

    tokio::task::spawn_blocking(move || {
        scanner::preview_rewrite_remotes(
            &repo_paths,
            &remote_name,
            &ep,
            preferred_alias.as_deref(),
            prefer_ssh_scheme.unwrap_or(false),
            &tool_paths,
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))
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
    let paths_ctx = paths.clone();
    let (_, external_rules) = tokio::task::spawn_blocking(move || read_external_context(&paths_ctx))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?;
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
    let paths_ctx = paths.clone();
    let (_, external_rules) = tokio::task::spawn_blocking(move || read_external_context(&paths_ctx))
        .await
        .map_err(|e| AppError::Other(e.to_string()))?;
    scanner::execute_publish_repo(&app, &paths, &tool_paths, &cfg, &external_rules, request).await
}
