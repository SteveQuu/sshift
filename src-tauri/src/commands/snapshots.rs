use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::{AppHandle, State};

use super::{prune_stale_last_tests, AppState};
use crate::core::generator::{PathContext, GENERATED_IDENTITY_MARKER};
use crate::core::parser::{discover_environment, parse_gitconfig, sanitize_profile_id};
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::save_store;
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
use crate::infra::cli_runner::spawn_detached;
use crate::infra::snapshot::{
    clear_snapshots, delete_snapshot, diff_snapshot_rollback_with_extra_removals,
    get_snapshot_storage_info, is_valid_snapshot_relative_name, list_snapshots,
    load_snapshot_config, load_snapshot_meta, read_snapshot_blob, restore_snapshot_without_backup,
    rollback_snapshot_with_extra_removals, save_snapshot_config,
};
use crate::models::{
    FileDiff, PersistedStore, ProtectionMode, SnapshotMeta, SnapshotStorageInfo,
};
use crate::tray::update_tray_menu;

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
pub async fn open_snapshots_dir(state: State<'_, AppState>) -> AppResult<()> {
    let dir = state.paths.snapshots_dir();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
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
            let mut cmd = Command::new("xdg-open");
            cmd.arg(&dir);
            spawn_detached(&mut cmd).map_err(|e| AppError::CommandFailed {
                cmd: "xdg-open".to_string(),
                detail: e.to_string(),
            })?;
        }
        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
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
pub async fn preview_snapshot_rollback(
    state: State<'_, AppState>,
    snapshot_id: String,
) -> AppResult<Vec<FileDiff>> {
    let paths = state.paths.clone();
    let managed_ids = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .config
        .managed_profile_ids
        .clone();
    tokio::task::spawn_blocking(move || {
        let orphans = find_orphan_managed_snippets(&paths, &managed_ids, &snapshot_id)?;
        diff_snapshot_rollback_with_extra_removals(&paths, &snapshot_id, &orphans)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

pub(super) fn apply_snapshot_rollback_core(
    paths: &PathContext,
    current_store: PersistedStore,
    snapshot_id: &str,
) -> AppResult<(PersistedStore, SnapshotMeta)> {
    if current_store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }

    let prev_config = current_store.config.clone();
    let saved_target_config = load_snapshot_config(paths, snapshot_id).ok().flatten();
    let orphans =
        find_orphan_managed_snippets(paths, &prev_config.managed_profile_ids, snapshot_id)?;
    let backup = rollback_snapshot_with_extra_removals(paths, snapshot_id, &orphans)?;
    let _ = save_snapshot_config(paths, &backup.id, &prev_config);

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
    if let Err(save_err) = save_store(paths, &next) {
        let revert_note = match restore_snapshot_without_backup(paths, &backup.id) {
            Ok(()) => format!(
                "native config files were automatically reverted from pre-rollback backup {}",
                backup.id
            ),
            Err(rb_err) => format!(
                "automatic revert from pre-rollback backup {} also failed ({rb_err})",
                backup.id
            ),
        };
        return Err(AppError::Other(format!("{save_err}; {revert_note}")));
    }
    Ok((next, backup))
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

    let (next_store, backup) = tokio::task::spawn_blocking(move || {
        apply_snapshot_rollback_core(&paths, current_store, &snapshot_id)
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
