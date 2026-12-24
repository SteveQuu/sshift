use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::process::Command;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Mutex, Semaphore};

use super::{
    parse_git_remote_url, resolve_git_bin, rewrite_url_for_endpoint, std_cmd, tokio_cmd,
    validate_remote_name, MAX_CONCURRENT_SCANS, SKIP_DIRS,
};
use crate::core::generator::{
    build_endpoint_ssh_command_for_endpoint, compile_rules_with_home, contains_control_chars,
    normalize_gitdir_path, PathContext,
};
use crate::core::matcher::{matches_gitdir_pattern, order_rules, wildmatch};
use crate::core::parser::{contract_tilde, expand_tilde, sanitize_profile_id};
use crate::error::{AppError, AppResult};
use crate::infra::cli_runner::resolve_ssh_host;
#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
use crate::infra::cli_runner::spawn_detached;
use crate::models::{
    BatchRepoActionItem, BatchRepoActionResult, GitIncludeRule, IdentitySource, ManagedConfig,
    OpenTargetApp, ParentMergeSuggestion, Profile, RepoRemote, RepoSwitchMode, RewriteUrlPreview,
    RuleKind, ScanReposResult, ScannedRepo, ScopeKind, SshEndpoint, SshResolvedConfig, ToolPaths,
};

fn should_skip_dir_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    SKIP_DIRS.contains(&lower.as_str())
}

/// Iteratively walk scan roots up to `max_depth` and return `(repo_path, root_display, is_worktree)` + skipped count.
pub fn discover_git_repos(
    roots: &[String],
    max_depth: u32,
    home_dir: &Path,
) -> (Vec<(PathBuf, String, bool)>, usize) {
    let mut found = Vec::new();
    let mut seen_canon: HashSet<PathBuf> = HashSet::new();
    let mut skipped_dirs = 0usize;
    let clamped_depth = max_depth.clamp(1, 12);

    for raw_root in roots {
        let root_path = expand_tilde(raw_root, home_dir);
        if !root_path.is_dir() {
            continue;
        }
        let root_display = contract_tilde(&root_path, home_dir);
        let mut stack: Vec<(PathBuf, u32)> = vec![(root_path, 0)];

        while let Some((dir, depth)) = stack.pop() {
            let dot_git = dir.join(".git");
            if let Ok(meta) = fs::symlink_metadata(&dot_git) {
                let canon = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
                if seen_canon.insert(canon) {
                    let is_worktree = if meta.is_file() {
                        fs::read_to_string(&dot_git)
                            .ok()
                            .and_then(|txt| {
                                txt.lines()
                                    .find_map(|l| l.trim().strip_prefix("gitdir:"))
                                    .map(|g| g.trim().replace('\\', "/"))
                            })
                            .map(|gitdir| !gitdir.split('/').any(|seg| seg == "modules"))
                            .unwrap_or(true)
                    } else {
                        false
                    };
                    found.push((dir, root_display.clone(), is_worktree));
                }
                // Stop descending once inside a Git repository root
                continue;
            }

            if depth >= clamped_depth {
                continue;
            }

            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };

            for entry in entries.flatten() {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if should_skip_dir_name(&name) {
                    skipped_dirs += 1;
                    continue;
                }
                stack.push((entry.path(), depth + 1));
            }
        }
    }

    found.sort_by(|a, b| a.0.cmp(&b.0));
    (found, skipped_dirs)
}

async fn run_git_capture(git_bin: &str, repo_path: &Path, args: &[&str]) -> Option<String> {
    let out = tokio_cmd(git_bin)
        .arg("-C")
        .arg(repo_path)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

fn parse_show_origin_line(raw: &str) -> (Option<String>, Option<String>) {
    let line = raw.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return (None, None);
    }
    if let Some((origin, val)) = line.split_once('\t') {
        let clean_origin = origin
            .strip_prefix("file:")
            .unwrap_or(origin)
            .trim()
            .to_string();
        let clean_val = val.trim().to_string();
        (
            if clean_origin.is_empty() {
                None
            } else {
                Some(clean_origin)
            },
            if clean_val.is_empty() {
                None
            } else {
                Some(clean_val)
            },
        )
    } else {
        (None, Some(line.to_string()))
    }
}

