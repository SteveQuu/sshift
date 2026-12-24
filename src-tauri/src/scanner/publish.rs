use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

use super::clone::extract_percent;
use super::scan::inspect_single_repo;
use super::{
    mask_url_credentials, resolve_endpoint_ssh_command, resolve_git_bin, stream_git_stderr,
    tokio_cmd,
};
use crate::core::generator::{compile_rules_with_home, contains_control_chars, PathContext};
use crate::core::parser::{contract_tilde, expand_tilde};
use crate::error::{AppError, AppResult};
use crate::models::{
    CloneProgressEvent, GitIncludeRule, LocalDirStatus, ManagedConfig, PublishRepoRequest,
    PublishRepoResult, ToolPaths,
};

pub(super) fn validate_publish_inputs(remote_url: &str, branch: &str) -> AppResult<()> {
    let url = remote_url.trim();
    if url.is_empty() || url.starts_with('-') || contains_control_chars(url) {
        return Err(AppError::Validation(
            "Remote repository URL is invalid or empty".to_string(),
        ));
    }
    let br = branch.trim();
    if br.is_empty()
        || br.starts_with('-')
        || br.starts_with('/')
        || br.ends_with('/')
        || br.contains("..")
        || br.contains('+')
        || br.contains(':')
        || br.contains(char::is_whitespace)
        || contains_control_chars(br)
    {
        return Err(AppError::Validation(format!("Invalid Git branch name: {br}")));
    }
    Ok(())
}

async fn run_git_step_status(
    git_bin: &str,
    dir: &Path,
    args: &[&str],
) -> AppResult<(Option<i32>, String, String)> {
    let out = tokio_cmd(git_bin)
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env_remove("DISPLAY")
        .env_remove("SSH_ASKPASS")
        .stdin(Stdio::null())
        .output()
        .await
        .map_err(|e| AppError::CommandFailed {
            cmd: git_bin.to_string(),
            detail: mask_url_credentials(&e.to_string()),
        })?;
    Ok((
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        String::from_utf8_lossy(&out.stderr).trim().to_string(),
    ))
}

async fn run_git_step_capture(
    git_bin: &str,
    dir: &Path,
    args: &[&str],
) -> AppResult<(bool, String, String)> {
    let (code, stdout, stderr) = run_git_step_status(git_bin, dir, args).await?;
    Ok((code == Some(0), stdout, stderr))
}

fn emit_publish(app: &AppHandle, line: impl Into<String>, percent: Option<u8>) {
    let raw = line.into();
    let _ = app.emit(
        "publish-progress",
        CloneProgressEvent {
            line: mask_url_credentials(&raw),
            percent,
        },
    );
}

