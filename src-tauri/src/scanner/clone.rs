use std::collections::HashMap;
use std::fs;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

use super::scan::inspect_single_repo;
use super::{
    mask_url_credentials, parse_git_remote_url, resolve_endpoint_ssh_command, resolve_git_bin,
    rewrite_url_for_endpoint, stream_git_stderr, tokio_cmd,
};
use crate::core::generator::{compile_rules_with_home, contains_control_chars, PathContext};
use crate::core::matcher::wildmatch;
use crate::core::parser::{contract_tilde, expand_tilde};
use crate::error::{AppError, AppResult};
use crate::models::{
    CloneProgressEvent, CloneUrlPreview, GitIncludeRule, ManagedConfig, RuleKind,
    SmartCloneRequest, SmartCloneResult, ToolPaths,
};

/// Preview Smart Clone URL parsing, suggested profile match, and rewritten SSH alias URL.
pub fn preview_clone_url(
    raw_url: &str,
    config: &ManagedConfig,
    profile_id: Option<&str>,
    endpoint_id: Option<&str>,
    preferred_alias: Option<&str>,
    prefer_ssh_scheme: bool,
) -> CloneUrlPreview {
    let trimmed = raw_url.trim();
    let Some(parsed) = parse_git_remote_url(trimmed) else {
        return CloneUrlPreview {
            raw_url: trimmed.to_string(),
            valid: false,
            detected_protocol: "unknown".to_string(),
            original_host: None,
            original_port: None,
            repo_path_slug: None,
            suggested_dir_name: None,
            suggested_profile_id: None,
            rewritten_url: None,
            target_alias_used: None,
        };
    };

    // Suggest best profile via compiled rule hit, fallback to matching endpoint hostname/alias
    let rules = compile_rules_with_home(config, None);
    let suggested_profile_id = rules
        .iter()
        .rev()
        .find(|r| r.enabled && r.kind == RuleKind::RemoteUrl && wildmatch(&r.pattern, trimmed, false))
        .map(|r| r.profile_id.clone())
        .or_else(|| {
            config
                .profiles
                .iter()
                .find(|p| {
                    p.enabled
                        && p.endpoints.iter().any(|e| {
                            e.hostname.eq_ignore_ascii_case(&parsed.host)
                                || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(&parsed.host))
                        })
                })
                .map(|p| p.id.clone())
        })
        .or_else(|| config.profiles.iter().find(|p| p.enabled).map(|p| p.id.clone()));

    let active_pid = profile_id.or(suggested_profile_id.as_deref());
    let active_profile = active_pid.and_then(|id| config.profiles.iter().find(|p| p.id == id));
    let active_ep = active_profile.and_then(|p| {
        endpoint_id
            .and_then(|eid| p.endpoints.iter().find(|e| e.id == eid))
            .or_else(|| {
                p.endpoints.iter().find(|e| {
                    e.hostname.eq_ignore_ascii_case(&parsed.host)
                        || e.aliases.iter().any(|a| a.eq_ignore_ascii_case(&parsed.host))
                })
            })
            .or_else(|| p.endpoints.first())
    });

    let (rewritten_url, target_alias_used) = active_ep
        .and_then(|ep| rewrite_url_for_endpoint(trimmed, ep, preferred_alias, prefer_ssh_scheme))
        .map(|(u, h)| (Some(u), Some(h)))
        .unwrap_or((None, None));

    CloneUrlPreview {
        raw_url: trimmed.to_string(),
        valid: true,
        detected_protocol: parsed.protocol,
        original_host: Some(parsed.host),
        original_port: parsed.port,
        repo_path_slug: Some(parsed.path_slug),
        suggested_dir_name: Some(parsed.repo_dir_name),
        suggested_profile_id,
        rewritten_url,
        target_alias_used,
    }
}

pub(super) fn extract_percent(line: &str) -> Option<u8> {
    let pct_idx = line.find('%')?;
    let before = line[..pct_idx].trim_end();
    let digits: String = before
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse::<u8>().ok().filter(|&v| v <= 100)
}