fn split_posix_shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
            continue;
        }
        if in_double {
            match ch {
                '"' => in_double = false,
                '\\' => {
                    if let Some(&next) = chars.peek() {
                        if matches!(next, '"' | '\\' | '$' | '`' | '\n') {
                            chars.next();
                            if next != '\n' {
                                cur.push(next);
                            }
                        } else {
                            cur.push('\\');
                        }
                    } else {
                        cur.push('\\');
                    }
                }
                _ => cur.push(ch),
            }
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                in_word = true;
            }
            '"' => {
                in_double = true;
                in_word = true;
            }
            '\\' => {
                in_word = true;
                if let Some(next) = chars.next() {
                    if next != '\n' {
                        cur.push(next);
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                cur.push(c);
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    words
}

pub(super) fn extract_identity_from_ssh_command(cmd: &str) -> Option<String> {
    let tokens = split_posix_shell_words(cmd);
    for (i, tok) in tokens.iter().enumerate() {
        if tok == "-i" {
            if let Some(next) = tokens.get(i + 1) {
                if !next.is_empty() {
                    return Some(next.clone());
                }
            }
        } else if let Some(rest) = tok.strip_prefix("-i") {
            if !rest.is_empty() {
                return Some(rest.to_string());
            }
        }
    }
    None
}

fn key_filename_from_path(raw: &str) -> String {
    let cleaned = raw.trim().trim_matches('"').trim_matches('\'');
    cleaned
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(cleaned)
        .to_string()
}

#[allow(clippy::too_many_arguments)]
pub async fn inspect_single_repo(
    repo_path: PathBuf,
    root_dir: String,
    is_worktree: bool,
    paths: &PathContext,
    tool_paths: &ToolPaths,
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
    external_rules: &[GitIncludeRule],
    ssh_cache: Arc<Mutex<HashMap<String, Option<SshResolvedConfig>>>>,
) -> ScannedRepo {
    let git_bin = resolve_git_bin(tool_paths);
    let display_path = contract_tilde(&repo_path, &paths.home_dir);
    let name = repo_path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| display_path.clone());

    // Fetch raw literal remotes from repo config (unexpanded by `url.*.insteadOf`)
    let literal_remotes_raw = run_git_capture(
        &git_bin,
        &repo_path,
        &["config", "--local", "--get-regexp", "^remote\\..*\\.(url|pushurl)$"],
    )
    .await
    .unwrap_or_default();
    let mut remote_map: BTreeMap<String, (Option<String>, Option<String>)> = BTreeMap::new();
    for line in literal_remotes_raw.lines() {
        let Some((key, val)) = line.split_once(' ') else {
            continue;
        };
        let url = val.trim();
        if url.is_empty() {
            continue;
        }
        let Some(after_prefix) = key
            .strip_prefix("remote.")
            .or_else(|| {
                key.get(..7)
                    .filter(|p| p.eq_ignore_ascii_case("remote."))
                    .map(|_| &key[7..])
            })
        else {
            continue;
        };
        let strip_ascii_suffix = |suffix: &str| -> Option<&str> {
            let split = after_prefix.len().checked_sub(suffix.len())?;
            after_prefix
                .get(split..)
                .filter(|tail| tail.eq_ignore_ascii_case(suffix))
                .map(|_| &after_prefix[..split])
        };
        if let Some(rname) = strip_ascii_suffix(".pushurl").filter(|s| !s.is_empty()) {
            remote_map.entry(rname.to_string()).or_default().1 = Some(url.to_string());
        } else if let Some(rname) = strip_ascii_suffix(".url").filter(|s| !s.is_empty()) {
            remote_map.entry(rname.to_string()).or_default().0 = Some(url.to_string());
        }
    }

    // Reserve `git remote -v` solely for effective URLs rewritten via `url.*.insteadOf`
    let remotes_raw = run_git_capture(&git_bin, &repo_path, &["remote", "-v"])
        .await
        .unwrap_or_default();
    let mut eff_fetch_map: BTreeMap<String, String> = BTreeMap::new();
    for line in remotes_raw.lines() {
        let Some((rname, rest)) = line.split_once('\t') else {
            continue;
        };
        let rname = rname.trim().to_string();
        if let Some(url) = rest.strip_suffix(" (fetch)") {
            let clean = url.trim().to_string();
            if !clean.is_empty() {
                eff_fetch_map.entry(rname.clone()).or_insert_with(|| clean.clone());
                remote_map.entry(rname).or_default();
            }
        }
    }

    // Fetch real Git config values & origins (only 2 subprocesses per repo — fast on macOS & Windows!)
    let show_origin_raw = run_git_capture(
        &git_bin,
        &repo_path,
        &["config", "--show-origin", "--get-regexp", "^(user\\.(name|email)|core\\.sshcommand)$"],
    )
    .await
    .unwrap_or_default();
    let local_raw = run_git_capture(
        &git_bin,
        &repo_path,
        &["config", "--local", "--get-regexp", "^(user\\.(name|email)|core\\.sshcommand)$"],
    )
    .await
    .unwrap_or_default();

    let (mut name_origin, mut effective_name): (Option<String>, Option<String>) = (None, None);
    let (mut email_origin, mut effective_email): (Option<String>, Option<String>) = (None, None);
    let mut eff_ssh_command: Option<String> = None;
    for line in show_origin_raw.lines() {
        let (orig, kv_opt) = parse_show_origin_line(line);
        let Some(kv) = kv_opt else { continue };
        let Some((k, v)) = kv.split_once(' ') else { continue };
        let val = v.trim().to_string();
        if val.is_empty() {
            continue;
        }
        match k.to_lowercase().as_str() {
            "user.name" => {
                name_origin = orig;
                effective_name = Some(val);
            }
            "user.email" => {
                email_origin = orig;
                effective_email = Some(val);
            }
            "core.sshcommand" => {
                eff_ssh_command = Some(val);
            }
            _ => {}
        }
    }

    let mut local_name: Option<String> = None;
    let mut local_email: Option<String> = None;
    let mut local_ssh_command: Option<String> = None;
    for line in local_raw.lines() {
        let trimmed = line.trim();
        let Some((k, v)) = trimmed.split_once(' ') else { continue };
        let val = v.trim().to_string();
        if val.is_empty() {
            continue;
        }
        match k.to_lowercase().as_str() {
            "user.name" => local_name = Some(val),
            "user.email" => local_email = Some(val),
            "core.sshcommand" => local_ssh_command = Some(val),
            _ => {}
        }
    }

    let override_ssh_key = eff_ssh_command
        .as_deref()
        .and_then(extract_identity_from_ssh_command);

    // Combine literal repo remote URLs (matching Git `hasconfig:remote.*.url`) with effective rewritten URLs from `git remote -v`.
    let mut remote_entries: Vec<(String, String, Option<String>, String)> = Vec::new();
    for (rname, (fetch_opt, push_opt)) in remote_map {
        let eff_opt = eff_fetch_map.remove(&rname);
        let Some(raw_fetch) = fetch_opt
            .or_else(|| push_opt.clone())
            .or_else(|| eff_opt.clone())
        else {
            continue;
        };
        let push_diff = push_opt.filter(|p| p != &raw_fetch);
        let effective_url = eff_opt.unwrap_or_else(|| raw_fetch.clone());
        remote_entries.push((rname, raw_fetch, push_diff, effective_url));
    }

    // Keep `origin` first for readability
    remote_entries.sort_by(|a, b| match (a.0.as_str(), b.0.as_str()) {
        ("origin", "origin") => std::cmp::Ordering::Equal,
        ("origin", _) => std::cmp::Ordering::Less,
        (_, "origin") => std::cmp::Ordering::Greater,
        _ => a.0.cmp(&b.0),
    });

    // Evaluate ordered rules (external before managed -> managed -> external after managed)
    let all_rules = order_rules(compiled_rules, external_rules);
    let repo_dir_str = repo_path.to_string_lossy().to_string();

    let mut repo_matched_rules: Vec<&GitIncludeRule> = Vec::new();
    for rule in &all_rules {
        let hit = match rule.kind {
            RuleKind::Gitdir => {
                let ci = rule.condition.starts_with("gitdir/i:");
                matches_gitdir_pattern(&rule.pattern, &repo_dir_str, &paths.home_dir, ci)
            }
            RuleKind::RemoteUrl => remote_entries
                .iter()
                .any(|(_, raw_url, _, _)| wildmatch(&rule.pattern, raw_url, false)),
        };
        if hit {
            repo_matched_rules.push(*rule);
        }
    }

    // Inspect each remote with cached `ssh -G`
    let mut remotes = Vec::new();
    let mut resolved_key_ids_set: HashSet<String> = HashSet::new();

    for (rname, raw_url, push_url, effective_url) in &remote_entries {
        let parsed_raw = parse_git_remote_url(raw_url);
        let parsed_eff = parse_git_remote_url(effective_url).or_else(|| parsed_raw.clone());
        let protocol = parsed_raw
            .as_ref()
            .map(|p| p.protocol.clone())
            .unwrap_or_else(|| "other".to_string());
        let ssh_host_token = parsed_eff
            .as_ref()
            .filter(|p| p.protocol == "ssh" || p.protocol == "scp")
            .map(|p| p.host.clone());

        let ssh_cfg = if let Some(ref host_tok) = ssh_host_token {
            let cache_key = host_tok.to_lowercase();
            let cached_opt = {
                let guard = ssh_cache.lock().await;
                guard.get(&cache_key).cloned()
            };
            if let Some(cached) = cached_opt {
                cached
            } else {
                let tp = tool_paths.clone();
                let h = host_tok.clone();
                let cfg_p = paths.ssh_config_path.clone();
                let resolved =
                    tokio::task::spawn_blocking(move || resolve_ssh_host(&tp, &h, Some(&cfg_p)))
                        .await
                        .ok()
                        .flatten();
                let mut guard = ssh_cache.lock().await;
                guard.insert(cache_key, resolved.clone());
                resolved
            }
        } else {
            None
        };

        let resolved_key_path = if ssh_host_token.is_some() {
            override_ssh_key.clone().or_else(|| {
                ssh_cfg.as_ref().and_then(|c| {
                    if c.identities_only {
                        c.identity_files.first().cloned()
                    } else {
                        c.identity_files
                            .iter()
                            .find(|f| expand_tilde(f, &paths.home_dir).is_file())
                            .or_else(|| c.identity_files.first())
                            .cloned()
                    }
                })
            })
        } else {
            None
        };
        let resolved_key_id = resolved_key_path
            .as_deref()
            .map(key_filename_from_path)
            .filter(|s| !s.is_empty());
        if let Some(ref kid) = resolved_key_id {
            resolved_key_ids_set.insert(kid.clone());
        }

        let mut remote_hits: Vec<String> = Vec::new();
        for rule in &all_rules {
            if rule.kind == RuleKind::RemoteUrl
                && wildmatch(&rule.pattern, raw_url, false)
                && !remote_hits.contains(&rule.profile_id)
            {
                remote_hits.push(rule.profile_id.clone());
            }
        }
        let remote_winner = all_rules
            .iter()
            .rev()
            .find(|r| r.kind == RuleKind::RemoteUrl && wildmatch(&r.pattern, raw_url, false))
            .map(|r| r.profile_id.clone());

        remotes.push(RepoRemote {
            name: rname.clone(),
            url: raw_url.clone(),
            push_url: push_url.clone(),
            protocol,
            host: parsed_raw.map(|p| p.host),
            resolved_hostname: ssh_cfg.as_ref().and_then(|c| c.hostname.clone()),
            resolved_port: ssh_cfg.as_ref().and_then(|c| c.port),
            resolved_user: ssh_cfg.as_ref().and_then(|c| c.user.clone()),
            resolved_key_path,
            resolved_key_id,
            identities_only: override_ssh_key.is_some()
                || ssh_cfg.as_ref().map(|c| c.identities_only).unwrap_or(false),
            matched_profile_ids: remote_hits,
            winner_profile_id: remote_winner,
        });
    }

    let winning_rule = repo_matched_rules.last().copied();
    let mut distinct_profiles: Vec<String> = Vec::new();
    for r in &repo_matched_rules {
        if !distinct_profiles.contains(&r.profile_id) {
            distinct_profiles.push(r.profile_id.clone());
        }
    }
    let has_conflict = distinct_profiles.len() > 1;

    // Classify real `identity_source` from `git config --show-origin`
    let gitconfig_norm = paths.gitconfig_path.to_string_lossy().replace('\\', "/");
    let gitconfig_d_norm = paths.gitconfig_d_dir.to_string_lossy().replace('\\', "/");
    let xdg_gitconfig_norm = paths
        .home_dir
        .join(".config")
        .join("git")
        .join("config")
        .to_string_lossy()
        .replace('\\', "/");
    let origin_is_subfile = |orig: &Option<String>| -> bool {
        let Some(ref o) = orig else { return false };
        let norm = o.replace('\\', "/");
        let norm_low = norm.to_ascii_lowercase();
        let d_match = if cfg!(any(target_os = "macos", target_os = "windows")) {
            norm_low.starts_with(&gitconfig_d_norm.to_ascii_lowercase())
        } else {
            norm.starts_with(&gitconfig_d_norm)
        };
        if d_match {
            return true;
        }
        !norm.eq_ignore_ascii_case(&gitconfig_norm)
            && !norm.eq_ignore_ascii_case(&xdg_gitconfig_norm)
            && !norm_low.ends_with("/.gitconfig")
            && !norm_low.ends_with("/.config/git/config")
            && !norm_low.ends_with("/etc/gitconfig")
            && !norm_low.ends_with("/programdata/git/config")
            && !norm_low.ends_with("/.git/config")
    };

    let identity_source = if local_name.is_some() || local_email.is_some() {
        IdentitySource::LocalOverride
    } else if effective_name.is_none() || effective_email.is_none() {
        IdentitySource::Missing
    } else if origin_is_subfile(&email_origin) || origin_is_subfile(&name_origin) {
        IdentitySource::Rule
    } else {
        IdentitySource::Global
    };

    // Match to a managed Profile: when a repo-local override is active, match by the effective
    // local email first so a shadowed global rule does not misattribute the repo or trigger
    // bogus SSH identity mismatch warnings.
    let match_by_email = |em: Option<&str>| -> Option<&Profile> {
        em.and_then(|email| {
            config
                .profiles
                .iter()
                .find(|p| p.git_user_email.eq_ignore_ascii_case(email))
        })
    };
    let match_by_rule_or_origin = || -> Option<&Profile> {
        winning_rule
            .and_then(|wr| config.profiles.iter().find(|p| p.id == wr.profile_id))
            .or_else(|| {
                email_origin.as_deref().and_then(|orig| {
                    let stem = Path::new(orig)
                        .file_name()
                        .map(|n| sanitize_profile_id(&n.to_string_lossy()))?;
                    config
                        .profiles
                        .iter()
                        .find(|p| sanitize_profile_id(&p.id) == stem)
                })
            })
    };
    let matched_profile: Option<&Profile> = if identity_source == IdentitySource::LocalOverride {
        match_by_email(local_email.as_deref().or(effective_email.as_deref()))
            .or_else(match_by_rule_or_origin)
    } else {
        match_by_rule_or_origin().or_else(|| match_by_email(effective_email.as_deref()))
    };

    // Detect SSH key vs Git identity mismatch (classic multi-GitHub trap: git@github.com:bob/repo
    // sets Bob's email via owner_group, while OpenSSH uses Alice's default github.com key!)
    let mut ssh_identity_mismatch = false;
    let mut ssh_mismatch_detail = None;
    if let Some(prof) = matched_profile {
        let expected_keys: HashSet<String> = prof
            .endpoints
            .iter()
            .filter_map(|e| {
                let k = if !e.key_id.trim().is_empty() {
                    e.key_id.trim().to_string()
                } else if !e.key_path.trim().is_empty() {
                    key_filename_from_path(&e.key_path)
                } else {
                    return None;
                };
                Some(k.to_lowercase())
            })
            .collect();

        if !expected_keys.is_empty() {
            if let Some(primary_ssh) = remotes
                .iter()
                .find(|r| r.protocol == "ssh" || r.protocol == "scp")
            {
                if let Some(ref actual_kid) = primary_ssh.resolved_key_id {
                    if !expected_keys.contains(&actual_kid.to_lowercase()) {
                        ssh_identity_mismatch = true;
                        let expected_str = prof
                            .endpoints
                            .first()
                            .map(|e| e.key_id.as_str())
                            .unwrap_or("profile key");
                        ssh_mismatch_detail = Some(format!(
                            "{}: expected {expected_str}, actual SSH key {actual_kid}",
                            primary_ssh.name
                        ));
                    }
                }
            }
        }
    }

    let mut resolved_key_ids: Vec<String> = resolved_key_ids_set.into_iter().collect();
    resolved_key_ids.sort();

    ScannedRepo {
        path: repo_path.to_string_lossy().to_string(),
        display_path,
        name,
        root_dir,
        is_worktree,
        remotes,
        effective_name,
        effective_email,
        name_origin: name_origin.map(|o| contract_tilde(Path::new(&o), &paths.home_dir)),
        email_origin: email_origin.map(|o| contract_tilde(Path::new(&o), &paths.home_dir)),
        local_name,
        local_email,
        local_ssh_command,
        identity_source,
        matched_profile_id: matched_profile.map(|p| p.id.clone()),
        matched_profile_name: matched_profile.map(|p| p.name.clone()),
        matched_profile_color: matched_profile.map(|p| p.color.clone()),
        winning_rule_condition: winning_rule.map(|r| r.condition.clone()),
        resolved_key_ids,
        has_conflict,
        conflict_profile_ids: if has_conflict {
            distinct_profiles
        } else {
            Vec::new()
        },
        ssh_identity_mismatch,
        ssh_mismatch_detail,
    }
}

/// Detect groups of ≥ 2 single-repo `gitdir/i:` rules sharing the same parent directory
/// and same profile (ONLY when no scanned repo under that parent belongs to another profile!).
pub fn compute_merge_suggestions(
    config: &ManagedConfig,
    repos: &[ScannedRepo],
    home_dir: &Path,
) -> Vec<ParentMergeSuggestion> {
    let mut grouped: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();

    for profile in config.profiles.iter().filter(|p| p.enabled) {
        let mut dir_patterns = Vec::new();
        for scope in profile
            .scopes
            .iter()
            .filter(|s| s.enabled && s.kind == ScopeKind::Gitdir)
        {
            for v in &scope.values {
                dir_patterns.push(v.clone());
            }
        }
        for cr in config
            .custom_rules
            .iter()
            .filter(|c| c.enabled && c.profile_id == profile.id && c.kind == RuleKind::Gitdir)
        {
            dir_patterns.push(cr.pattern.clone());
        }

        for raw in dir_patterns {
            let expanded = expand_tilde(&raw, home_dir);
            // Strip trailing slash to get real parent
            let clean_str = expanded
                .to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string();
            let clean_path = PathBuf::from(&clean_str);
            let Some(parent) = clean_path.parent() else {
                continue;
            };
            // Never suggest merging into filesystem root or home dir itself
            if parent.as_os_str().is_empty() || parent == home_dir || parent.parent().is_none() {
                continue;
            }
            let norm_parent = normalize_gitdir_path(&parent.to_string_lossy());
            let entry = grouped
                .entry((norm_parent, profile.id.clone()))
                .or_default();
            let norm_pat = normalize_gitdir_path(&raw);
            if !entry.contains(&norm_pat) {
                entry.push(norm_pat);
            }
        }
    }

    let mut suggestions = Vec::new();
    for ((parent_dir, profile_id), patterns) in grouped {
        if patterns.len() < 2 {
            continue;
        }
        let parent_low = parent_dir.to_lowercase();
        let child_repos: Vec<&ScannedRepo> = repos
            .iter()
            .filter(|r| {
                normalize_gitdir_path(&r.path)
                    .to_lowercase()
                    .starts_with(&parent_low)
            })
            .collect();

        // Safety: do NOT suggest blanket merge if another profile owns any repo in that folder!
        let mixed = child_repos.iter().any(|r| {
            r.matched_profile_id
                .as_deref()
                .is_some_and(|pid| pid != profile_id)
        });
        if mixed {
            continue;
        }

        if let Some(profile) = config.profiles.iter().find(|p| p.id == profile_id) {
            let display_parent = normalize_gitdir_path(&contract_tilde(
                Path::new(parent_dir.trim_end_matches('/')),
                home_dir,
            ));
            suggestions.push(ParentMergeSuggestion {
                parent_dir,
                display_parent_dir: display_parent,
                profile_id: profile.id.clone(),
                profile_name: profile.name.clone(),
                profile_color: profile.color.clone(),
                repo_count: child_repos.len().max(patterns.len()),
                rule_patterns: patterns,
            });
        }
    }

    suggestions
}

pub async fn scan_repositories(
    paths: &PathContext,
    tool_paths: &ToolPaths,
    config: &ManagedConfig,
    external_rules: &[GitIncludeRule],
    roots: &[String],
    max_depth: u32,
) -> AppResult<ScanReposResult> {
    let start = Instant::now();
    let home = paths.home_dir.clone();
    let roots_owned = roots.to_vec();

    let (discovered, skipped_dirs) =
        tokio::task::spawn_blocking(move || discover_git_repos(&roots_owned, max_depth, &home))
            .await
            .map_err(|e| AppError::Other(format!("Repo discovery failed: {e}")))?;

    let compiled_rules = Arc::new(compile_rules_with_home(config, Some(&paths.home_dir)));
    let external_rules_arc = Arc::new(external_rules.to_vec());
    let config_arc = Arc::new(config.clone());
    let paths_arc = Arc::new(paths.clone());
    let tool_paths_arc = Arc::new(tool_paths.clone());
    let ssh_cache = Arc::new(Mutex::new(HashMap::<String, Option<SshResolvedConfig>>::new()));
    let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_SCANS));

    let mut handles = Vec::with_capacity(discovered.len());
    for (repo_path, root_display, is_worktree) in discovered {
        let sem = semaphore.clone();
        let p = paths_arc.clone();
        let tp = tool_paths_arc.clone();
        let cfg = config_arc.clone();
        let cr = compiled_rules.clone();
        let er = external_rules_arc.clone();
        let cache = ssh_cache.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.ok();
            inspect_single_repo(
                repo_path,
                root_display,
                is_worktree,
                &p,
                &tp,
                &cfg,
                &cr,
                &er,
                cache,
            )
            .await
        }));
    }

    let mut repos = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(item) = h.await {
            repos.push(item);
        }
    }
    repos.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.path.cmp(&b.path)));

    let mut profile_repo_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut key_repo_counts: BTreeMap<String, usize> = BTreeMap::new();
    for repo in &repos {
        if let Some(ref pid) = repo.matched_profile_id {
            *profile_repo_counts.entry(pid.clone()).or_insert(0) += 1;
        }
        for kid in &repo.resolved_key_ids {
            *key_repo_counts.entry(kid.clone()).or_insert(0) += 1;
        }
    }

    let merge_suggestions = compute_merge_suggestions(config, &repos, &paths.home_dir);

    Ok(ScanReposResult {
        repos,
        scanned_roots: roots
            .iter()
            .map(|r| contract_tilde(&expand_tilde(r, &paths.home_dir), &paths.home_dir))
            .collect(),
        skipped_dirs,
        duration_ms: start.elapsed().as_millis() as u64,
        merge_suggestions,
        profile_repo_counts,
        key_repo_counts,
    })
}