pub async fn inspect_local_dir(
    paths: &PathContext,
    tool_paths: &ToolPaths,
    raw_dir: &str,
) -> LocalDirStatus {
    let expanded = expand_tilde(raw_dir.trim(), &paths.home_dir);
    let display_path = contract_tilde(&expanded, &paths.home_dir);
    let exists = expanded.exists();
    let is_dir = expanded.is_dir();
    if !is_dir {
        return LocalDirStatus {
            path: expanded.to_string_lossy().to_string(),
            display_path,
            exists,
            is_dir,
            is_git_repo: false,
            has_origin: false,
            origin_url: None,
            current_branch: None,
            has_commits: false,
            has_uncommitted_changes: false,
            has_gitignore: false,
            has_heavy_unignored_dir: false,
        };
    }

    let is_git_repo = expanded.join(".git").exists();
    let has_gitignore = expanded.join(".gitignore").is_file();
    const HEAVY_DIRS: &[&str] = &["node_modules", "target", ".venv", "venv", "dist", "build"];
    let has_heavy_unignored_dir =
        !has_gitignore && HEAVY_DIRS.iter().any(|name| expanded.join(name).is_dir());

    if !is_git_repo {
        return LocalDirStatus {
            path: expanded.to_string_lossy().to_string(),
            display_path,
            exists,
            is_dir,
            is_git_repo: false,
            has_origin: false,
            origin_url: None,
            current_branch: None,
            has_commits: false,
            has_uncommitted_changes: false,
            has_gitignore,
            has_heavy_unignored_dir,
        };
    }

    let git_bin = resolve_git_bin(tool_paths);
    let origin_url = run_git_step_capture(
        &git_bin,
        &expanded,
        &["config", "--local", "--get", "--", "remote.origin.url"],
    )
    .await
    .ok()
    .filter(|(ok, out, _)| *ok && !out.is_empty())
    .map(|(_, out, _)| out);
    let current_branch =
        run_git_step_capture(&git_bin, &expanded, &["symbolic-ref", "--short", "HEAD"])
            .await
            .ok()
            .filter(|(ok, out, _)| *ok && !out.is_empty())
            .map(|(_, out, _)| out);
    let has_commits = run_git_step_capture(&git_bin, &expanded, &["rev-parse", "--verify", "HEAD"])
        .await
        .map(|(ok, _, _)| ok)
        .unwrap_or(false);
    let has_uncommitted_changes =
        run_git_step_capture(&git_bin, &expanded, &["status", "--porcelain"])
            .await
            .map(|(ok, out, _)| ok && !out.is_empty())
            .unwrap_or(false);

    LocalDirStatus {
        path: expanded.to_string_lossy().to_string(),
        display_path,
        exists,
        is_dir,
        is_git_repo: true,
        has_origin: origin_url.is_some(),
        origin_url,
        current_branch,
        has_commits,
        has_uncommitted_changes,
        has_gitignore,
        has_heavy_unignored_dir,
    }
}

pub(super) fn validate_existing_repo_publish_preflight(
    bind_only: bool,
    create_commit: bool,
    commit_message: &str,
    branch: &str,
    has_commits_pre: bool,
    has_changes_pre: bool,
    branch_exists: bool,
) -> AppResult<()> {
    let will_commit_pre = !bind_only && (!has_commits_pre || (create_commit && has_changes_pre));
    if !bind_only && has_commits_pre && !branch_exists {
        return Err(AppError::Validation(format!(
            "Local branch '{branch}' does not exist"
        )));
    }
    if will_commit_pre {
        if commit_message.trim().is_empty() {
            return Err(AppError::Validation(
                "Commit message cannot be empty".to_string(),
            ));
        }
        if !has_commits_pre && !has_changes_pre {
            return Err(AppError::Validation(
                "Directory has no files to commit".to_string(),
            ));
        }
    }
    Ok(())
}