pub async fn execute_smart_clone(
    app: &AppHandle,
    paths: &PathContext,
    tool_paths: &ToolPaths,
    config: &ManagedConfig,
    external_rules: &[GitIncludeRule],
    req: SmartCloneRequest,
) -> AppResult<SmartCloneResult> {
    let url = req.clone_url.trim();
    if url.is_empty() || url.starts_with('-') || contains_control_chars(url) {
        return Err(AppError::Validation("Clone URL is empty or invalid".to_string()));
    }
    let folder = req.folder_name.trim();
    if folder.is_empty()
        || folder.contains('/')
        || folder.contains('\\')
        || folder == ".."
        || folder == "."
        || contains_control_chars(folder)
    {
        return Err(AppError::Validation(
            "Target folder name must be a single valid directory name".to_string(),
        ));
    }

    let ssh_cmd_override = if req.use_ssh_command {
        Some(resolve_endpoint_ssh_command(
            config,
            req.profile_id.as_deref(),
            req.endpoint_id.as_deref(),
        )?)
    } else {
        None
    };

    let parent_path = expand_tilde(&req.parent_dir, &paths.home_dir);
    if !parent_path.exists() {
        fs::create_dir_all(&parent_path)?;
    }
    let target_path = parent_path.join(folder);
    if target_path.exists() {
        return Err(AppError::Validation(format!(
            "Target directory already exists: {}",
            target_path.display()
        )));
    }

    let git_bin = resolve_git_bin(tool_paths);
    let start = Instant::now();
    let safe_url_display = mask_url_credentials(url);

    let mut cmd = tokio_cmd(&git_bin);
    // Place `-c core.sshCommand=...` BEFORE `clone` so Git does not persist it into `.git/config`.
    if let Some(ref ssh_cmd) = ssh_cmd_override {
        cmd.args(["-c", &format!("core.sshCommand={ssh_cmd}")]);
    }
    cmd.args(["clone", "--progress", "--"])
        .arg(url)
        .arg(&target_path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let _ = app.emit(
        "clone-progress",
        CloneProgressEvent {
            line: format!(
                "$ git clone --progress {safe_url_display} {}",
                target_path.display()
            ),
            percent: Some(0),
        },
    );

    let mut child = cmd.spawn().map_err(|e| AppError::CommandFailed {
        cmd: git_bin.clone(),
        detail: mask_url_credentials(&e.to_string()),
    })?;

    let last_lines = if let Some(stderr) = child.stderr.take() {
        stream_git_stderr(stderr, 15, |segment| {
            let percent = extract_percent(&segment);
            let _ = app.emit(
                "clone-progress",
                CloneProgressEvent {
                    line: segment,
                    percent,
                },
            );
        })
        .await
    } else {
        Vec::new()
    };

    let status = child.wait().await?;
    if !status.success() {
        return Err(AppError::CommandFailed {
            cmd: "git clone".to_string(),
            detail: mask_url_credentials(
                last_lines
                    .last()
                    .map(String::as_str)
                    .unwrap_or(&format!("Exited with status {:?}", status.code())),
            ),
        });
    }

    let _ = app.emit(
        "clone-progress",
        CloneProgressEvent {
            line: "Verifying effective Git identity & SSH route...".to_string(),
            percent: Some(100),
        },
    );

    // Inspect freshly cloned repo to verify effective identity hit!
    let compiled = compile_rules_with_home(config, Some(&paths.home_dir));
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let root_display = contract_tilde(&parent_path, &paths.home_dir);
    let repo = inspect_single_repo(
        target_path.clone(),
        root_display,
        false,
        paths,
        tool_paths,
        config,
        &compiled,
        external_rules,
        cache,
    )
    .await;

    Ok(SmartCloneResult {
        target_path: target_path.to_string_lossy().to_string(),
        clone_url: url.to_string(),
        duration_ms: start.elapsed().as_millis() as u64,
        repo,
    })
}