pub fn preview_rewrite_remotes(
    repo_paths: &[String],
    remote_name: &str,
    ep: &SshEndpoint,
    preferred_alias: Option<&str>,
    prefer_ssh_scheme: bool,
    tool_paths: &ToolPaths,
) -> Vec<RewriteUrlPreview> {
    let git_bin = resolve_git_bin(tool_paths);
    let rname = match validate_remote_name(remote_name) {
        Ok(name) => name,
        Err(reason) => {
            return repo_paths
                .iter()
                .map(|rp| RewriteUrlPreview {
                    repo_path: rp.clone(),
                    repo_name: Path::new(rp)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| rp.clone()),
                    remote_name: remote_name.trim().to_string(),
                    old_url: String::new(),
                    new_url: None,
                    can_rewrite: false,
                    reason: Some(reason.clone()),
                })
                .collect();
        }
    };

    repo_paths
        .iter()
        .map(|rp| {
            let p = Path::new(rp);
            let repo_name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| rp.clone());

            let out = std_cmd(&git_bin)
                .arg("-C")
                .arg(p)
                .args(["config", "--local", "--get", "--", &format!("remote.{rname}.url")])
                .stdin(Stdio::null())
                .output();
            let old_url = match out {
                Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                _ => String::new(),
            };

            if old_url.is_empty() {
                return RewriteUrlPreview {
                    repo_path: rp.clone(),
                    repo_name,
                    remote_name: rname.to_string(),
                    old_url,
                    new_url: None,
                    can_rewrite: false,
                    reason: Some(format!("Remote '{rname}' not found")),
                };
            }

            match rewrite_url_for_endpoint(&old_url, ep, preferred_alias, prefer_ssh_scheme) {
                Some((new_url, _)) => RewriteUrlPreview {
                    repo_path: rp.clone(),
                    repo_name,
                    remote_name: rname.to_string(),
                    old_url,
                    new_url: Some(new_url),
                    can_rewrite: true,
                    reason: None,
                },
                None => RewriteUrlPreview {
                    repo_path: rp.clone(),
                    repo_name,
                    remote_name: rname.to_string(),
                    old_url,
                    new_url: None,
                    can_rewrite: false,
                    reason: Some("Unsupported remote URL format".to_string()),
                },
            }
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub fn apply_repo_switch_batch(
    repo_paths: &[String],
    mode: RepoSwitchMode,
    remote_name: &str,
    profile: &Profile,
    endpoint: Option<&SshEndpoint>,
    preferred_alias: Option<&str>,
    prefer_ssh_scheme: bool,
    write_ssh_command: bool,
    tool_paths: &ToolPaths,
) -> BatchRepoActionResult {
    let git_bin = resolve_git_bin(tool_paths);
    let rname = match validate_remote_name(remote_name) {
        Ok(name) => name,
        Err(detail) => {
            let items: Vec<BatchRepoActionItem> = repo_paths
                .iter()
                .map(|rp| BatchRepoActionItem {
                    repo_path: rp.clone(),
                    success: false,
                    detail: detail.clone(),
                })
                .collect();
            let total = items.len();
            return BatchRepoActionResult {
                total,
                succeeded: 0,
                failed: total,
                items,
            };
        }
    };
    let mut items = Vec::with_capacity(repo_paths.len());

    for rp in repo_paths {
        let p = Path::new(rp);
        if !p.join(".git").exists() {
            items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: false,
                detail: "Not a valid Git repository".to_string(),
            });
            continue;
        }

        let res: Result<String, String> = match mode {
            RepoSwitchMode::RewriteRemote => {
                match (
                    endpoint,
                    std_cmd(&git_bin)
                        .arg("-C")
                        .arg(p)
                        .args(["config", "--local", "--get", "--", &format!("remote.{rname}.url")])
                        .output(),
                ) {
                    (Some(ep), Ok(o)) if o.status.success() => {
                        let old_url = String::from_utf8_lossy(&o.stdout).trim().to_string();
                        if let Some((new_url, _)) =
                            rewrite_url_for_endpoint(&old_url, ep, preferred_alias, prefer_ssh_scheme)
                        {
                            if new_url.starts_with('-') || contains_control_chars(&new_url) {
                                Err("Rewritten remote URL is invalid".to_string())
                            } else {
                                match std_cmd(&git_bin)
                                    .arg("-C")
                                    .arg(p)
                                    .args(["remote", "set-url", "--", rname, &new_url])
                                    .output()
                                {
                                    Ok(set_out) if set_out.status.success() => {
                                        let mut msg = format!("{rname}: {old_url} → {new_url}");
                                        let push_out = std_cmd(&git_bin)
                                            .arg("-C")
                                            .arg(p)
                                            .args([
                                                "config",
                                                "--local",
                                                "--get",
                                                "--",
                                                &format!("remote.{rname}.pushurl"),
                                            ])
                                            .output();
                                        if let Ok(po) = push_out {
                                            if po.status.success() {
                                                let old_push =
                                                    String::from_utf8_lossy(&po.stdout).trim().to_string();
                                                if !old_push.is_empty() && old_push != new_url {
                                                    if let Some((new_push, _)) = rewrite_url_for_endpoint(
                                                        &old_push,
                                                        ep,
                                                        preferred_alias,
                                                        prefer_ssh_scheme,
                                                    ) {
                                                        if !new_push.starts_with('-')
                                                            && !contains_control_chars(&new_push)
                                                        {
                                                            match std_cmd(&git_bin)
                                                                .arg("-C")
                                                                .arg(p)
                                                                .args([
                                                                    "remote",
                                                                    "set-url",
                                                                    "--push",
                                                                    "--",
                                                                    rname,
                                                                    &new_push,
                                                                ])
                                                                .output()
                                                            {
                                                                Ok(ps) if ps.status.success() => {
                                                                    msg.push_str(&format!(
                                                                        " (pushurl → {new_push})"
                                                                    ));
                                                                }
                                                                Ok(ps) => {
                                                                    let err_txt =
                                                                        String::from_utf8_lossy(&ps.stderr)
                                                                            .trim()
                                                                            .to_string();
                                                                    msg.push_str(&format!(
                                                                        " (warning: failed to update pushurl: {err_txt})"
                                                                    ));
                                                                }
                                                                Err(e) => {
                                                                    msg.push_str(&format!(
                                                                        " (warning: failed to update pushurl: {e})"
                                                                    ));
                                                                }
                                                            }
                                                        }
                                                    } else {
                                                        msg.push_str(
                                                            " (warning: distinct pushurl left unchanged)",
                                                        );
                                                    }
                                                }
                                            }
                                        }
                                        Ok(msg)
                                    }
                                    Ok(set_out) => {
                                        Err(String::from_utf8_lossy(&set_out.stderr).trim().to_string())
                                    }
                                    Err(e) => Err(e.to_string()),
                                }
                            }
                        } else {
                            Err(format!("Could not parse remote URL: {old_url}"))
                        }
                    }
                    (None, _) => Err("Target profile has no SSH endpoint".to_string()),
                    _ => Err(format!("Remote '{rname}' not found")),
                }
            }
            RepoSwitchMode::LocalOverride => (|| -> Result<String, String> {
                let uname = profile.git_user_name.trim();
                let uemail = profile.git_user_email.trim();
                if contains_control_chars(uname) || contains_control_chars(uemail) {
                    return Err("Profile Git user name or email contains invalid control characters".to_string());
                }
                let s1 = std_cmd(&git_bin)
                    .arg("-C")
                    .arg(p)
                    .args(["config", "--local", "--", "user.name", uname])
                    .output()
                    .map_err(|e| e.to_string())?;
                if !s1.status.success() {
                    return Err(String::from_utf8_lossy(&s1.stderr).trim().to_string());
                }
                let s2 = std_cmd(&git_bin)
                    .arg("-C")
                    .arg(p)
                    .args(["config", "--local", "--", "user.email", uemail])
                    .output()
                    .map_err(|e| e.to_string())?;
                if !s2.status.success() {
                    return Err(String::from_utf8_lossy(&s2.stderr).trim().to_string());
                }
                if write_ssh_command {
                    if let Some(ep) = endpoint {
                        if !ep.key_path.trim().is_empty() {
                            let cmd = build_endpoint_ssh_command_for_endpoint(ep)
                                .map_err(|e| e.to_string())?;
                            let s3 = std_cmd(&git_bin)
                                .arg("-C")
                                .arg(p)
                                .args(["config", "--local", "--", "core.sshCommand", &cmd])
                                .output()
                                .map_err(|e| e.to_string())?;
                            if !s3.status.success() {
                                return Err(String::from_utf8_lossy(&s3.stderr).trim().to_string());
                            }
                        }
                    }
                }
                Ok(format!("Set local user: {uname} <{uemail}>"))
            })(),
        };

        match res {
            Ok(detail) => items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: true,
                detail,
            }),
            Err(detail) => items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: false,
                detail,
            }),
        }
    }

    let succeeded = items.iter().filter(|i| i.success).count();
    let total = items.len();
    BatchRepoActionResult {
        total,
        succeeded,
        failed: total - succeeded,
        items,
    }
}

