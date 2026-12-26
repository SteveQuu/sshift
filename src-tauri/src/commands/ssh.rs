use chrono::Utc;
use std::collections::HashSet;
use tauri::{AppHandle, Emitter, State};
use tokio::task::JoinSet;

use super::{is_newer_tested_at, read_external_context, AppState};
use crate::core::generator::compile_rules_with_home;
use crate::core::matcher::{
    attach_ssh_resolved, is_url_input, match_route_with_remotes, read_repo_remote_urls,
};
use crate::core::parser::expand_tilde;
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::save_store;
use crate::infra::cli_runner::{
    open_ssh_host_in_terminal, probe_ssh_identity, remove_known_host_entries, resolve_ssh_host,
    test_ssh_connection, test_ssh_host_connectivity,
};
use crate::models::{
    ManagedConfig, PersistedStore, ProtectionMode, RouteStrategy, RouteTestResult, SshTestResult,
};

pub(super) fn merge_endpoint_test_results(
    store: &PersistedStore,
    results: &[SshTestResult],
) -> Option<PersistedStore> {
    let valid_endpoints: HashSet<&str> = store
        .config
        .profiles
        .iter()
        .flat_map(|p| p.endpoints.iter().map(|e| e.id.as_str()))
        .collect();
    let mut next = store.clone();
    let mut changed = false;
    for r in results {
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
}

pub(super) fn guard_detect_ssh_owner(
    read_only: bool,
    proxy_command: Option<&str>,
) -> AppResult<()> {
    if read_only && proxy_command.is_some_and(|s| !s.trim().is_empty()) {
        return Err(AppError::ReadOnlyMode);
    }
    Ok(())
}

pub(super) fn guard_reset_known_host(read_only: bool) -> AppResult<()> {
    if read_only {
        return Err(AppError::ReadOnlyMode);
    }
    Ok(())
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
    let (alias, tool_paths, read_only) = {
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
        (
            host.alias.clone(),
            store.settings.tool_paths.clone(),
            store.config.protection_mode == ProtectionMode::ReadOnly,
        )
    };
    let cfg_path = state.paths.ssh_config_path.clone();
    let res = test_ssh_host_connectivity(
        &tool_paths,
        host_id.clone(),
        alias,
        Some(&cfg_path),
        read_only,
        verbose,
    )
    .await;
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
pub async fn reset_known_host_key(
    state: State<'_, AppState>,
    hostname: String,
    port: Option<u16>,
    alias: Option<String>,
    offending_host: Option<String>,
) -> AppResult<Vec<String>> {
    let _write_guard = state.write_lock.lock().await;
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
    guard_reset_known_host(read_only)?;
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        remove_known_host_entries(
            &paths,
            &tool_paths,
            &hostname,
            port,
            alias.as_deref(),
            offending_host.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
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
    let next_opt = state
        .store
        .lock()
        .ok()
        .and_then(|s| merge_endpoint_test_results(&s, std::slice::from_ref(&res)));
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
    let next_opt = state
        .store
        .lock()
        .ok()
        .and_then(|s| merge_endpoint_test_results(&s, &results));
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
    guard_detect_ssh_owner(read_only, proxy_command.as_deref())?;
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
pub async fn test_route_match(
    state: State<'_, AppState>,
    input: String,
    draft_config: ManagedConfig,
) -> AppResult<RouteTestResult> {
    let paths = state.paths.clone();
    let tool_paths = state
        .store
        .lock()
        .map_err(|_| AppError::Other("State lock poisoned".to_string()))?
        .settings
        .tool_paths
        .clone();
    tokio::task::spawn_blocking(move || -> AppResult<RouteTestResult> {
        let compiled = compile_rules_with_home(&draft_config, Some(&paths.home_dir));
        let (_, external_rules) = read_external_context(&paths);
        let repo_remotes = if is_url_input(&input) {
            Vec::new()
        } else {
            let expanded = expand_tilde(input.trim(), &paths.home_dir);
            read_repo_remote_urls(&expanded)
        };
        let mut result = match_route_with_remotes(
            &input,
            &draft_config,
            &compiled,
            &external_rules,
            &paths.home_dir,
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
                .and_then(|h| resolve_ssh_host(&tool_paths, h, Some(&paths.ssh_config_path)))
        } else {
            None
        };
        attach_ssh_resolved(&mut result, &draft_config, ssh_resolved);
        Ok(result)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}
