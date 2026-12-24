use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, State};

#[cfg(target_os = "windows")]
use super::windows_launch_path;
use super::{
    collect_full_snapshot_targets, prune_stale_last_tests, read_bootstrap_config,
    read_external_context, tracked_native_paths, AppState,
};
use crate::core::diff::{
    build_file_diff, compute_hashes_for_planned, compute_live_hashes, sha256_str, verify_hashes,
};
use crate::core::generator::{
    build_apply_plan, build_rule_pack, compile_rules_with_home, contains_control_chars,
    contains_private_key_header, prepare_rule_pack_import, reject_if_contains_private_key,
    PathContext,
};
use crate::core::managed_block::{build_segments, split_managed_block};
use crate::core::parser::{discover_environment, sanitize_profile_id};
use crate::core::validator::validate_config;
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::{atomic_write, save_store};
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
use crate::infra::cli_runner::spawn_detached;
use crate::infra::cli_runner::{
    detect_installed_terminals, probe_environment, probe_git_health, scan_ssh_keys,
};
use crate::infra::snapshot::{
    create_snapshot_with_verified_contents, restore_snapshot_without_backup, save_snapshot_config,
};
use crate::models::{
    AppSettings, ApplyResult, BootstrapPayload, DiffPreview, FileChangeKind, FileHashes,
    InstalledEditor, InstalledTerminal, IssueSeverity, ManagedConfig, PersistedStore,
    ProtectionMode, RawConfigFileView, RulePackImportMode, RulePackImportPlan, StripInstructions,
};
use crate::tray::update_tray_menu;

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
        let mut bootstrap_issues = Vec::new();
        let ssh_content = read_bootstrap_config(
            &paths.ssh_config_path,
            &paths.display_path(&paths.ssh_config_path),
            &mut bootstrap_issues,
        );
        let git_content = read_bootstrap_config(
            &paths.gitconfig_path,
            &paths.display_path(&paths.gitconfig_path),
            &mut bootstrap_issues,
        );

        let keys_initial = scan_ssh_keys(&paths, &config, &settings.tool_paths)?;
        let discovery = discover_environment(
            ssh_content.as_deref(),
            git_content.as_deref(),
            &paths.home_dir,
            keys_initial.len(),
        );

        // Scenario D reinstall: recover managed blocks when store has not completed onboarding yet.
        let mut did_recover = false;
        if !settings.onboarding_completed
            && config.profiles.is_empty()
            && config.ssh_hosts.is_empty()
        {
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
        let compiled_rules = compile_rules_with_home(&config, Some(&paths.home_dir));
        let (external_hosts, external_rules) = read_external_context(&paths);
        let mut issues = validate_config(
            &config,
            &compiled_rules,
            &external_hosts,
            &keys,
            &health,
            &paths.home_dir,
        );
        issues.extend(bootstrap_issues);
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

pub(super) fn apply_changes_core(
    paths: &PathContext,
    current_store: PersistedStore,
    mut draft_config: ManagedConfig,
    expected_hashes: FileHashes,
    reason: &str,
    strip: Option<&StripInstructions>,
    complete_onboarding: Option<bool>,
) -> AppResult<(PersistedStore, ApplyResult)> {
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
        save_store(paths, &next)?;
        let new_hashes = compute_live_hashes(&tracked_native_paths(paths, &next.config));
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
    let health = probe_git_health(paths, &current_store.settings.tool_paths);
    let keys = scan_ssh_keys(paths, &draft_config, &current_store.settings.tool_paths)?;
    let (mut external_hosts, _) = read_external_context(paths);
    if let Some(s) = strip {
        if !s.ssh_config_ranges.is_empty() {
            external_hosts.retain(|eh| {
                !s.ssh_config_ranges
                    .iter()
                    .any(|r| eh.line_range.start >= r.start && eh.line_range.end <= r.end)
            });
        }
    }

    let (planned, compiled_rules) = build_apply_plan(
        paths,
        &draft_config,
        &current_store.config.managed_profile_ids,
        strip,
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
            paths,
            &planned,
            &current_store.config,
            &draft_config,
        );
        let verified_originals: HashMap<PathBuf, Option<String>> = planned
            .iter()
            .map(|pf| (pf.path.clone(), pf.original.clone()))
            .collect();
        let snap = create_snapshot_with_verified_contents(
            paths,
            &targets,
            &verified_originals,
            reason,
        )?;
        let _ = save_snapshot_config(paths, &snap.id, &current_store.config);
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
        save_store(paths, &next)?;
        Ok((next, applied_files))
    })();

    let (next, applied_files) = match write_outcome {
        Ok(pair) => pair,
        Err(err) => {
            if let Some(ref sid) = snapshot_id {
                let rollback_note = match restore_snapshot_without_backup(paths, sid) {
                    Ok(()) => {
                        format!("changes were automatically rolled back from snapshot {sid}")
                    }
                    Err(rb_err) => format!(
                        "automatic rollback from snapshot {sid} also encountered an error ({rb_err})"
                    ),
                };
                return Err(AppError::Other(format!("{err}; {rollback_note}")));
            }
            return Err(err);
        }
    };

    let new_hashes = compute_live_hashes(&tracked_native_paths(paths, &next.config));
    Ok((
        next,
        ApplyResult {
            snapshot_id,
            applied_files,
            new_hashes,
            config: draft_config,
        },
    ))
}