pub fn clear_local_override_batch(
    repo_paths: &[String],
    clear_ssh_command: bool,
    tool_paths: &ToolPaths,
) -> BatchRepoActionResult {
    let git_bin = resolve_git_bin(tool_paths);
    let mut items = Vec::with_capacity(repo_paths.len());

    for rp in repo_paths {
        let p = Path::new(rp);
        if !p.join(".git").exists() {
            items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: false,
                detail: "Not a valid Git repository".to_string(),
            });
            continue;
        }

        let mut keys_to_unset = vec!["user.name", "user.email"];
        if clear_ssh_command {
            keys_to_unset.push("core.sshCommand");
        }
        let mut removed = Vec::new();
        let mut err_msg = None;

        for k in keys_to_unset {
            match std_cmd(&git_bin)
                .arg("-C")
                .arg(p)
                .args(["config", "--local", "--unset-all", "--", k])
                .output()
            {
                Ok(o) if o.status.success() => removed.push(k),
                // Git returns exit code 5 when the key does not exist locally (not an error)
                Ok(o) if o.status.code() == Some(5) => {}
                Ok(o) => {
                    err_msg = Some(String::from_utf8_lossy(&o.stderr).trim().to_string());
                    break;
                }
                Err(e) => {
                    err_msg = Some(e.to_string());
                    break;
                }
            }
        }

        match err_msg {
            Some(detail) => items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: false,
                detail,
            }),
            None => items.push(BatchRepoActionItem {
                repo_path: rp.clone(),
                success: true,
                detail: if removed.is_empty() {
                    "No local override present".to_string()
                } else {
                    format!("Cleared local {}", removed.join(", "))
                },
            }),
        }
    }

    let succeeded = items.iter().filter(|i| i.success).count();
    let total = items.len();
    BatchRepoActionResult {
        total,
        succeeded,
        failed: total - succeeded,
        items,
    }
}