pub async fn execute_publish_repo(
    app: &AppHandle,
    paths: &PathContext,
    tool_paths: &ToolPaths,
    config: &ManagedConfig,
    external_rules: &[GitIncludeRule],
    req: PublishRepoRequest,
) -> AppResult<PublishRepoResult> {
    let url = req.remote_url.trim();
    let branch = req.branch.trim();
    validate_publish_inputs(url, branch)?;

    let dir = expand_tilde(req.dir_path.trim(), &paths.home_dir);
    if !dir.is_dir() {
        return Err(AppError::Validation(format!(
            "Selected directory does not exist: {}",
            dir.display()
        )));
    }
    let profile = config
        .profiles
        .iter()
        .find(|p| p.id == req.profile_id)
        .ok_or_else(|| AppError::Validation("Selected account profile not found".to_string()))?;

    let ssh_cmd_override = if req.use_ssh_command {
        Some(resolve_endpoint_ssh_command(
            config,
            Some(&req.profile_id),
            req.endpoint_id.as_deref(),
        )?)
    } else {
        None
    };

    let git_bin = resolve_git_bin(tool_paths);
    let safe_url_display = mask_url_credentials(url);
    let branch_ref = format!("refs/heads/{branch}");

    // Preflight validations BEFORE calling `git init` or mutating `origin`
    let is_existing_repo = dir.join(".git").exists();
    let existing_origin = if is_existing_repo {
        let (ok, out, _) = run_git_step_capture(
            &git_bin,
            &dir,
            &["config", "--local", "--get", "--", "remote.origin.url"],
        )
        .await?;
        let origin = if ok { out } else { String::new() };
        if !origin.is_empty() && origin != url && !req.replace_origin {
            return Err(AppError::Validation(format!(
                "Remote 'origin' is already set to {}. Enable overwrite to replace it.",
                mask_url_credentials(&origin)
            )));
        }
        let has_commits_pre =
            run_git_step_capture(&git_bin, &dir, &["rev-parse", "--verify", "HEAD"])
                .await
                .map(|(ok, _, _)| ok)
                .unwrap_or(false);
        let has_changes_pre = run_git_step_capture(&git_bin, &dir, &["status", "--porcelain"])
            .await
            .map(|(ok, out, _)| ok && !out.is_empty())
            .unwrap_or(false);
        let branch_exists = if !req.bind_only && has_commits_pre {
            run_git_step_capture(
                &git_bin,
                &dir,
                &["rev-parse", "--verify", "--end-of-options", &branch_ref],
            )
            .await?
            .0
        } else {
            true
        };
        validate_existing_repo_publish_preflight(
            req.bind_only,
            req.create_commit,
            &req.commit_message,
            branch,
            has_commits_pre,
            has_changes_pre,
            branch_exists,
        )?;
        origin
    } else {
        if !req.bind_only {
            if req.commit_message.trim().is_empty() {
                return Err(AppError::Validation(
                    "Commit message cannot be empty".to_string(),
                ));
            }
            let has_any_entry = fs::read_dir(&dir)?
                .filter_map(Result::ok)
                .any(|e| e.file_name() != ".git");
            if !has_any_entry {
                return Err(AppError::Validation(
                    "Directory has no files to commit".to_string(),
                ));
            }
        }
        String::new()
    };

    let start = Instant::now();
    let mut initialized = false;
    let mut committed = false;
    let mut pushed = false;
    let mut used_local_identity = false;

    // Step 1: git init if not yet a Git repository
    if !is_existing_repo {
        emit_publish(app, format!("$ git init -b {branch}"), Some(10));
        let (ok, stdout, stderr) = run_git_step_capture(&git_bin, &dir, &["init", "-b", branch]).await?;
        if !ok {
            // Fallback for Git < 2.28 without `-b`
            let (ok2, _, err2) = run_git_step_capture(&git_bin, &dir, &["init"]).await?;
            if !ok2 {
                return Err(AppError::CommandFailed {
                    cmd: "git init".to_string(),
                    detail: mask_url_credentials(if err2.is_empty() { &stderr } else { &err2 }),
                });
            }
            let (ok3, _, err3) =
                run_git_step_capture(&git_bin, &dir, &["symbolic-ref", "HEAD", &branch_ref]).await?;
            if !ok3 {
                return Err(AppError::CommandFailed {
                    cmd: "git symbolic-ref".to_string(),
                    detail: mask_url_credentials(&err3),
                });
            }
        } else if !stdout.is_empty() {
            emit_publish(app, stdout, Some(14));
        }
        initialized = true;
    }

    // Step 2: bind or update `origin` remote BEFORE commit so Git remote URL routing rules fire
    if !existing_origin.is_empty() {
        if existing_origin != url {
            emit_publish(
                app,
                format!("$ git remote set-url origin {safe_url_display}"),
                Some(25),
            );
            let (ok, _, stderr) =
                run_git_step_capture(&git_bin, &dir, &["remote", "set-url", "--", "origin", url])
                    .await?;
            if !ok {
                return Err(AppError::CommandFailed {
                    cmd: "git remote set-url".to_string(),
                    detail: mask_url_credentials(&stderr),
                });
            }
        } else {
            emit_publish(
                app,
                format!("Remote 'origin' already points to {safe_url_display}"),
                Some(25),
            );
        }
    } else {
        emit_publish(
            app,
            format!("$ git remote add origin {safe_url_display}"),
            Some(25),
        );
        let (ok, _, stderr) =
            run_git_step_capture(&git_bin, &dir, &["remote", "add", "--", "origin", url]).await?;
        if !ok {
            return Err(AppError::CommandFailed {
                cmd: "git remote add".to_string(),
                detail: mask_url_credentials(&stderr),
            });
        }
    }

    // Step 3: inspect effective Git identity after `origin` is configured
    let eff_name = run_git_step_capture(&git_bin, &dir, &["config", "--get", "user.name"])
        .await
        .map(|(ok, out, _)| if ok { out } else { String::new() })
        .unwrap_or_default();
    let eff_email = run_git_step_capture(&git_bin, &dir, &["config", "--get", "user.email"])
        .await
        .map(|(ok, out, _)| if ok { out } else { String::new() })
        .unwrap_or_default();

    let expected_name = profile.git_user_name.trim();
    let expected_email = profile.git_user_email.trim();
    let email_matches = !expected_email.is_empty() && eff_email.eq_ignore_ascii_case(expected_email);
    let name_ok = expected_name.is_empty() || !eff_name.is_empty();

    let has_commits = run_git_step_capture(&git_bin, &dir, &["rev-parse", "--verify", "HEAD"])
        .await
        .map(|(ok, _, _)| ok)
        .unwrap_or(false);
    let has_changes = run_git_step_capture(&git_bin, &dir, &["status", "--porcelain"])
        .await
        .map(|(ok, out, _)| ok && !out.is_empty())
        .unwrap_or(false);
    let will_commit = !req.bind_only && (!has_commits || (req.create_commit && has_changes));

    if email_matches && name_ok {
        emit_publish(
            app,
            format!("Identity verified: {eff_name} <{eff_email}>"),
            Some(40),
        );
    } else if req.write_local_identity_if_unmatched {
        if !expected_name.is_empty() {
            let (ok, _, err) = run_git_step_capture(
                &git_bin,
                &dir,
                &["config", "--local", "--", "user.name", expected_name],
            )
            .await?;
            if !ok {
                return Err(AppError::CommandFailed {
                    cmd: "git config user.name".to_string(),
                    detail: mask_url_credentials(&err),
                });
            }
        }
        if !expected_email.is_empty() {
            let (ok, _, err) = run_git_step_capture(
                &git_bin,
                &dir,
                &["config", "--local", "--", "user.email", expected_email],
            )
            .await?;
            if !ok {
                return Err(AppError::CommandFailed {
                    cmd: "git config user.email".to_string(),
                    detail: mask_url_credentials(&err),
                });
            }
        }
        used_local_identity = true;
        emit_publish(
            app,
            format!(
                "No global rule matched; wrote repo-local identity: {expected_name} <{expected_email}>"
            ),
            Some(40),
        );
    } else if will_commit {
        let actual_desc = if eff_email.is_empty() {
            "none (blocked by strict guard)".to_string()
        } else {
            format!("{eff_name} <{eff_email}>")
        };
        return Err(AppError::Validation(format!(
            "Effective Git identity is {actual_desc}, expected {expected_name} <{expected_email}>. Add a matching rule or enable writing repo-local identity as fallback."
        )));
    } else {
        emit_publish(
            app,
            format!(
                "Note: effective Git email is {}, expected {expected_email}",
                if eff_email.is_empty() { "(unset)" } else { &eff_email }
            ),
            Some(40),
        );
    }

    // Step 4 & 5: stage, commit, and push when not bind-only
    if !req.bind_only {
        if will_commit {
            let msg = req.commit_message.trim();
            if msg.is_empty() {
                return Err(AppError::Validation(
                    "Commit message cannot be empty".to_string(),
                ));
            }
            if !has_commits {
                let head_ref = format!("refs/heads/{branch}");
                let (ok, _, err) =
                    run_git_step_capture(&git_bin, &dir, &["symbolic-ref", "HEAD", &head_ref])
                        .await?;
                if !ok {
                    return Err(AppError::CommandFailed {
                        cmd: "git symbolic-ref".to_string(),
                        detail: err,
                    });
                }
            }
            emit_publish(app, "$ git add -A", Some(52));
            let (ok, _, stderr) = run_git_step_capture(&git_bin, &dir, &["add", "-A"]).await?;
            if !ok {
                return Err(AppError::CommandFailed {
                    cmd: "git add".to_string(),
                    detail: stderr,
                });
            }

            let (diff_code, _, diff_err) =
                run_git_step_status(&git_bin, &dir, &["diff", "--cached", "--quiet"]).await?;
            let has_staged = match diff_code {
                Some(0) => false,
                Some(1) => true,
                _ => {
                    return Err(AppError::CommandFailed {
                        cmd: "git diff --cached --quiet".to_string(),
                        detail: mask_url_credentials(&diff_err),
                    });
                }
            };
            if !has_staged {
                if !has_commits {
                    return Err(AppError::Validation(
                        "Directory has no files to commit".to_string(),
                    ));
                }
            } else {
                emit_publish(app, format!("$ git commit -m \"{msg}\""), Some(64));
                let (ok, stdout, stderr) =
                    run_git_step_capture(&git_bin, &dir, &["commit", "-m", msg]).await?;
                if !ok {
                    return Err(AppError::CommandFailed {
                        cmd: "git commit".to_string(),
                        detail: mask_url_credentials(if stderr.is_empty() { &stdout } else { &stderr }),
                    });
                }
                if let Some(first_line) = stdout.lines().next() {
                    emit_publish(app, first_line, Some(70));
                }
                committed = true;
            }
        }

        let (branch_exists, _, _) =
            run_git_step_capture(&git_bin, &dir, &["rev-parse", "--verify", "--end-of-options", &branch_ref])
                .await?;
        if !branch_exists {
            return Err(AppError::Validation(format!(
                "Local branch '{branch}' does not exist"
            )));
        }

        let refspec = format!("refs/heads/{branch}:refs/heads/{branch}");
        let mut push_cmd = tokio_cmd(&git_bin);
        push_cmd.arg("-C").arg(&dir);
        if let Some(ref ssh_cmd) = ssh_cmd_override {
            push_cmd.args(["-c", &format!("core.sshCommand={ssh_cmd}")]);
        }
        push_cmd
            .args(["push", "--progress", "-u", "origin", "--", &refspec])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("SSH_ASKPASS_REQUIRE", "never")
            .env_remove("DISPLAY")
            .env_remove("SSH_ASKPASS")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());

        emit_publish(app, format!("$ git push -u origin {refspec}"), Some(75));

        let mut child = push_cmd.spawn().map_err(|e| AppError::CommandFailed {
            cmd: git_bin.clone(),
            detail: mask_url_credentials(&e.to_string()),
        })?;
        let last_lines = if let Some(stderr) = child.stderr.take() {
            stream_git_stderr(stderr, 20, |segment| {
                let mapped = extract_percent(&segment).map(|p| 75 + (p / 5));
                emit_publish(app, segment, mapped);
            })
            .await
        } else {
            Vec::new()
        };
        let status = child.wait().await?;
        if !status.success() {
            let detail = last_lines
                .iter()
                .rev()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join(" | ");
            let msg = if detail.is_empty() {
                format!("Exited with status {:?}", status.code())
            } else {
                mask_url_credentials(&detail)
            };
            return Err(AppError::CommandFailed {
                cmd: "git push".to_string(),
                detail: msg,
            });
        }
        pushed = true;
    }

    emit_publish(app, "Verifying repository status...", Some(100));
    let compiled = compile_rules_with_home(config, Some(&paths.home_dir));
    let cache = Arc::new(Mutex::new(HashMap::new()));
    let parent_display = dir
        .parent()
        .map(|p| contract_tilde(p, &paths.home_dir))
        .unwrap_or_else(|| contract_tilde(&dir, &paths.home_dir));
    let repo = inspect_single_repo(
        dir.clone(),
        parent_display,
        false,
        paths,
        tool_paths,
        config,
        &compiled,
        external_rules,
        cache,
    )
    .await;

    Ok(PublishRepoResult {
        dir_path: dir.to_string_lossy().to_string(),
        remote_url: url.to_string(),
        branch: branch.to_string(),
        initialized,
        committed,
        pushed,
        used_local_identity,
        duration_ms: start.elapsed().as_millis() as u64,
        repo,
    })
}