#[tauri::command]
pub async fn apply_changes(
    app: AppHandle,
    state: State<'_, AppState>,
    draft_config: ManagedConfig,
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

    let (next_store, result) = tokio::task::spawn_blocking(move || {
        apply_changes_core(
            &paths,
            current_store,
            draft_config,
            expected_hashes,
            &reason,
            strip.as_ref(),
            complete_onboarding,
        )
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
pub async fn get_raw_config_files(state: State<'_, AppState>) -> AppResult<Vec<RawConfigFileView>> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || -> AppResult<Vec<RawConfigFileView>> {
        let mut views = Vec::new();

        let push_view = |id: String, path: PathBuf, views: &mut Vec<RawConfigFileView>| {
            let meta_opt = fs::symlink_metadata(&path).ok();
            let is_symlink = meta_opt
                .as_ref()
                .is_some_and(|m| m.file_type().is_symlink());
            let is_regular = meta_opt
                .as_ref()
                .is_some_and(|m| !m.file_type().is_symlink() && m.file_type().is_file());
            let (exists, full_content, has_managed_block, sha256) = if is_symlink {
                (
                    true,
                    "# [Symlink detected — SSHift does not read or overwrite symlinked config files to protect dotfile managers]".to_string(),
                    false,
                    String::new(),
                )
            } else if is_regular {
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
                    Err(e) => (
                        true,
                        format!("# [Unable to read file as UTF-8: {e}]"),
                        false,
                        String::new(),
                    ),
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
        struct WinEditorCandidate {
            id: &'static str,
            name: &'static str,
            exe_bins: &'static [&'static str],
            cmd_bins: &'static [&'static str],
            fallbacks: &'static [(&'static str, &'static str)],
        }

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
        let candidates: &[WinEditorCandidate] = &[
            WinEditorCandidate {
                id: "cursor",
                name: "Cursor",
                exe_bins: &["cursor.exe"],
                cmd_bins: &["cursor.cmd"],
                fallbacks: &[("local", "Programs/cursor/Cursor.exe")],
            },
            WinEditorCandidate {
                id: "vscode",
                name: "VS Code",
                exe_bins: &["Code.exe", "code.exe"],
                cmd_bins: &["code.cmd"],
                fallbacks: &[
                    ("local", "Programs/Microsoft VS Code/Code.exe"),
                    ("prog", "Microsoft VS Code/Code.exe"),
                ],
            },
            WinEditorCandidate {
                id: "notepadpp",
                name: "Notepad++",
                exe_bins: &["notepad++.exe"],
                cmd_bins: &[],
                fallbacks: &[("prog", "Notepad++/notepad++.exe")],
            },
            WinEditorCandidate {
                id: "sublime",
                name: "Sublime Text",
                exe_bins: &["subl.exe", "sublime_text.exe"],
                cmd_bins: &[],
                fallbacks: &[("prog", "Sublime Text/sublime_text.exe")],
            },
            WinEditorCandidate {
                id: "idea",
                name: "IntelliJ IDEA",
                exe_bins: &["idea64.exe"],
                cmd_bins: &["idea.cmd"],
                fallbacks: &[],
            },
            WinEditorCandidate {
                id: "webstorm",
                name: "WebStorm",
                exe_bins: &["webstorm64.exe"],
                cmd_bins: &["webstorm.cmd"],
                fallbacks: &[],
            },
        ];
        for cand in candidates {
            let mut hit = find_in_path(cand.exe_bins);
            if hit.is_none() {
                for (kind, rel) in cand.fallbacks {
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
                hit = find_in_path(cand.cmd_bins);
            }
            if let Some(target) = hit {
                found.push(DetectedEditor {
                    id: cand.id,
                    name: cand.name,
                    target: Some(target),
                });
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
pub async fn open_config_file_external(
    state: State<'_, AppState>,
    path: String,
    reveal: Option<bool>,
    editor_id: Option<String>,
) -> AppResult<()> {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        let target = PathBuf::from(path.trim());
        let target_meta = match fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(AppError::NotFound(path));
            }
            Err(e) => return Err(e.into()),
        };
        if target_meta.file_type().is_symlink() || !target_meta.file_type().is_file() {
            return Err(AppError::Validation(
                "Refusing to open a symlink or non-regular file from Config Viewer".to_string(),
            ));
        }

        // Strict allowlist: only permit non-symlink ~/.ssh/config, ~/.gitconfig, or files inside ~/.gitconfig.d/
        let canon_target = fs::canonicalize(&target)?;
        let matches_exact = |allowed: &PathBuf| -> bool {
            fs::symlink_metadata(allowed)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_file())
                && fs::canonicalize(allowed)
                    .map(|c| c == canon_target)
                    .unwrap_or(false)
        };
        let in_gitconfig_d = fs::symlink_metadata(&paths.gitconfig_d_dir)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_dir())
            && canon_target
                .parent()
                .zip(fs::canonicalize(&paths.gitconfig_d_dir).ok())
                .map(|(tp, gd)| tp == gd)
                .unwrap_or(false)
            && canon_target.is_file();

        if !matches_exact(&paths.ssh_config_path)
            && !matches_exact(&paths.gitconfig_path)
            && !in_gitconfig_d
        {
            return Err(AppError::Validation(
                "Only ~/.ssh/config, ~/.gitconfig, and ~/.gitconfig.d/* can be opened here"
                    .to_string(),
            ));
        }

        let reveal_mode = reveal.unwrap_or(false);
        let chosen_app = editor_id
            .as_deref()
            .filter(|id| !id.is_empty() && *id != "default")
            .and_then(|wanted| {
                detect_installed_editors(&paths.home_dir)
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
                let mut cmd = Command::new("xdg-open");
                cmd.arg(dir);
                spawn_detached(&mut cmd).map_err(|e| AppError::CommandFailed {
                    cmd: "xdg-open".to_string(),
                    detail: e.to_string(),
                })?;
            } else if let Some(ref bin) = chosen_app {
                let mut cmd = Command::new(bin);
                cmd.arg(&canon_target);
                spawn_detached(&mut cmd).map_err(|e| AppError::CommandFailed {
                    cmd: bin.display().to_string(),
                    detail: e.to_string(),
                })?;
            } else {
                let mut cmd = Command::new("xdg-open");
                cmd.arg(&canon_target);
                spawn_detached(&mut cmd).map_err(|e| AppError::CommandFailed {
                    cmd: "xdg-open".to_string(),
                    detail: e.to_string(),
                })?;
            }
        }

        Ok(())
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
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
pub async fn save_rule_pack_file(
    state: State<'_, AppState>,
    target_path: String,
    draft_config: Option<ManagedConfig>,
) -> AppResult<String> {
    let paths = state.paths.clone();
    let cfg = {
        let store = state
            .store
            .lock()
            .map_err(|_| AppError::Other("State lock poisoned".to_string()))?;
        draft_config.unwrap_or_else(|| store.config.clone())
    };
    tokio::task::spawn_blocking(move || -> AppResult<String> {
        let validated = validate_rule_pack_save_path(&paths, &target_path)?;
        let pack = build_rule_pack(&cfg, &paths.home_dir, env!("CARGO_PKG_VERSION"));
        let json = serde_json::to_string_pretty(&pack)?;
        reject_if_contains_private_key(&json)?;
        atomic_write(&validated, &json, false)?;
        Ok(validated.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}

#[tauri::command]
pub async fn preview_rule_pack_import(
    state: State<'_, AppState>,
    raw_json: Option<String>,
    file_path: Option<String>,
    mode: RulePackImportMode,
    draft_config: Option<ManagedConfig>,
) -> AppResult<RulePackImportPlan> {
    // Enforce read-only mode BEFORE touching or reading any user-supplied file path
    let paths = state.paths.clone();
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

    tokio::task::spawn_blocking(move || -> AppResult<RulePackImportPlan> {
        let content = match (raw_json, file_path) {
            (Some(txt), _) if !txt.trim().is_empty() => txt,
            (_, Some(fp)) if !fp.trim().is_empty() => {
                let validated = validate_rule_pack_read_path(&paths, &fp)?;
                fs::read_to_string(&validated)?
            }
            _ => {
                return Err(AppError::Validation(
                    "Provide either rule pack JSON text or a file path".to_string(),
                ))
            }
        };

        prepare_rule_pack_import(&current, &content, mode)
    })
    .await
    .map_err(|e| AppError::Other(e.to_string()))?
}
