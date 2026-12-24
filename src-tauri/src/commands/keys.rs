use std::fs;
use std::path::Path;
use tauri::{AppHandle, State};

use super::{
    collect_full_snapshot_targets, same_path_dir, set_key_purpose_in_map, AppState,
};
use crate::core::generator::{build_apply_plan, PathContext};
use crate::core::parser::{contract_tilde, expand_tilde};
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::{atomic_write, save_store};
use crate::infra::cli_runner::{
    build_external_key_references, delete_ssh_key_to_trash, generate_ssh_key, import_ssh_key,
    invalidate_passphrase_cache, read_ssh_public_key, regenerate_ssh_public_key,
    rename_ssh_key_files, same_key_name, scan_ssh_keys, validate_safe_key_filename,
};
use crate::infra::perm_fixer::{fix_key_permission, fix_ssh_dir_permission};
use crate::infra::snapshot::{
    create_snapshot, restore_snapshot_without_backup, save_snapshot_config,
};
use crate::models::{
    GenerateKeyRequest, ImportKeyRequest, ImportKeyResult, KeyPurpose, ManagedConfig,
    PersistedStore, ProtectionMode, RegeneratePublicKeyRequest, RegeneratePublicKeyResult,
    RenameKeyResult, SshKeyMeta,
};
use crate::tray::update_tray_menu;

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

pub(super) fn delete_key_core(
    paths: &PathContext,
    persisted_cfg: &ManagedConfig,
    tool_paths: &crate::models::ToolPaths,
    key_id: &str,
    confirm_filename: &str,
    draft_config: Option<&ManagedConfig>,
) -> AppResult<Vec<SshKeyMeta>> {
    if persisted_cfg.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    // Check references in BOTH persisted and draft config (profiles + SSH hosts) to prevent accidental deletion
    if let Some(draft) = draft_config {
        let mut combined = persisted_cfg.clone();
        combined.profiles.extend(draft.profiles.clone());
        combined.ssh_hosts.extend(draft.ssh_hosts.clone());
        delete_ssh_key_to_trash(paths, &combined, key_id, confirm_filename)?;
    } else {
        delete_ssh_key_to_trash(paths, persisted_cfg, key_id, confirm_filename)?;
    }
    let cfg = draft_config.unwrap_or(persisted_cfg);
    scan_ssh_keys(paths, cfg, tool_paths)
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
    let key_id_for_cleanup = validate_safe_key_filename(&key_id)?;
    let paths_cleanup = state.paths.clone();
    let keys = tokio::task::spawn_blocking(move || {
        delete_key_core(
            &paths,
            &persisted_cfg,
            &tool_paths,
            &key_id,
            &confirm_filename,
            draft_config.as_ref(),
        )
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
        if tokio::task::spawn_blocking(move || save_store(&paths_cleanup, &to_save))
            .await
            .map(|r| r.is_ok())
            .unwrap_or(false)
        {
            if let Ok(mut store) = state.store.lock() {
                *store = next_store;
            }
        }
    }

    Ok(keys)
}

pub(super) fn rename_key_core(
    paths: &PathContext,
    current_store: PersistedStore,
    key_id: &str,
    new_filename: &str,
) -> AppResult<(PersistedStore, RenameKeyResult)> {
    if current_store.config.protection_mode == ProtectionMode::ReadOnly {
        return Err(AppError::ReadOnlyMode);
    }
    let old_name = validate_safe_key_filename(key_id)?;
    let new_name = validate_safe_key_filename(new_filename)?;
    if old_name == new_name {
        return Err(AppError::Validation(
            "New key filename must be different from the current filename".to_string(),
        ));
    }

    // Refuse renaming a key referenced by unmanaged `~/.ssh/config` hosts so we never
    // silently break external SSH configurations SSHift does not edit.
    let ext_refs = build_external_key_references(
        &paths.ssh_config_path,
        &paths.home_dir,
        &paths.ssh_dir,
    );
    let ext_lookup = if cfg!(any(target_os = "macos", target_os = "windows")) {
        old_name.to_lowercase()
    } else {
        old_name.clone()
    };
    if let Some(ext_hosts) = ext_refs.get(&ext_lookup) {
        if !ext_hosts.is_empty() {
            return Err(AppError::KeyInUse(format!(
                "~/.ssh/config unmanaged hosts: {}",
                ext_hosts.join(", ")
            )));
        }
    }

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
        let (planned, _rules) = build_apply_plan(paths, &next_config, &prev_managed, None)?;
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
    rename_ssh_key_files(paths, &old_name, &new_name)?;

    let mut snapshot_id: Option<String> = None;
    if !planned_changes.is_empty() {
        let targets = collect_full_snapshot_targets(
            paths,
            &planned_all,
            &current_store.config,
            &next_config,
        );
        let reason = format!("Rename SSH key {old_name} -> {new_name}");
        match create_snapshot(paths, &targets, &reason) {
            Ok(snap) => {
                let _ = save_snapshot_config(paths, &snap.id, &current_store.config);
                snapshot_id = Some(snap.id);
            }
            Err(err) => {
                let _ = rename_ssh_key_files(paths, &new_name, &old_name);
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
        save_store(paths, &next)?;
        Ok(next)
    })();

    let next = match write_outcome {
        Ok(store) => store,
        Err(err) => {
            let _ = rename_ssh_key_files(paths, &new_name, &old_name);
            if let Some(ref sid) = snapshot_id {
                let _ = restore_snapshot_without_backup(paths, sid);
            }
            return Err(err);
        }
    };

    let keys = scan_ssh_keys(paths, &next.config, &next.settings.tool_paths)?;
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
}

#[tauri::command]
pub async fn rename_key(
    app: AppHandle,
    state: State<'_, AppState>,
    key_id: String,
    new_filename: String,
) -> AppResult<RenameKeyResult> {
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

    let (next_store, result) = tokio::task::spawn_blocking(move || {
        rename_key_core(&paths, current_store, &key_id, &new_filename)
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