pub fn open_repo_in_app(
    repo_path: &str,
    target: OpenTargetApp,
    home_dir: &Path,
    preferred_terminal: Option<&str>,
) -> AppResult<()> {
    let trimmed = repo_path.trim();
    if trimmed.is_empty() || contains_control_chars(trimmed) {
        return Err(AppError::Validation("Invalid repository path".to_string()));
    }
    let expanded = expand_tilde(trimmed, home_dir);
    if !expanded.exists() {
        return Err(AppError::NotFound(repo_path.to_string()));
    }
    if !expanded.is_dir() {
        return Err(AppError::Validation(format!(
            "Repository path is not a directory: {repo_path}"
        )));
    }
    let canon = fs::canonicalize(&expanded).unwrap_or(expanded);
    #[cfg(target_os = "windows")]
    let launch_buf = {
        let raw = canon.to_string_lossy();
        if let Some(stripped) = raw.strip_prefix(r"\\?\") {
            if stripped.len() >= 2 && stripped.as_bytes()[1] == b':' {
                PathBuf::from(stripped)
            } else {
                canon
            }
        } else {
            canon
        }
    };
    #[cfg(not(target_os = "windows"))]
    let launch_buf = canon;
    let p = launch_buf.as_path();
    if matches!(target, OpenTargetApp::Terminal) {
        return crate::infra::cli_runner::open_directory_in_terminal(
            p,
            home_dir,
            preferred_terminal,
        );
    }

    #[cfg(target_os = "macos")]
    {
        let try_open = |program: &str, args: &[&str]| -> bool {
            std_cmd(program)
                .args(args)
                .arg(p)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let launched = match target {
            OpenTargetApp::FileManager => try_open("open", &[]),
            OpenTargetApp::Terminal => unreachable!("handled above"),
            OpenTargetApp::VsCode => {
                try_open("code", &[]) || try_open("open", &["-a", "Visual Studio Code"])
            }
            OpenTargetApp::Idea => {
                let mut ok = try_open("idea", &[])
                    || try_open("open", &["-a", "IntelliJ IDEA"])
                    || try_open("open", &["-a", "IntelliJ IDEA Ultimate"])
                    || try_open("open", &["-a", "IntelliJ IDEA CE"]);
                if !ok {
                    if let Ok(home) = std::env::var("HOME") {
                        let toolbox_dir = Path::new(&home)
                            .join("Applications")
                            .join("JetBrains Toolbox");
                        for candidate in [
                            "IntelliJ IDEA.app",
                            "IntelliJ IDEA Ultimate.app",
                            "IntelliJ IDEA Community Edition.app",
                        ] {
                            let app_path = toolbox_dir.join(candidate);
                            if app_path.exists()
                                && try_open("open", &["-a", &app_path.to_string_lossy()])
                            {
                                ok = true;
                                break;
                            }
                        }
                    }
                }
                ok
            }
        };
        if !launched {
            return Err(AppError::CommandFailed {
                cmd: format!("{target:?}"),
                detail: "Application not found or exited with non-zero status".to_string(),
            });
        }
    }

    #[cfg(target_os = "windows")]
    {
        let find_exe = |names: &[&str], rel_fallbacks: &[(&str, &str)]| -> Option<PathBuf> {
            if let Some(path_var) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&path_var) {
                    for name in names {
                        let cand = dir.join(name);
                        if cand.is_file() {
                            return Some(cand);
                        }
                    }
                }
            }
            for (env_key, rel) in rel_fallbacks {
                if let Some(base) = std::env::var_os(env_key).map(PathBuf::from) {
                    let cand = base.join(rel);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
            None
        };

        let res = match target {
            OpenTargetApp::FileManager => std_cmd("explorer").arg(p).spawn(),
            OpenTargetApp::Terminal => unreachable!("handled above"),
            OpenTargetApp::VsCode => {
                let exe = find_exe(
                    &["Code.exe", "code.exe"],
                    &[
                        ("LOCALAPPDATA", "Programs/Microsoft VS Code/Code.exe"),
                        ("ProgramFiles", "Microsoft VS Code/Code.exe"),
                    ],
                )
                .ok_or_else(|| AppError::NotFound("VS Code executable (Code.exe)".to_string()))?;
                Command::new(exe).arg(p).spawn()
            }
            OpenTargetApp::Idea => {
                let mut exe = find_exe(&["idea64.exe"], &[]);
                if exe.is_none() {
                    for (env_key, sub) in [("LOCALAPPDATA", "Programs"), ("ProgramFiles", "JetBrains")]
                    {
                        if let Some(root) = std::env::var_os(env_key).map(|v| PathBuf::from(v).join(sub)) {
                            if let Ok(entries) = fs::read_dir(root) {
                                for entry in entries.flatten() {
                                    let name = entry.file_name().to_string_lossy().to_lowercase();
                                    if name.starts_with("intellij idea") {
                                        let cand = entry.path().join("bin").join("idea64.exe");
                                        if cand.is_file() {
                                            exe = Some(cand);
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                        if exe.is_some() {
                            break;
                        }
                    }
                }
                let exe = exe.ok_or_else(|| {
                    AppError::NotFound("IntelliJ IDEA executable (idea64.exe)".to_string())
                })?;
                Command::new(exe).arg(p).spawn()
            }
        };
        res.map_err(|e| AppError::CommandFailed {
            cmd: format!("{target:?}"),
            detail: e.to_string(),
        })?;
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let mut cmd = match target {
            OpenTargetApp::FileManager => {
                let mut c = Command::new("xdg-open");
                c.arg(p);
                c
            }
            OpenTargetApp::Terminal => unreachable!("handled above"),
            OpenTargetApp::VsCode => {
                let mut c = Command::new("code");
                c.arg(p);
                c
            }
            OpenTargetApp::Idea => {
                let mut c = Command::new("idea");
                c.arg(p);
                c
            }
        };
        spawn_detached(&mut cmd).map_err(|e| AppError::CommandFailed {
            cmd: format!("{target:?}"),
            detail: e.to_string(),
        })?;
    }

    Ok(())
}
