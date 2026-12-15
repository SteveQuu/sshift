use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;
use tokio::sync::{Mutex, Semaphore};

use crate::core::generator::{
    build_endpoint_ssh_command, compile_rules, contains_control_chars, normalize_gitdir_path,
    PathContext,
};
use crate::core::matcher::{matches_gitdir_pattern, order_rules, wildmatch};
use crate::core::parser::{contract_tilde, expand_tilde, sanitize_profile_id};
use crate::error::{AppError, AppResult};
use crate::infra::cli_runner::resolve_ssh_host;
use crate::models::{
    BatchRepoActionItem, BatchRepoActionResult, CloneProgressEvent, CloneUrlPreview,
    GitIncludeRule, IdentitySource, LocalDirStatus, ManagedConfig, OpenTargetApp,
    ParentMergeSuggestion, Profile, PublishRepoRequest, PublishRepoResult, RepoRemote,
    RepoSwitchMode, RewriteUrlPreview, RuleKind, ScanReposResult, ScannedRepo, ScopeKind,
    SmartCloneRequest, SmartCloneResult, SshEndpoint, SshResolvedConfig, ToolPaths,
};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const MAX_CONCURRENT_SCANS: usize = 12;

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    ".git",
    ".hg",
    ".svn",
    ".next",
    ".nuxt",
    ".output",
    ".cache",
    ".turbo",
    ".parcel-cache",
    ".gradle",
    ".idea",
    ".vscode",
    ".cargo",
    ".rustup",
    ".npm",
    ".pnpm-store",
    ".yarn",
    ".nvm",
    "vendor",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".venv",
    "venv",
    "pods",
    "deriveddata",
    "library",
    ".trash",
    "$recycle.bin",
    "system volume information",
    "appdata",
];

fn resolve_git_bin(tool_paths: &ToolPaths) -> String {
    tool_paths
        .git
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("git")
        .to_string()
}

fn std_cmd(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(target_os = "macos")]
    {
        cmd.env("PATH", crate::infra::cli_runner::augmented_macos_path());
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn tokio_cmd(program: &str) -> TokioCommand {
    let mut cmd = TokioCommand::new(program);
    cmd.kill_on_drop(true);
    #[cfg(target_os = "macos")]
    {
        cmd.env("PATH", crate::infra::cli_runner::augmented_macos_path());
    }
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Mask embedded HTTP(S) userinfo credentials (e.g. `https://user:token@host/repo` -> `https://***@host/repo`).
pub fn mask_url_credentials(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = &text[i..];
        let scheme_len = if rest.len() >= 8 && rest.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://")) {
            Some(8)
        } else if rest.len() >= 7 && rest.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("http://")) {
            Some(7)
        } else {
            None
        };
        if let Some(slen) = scheme_len {
            let auth_start = i + slen;
            let after_scheme = &text[auth_start..];
            let auth_len = after_scheme
                .find(|c: char| {
                    matches!(
                        c,
                        '/' | '?' | '#' | '\'' | '"' | ' ' | '\t' | '\r' | '\n' | ')' | '>' | ']'
                    )
                })
                .unwrap_or(after_scheme.len());
            let authority = &after_scheme[..auth_len];
            out.push_str(&text[i..auth_start]);
            if let Some(at_pos) = authority.rfind('@') {
                out.push_str("***@");
                out.push_str(&authority[at_pos + 1..]);
            } else {
                out.push_str(authority);
            }
            i = auth_start + auth_len;
        } else {
            let ch = rest.chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

fn validate_remote_name(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    let name = if trimmed.is_empty() { "origin" } else { trimmed };
    if name.starts_with('-') || name.chars().any(char::is_whitespace) || contains_control_chars(name)
    {
        return Err(format!("Invalid Git remote name: {name}"));
    }
    Ok(name)
}

fn resolve_endpoint_ssh_command(
    config: &ManagedConfig,
    profile_id: Option<&str>,
    endpoint_id: Option<&str>,
) -> AppResult<String> {
    let clean_pid = profile_id.map(str::trim).filter(|s| !s.is_empty());
    let clean_eid = endpoint_id.map(str::trim).filter(|s| !s.is_empty());

    let profile = if let Some(pid) = clean_pid {
        config
            .profiles
            .iter()
            .find(|p| p.id == pid)
            .ok_or_else(|| AppError::Validation(format!("Profile '{pid}' not found")))?
    } else if let Some(eid) = clean_eid {
        config
            .profiles
            .iter()
            .find(|p| p.endpoints.iter().any(|e| e.id == eid))
            .ok_or_else(|| AppError::Validation(format!("SSH endpoint '{eid}' not found")))?
    } else {
        return Err(AppError::Validation(
            "A profileId is required when useSshCommand is enabled".to_string(),
        ));
    };

    let ep = clean_eid
        .and_then(|eid| profile.endpoints.iter().find(|e| e.id == eid))
        .or_else(|| profile.endpoints.first())
        .ok_or_else(|| {
            AppError::Validation(format!("Profile '{}' has no SSH endpoint configured", profile.id))
        })?;

    build_endpoint_ssh_command(&ep.key_path, ep.port)
}

async fn stream_git_stderr<R, F>(mut reader: R, max_history: usize, mut on_line: F) -> Vec<String>
where
    R: tokio::io::AsyncRead + Unpin,
    F: FnMut(String),
{
    let mut buf = [0u8; 1024];
    let mut pending: Vec<u8> = Vec::new();
    let mut last_lines: Vec<String> = Vec::new();

    while let Ok(n) = reader.read(&mut buf).await {
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        while let Some(pos) = pending.iter().position(|&b| b == b'\r' || b == b'\n') {
            let raw_line: Vec<u8> = pending.drain(..pos).collect();
            pending.remove(0);
            let decoded = String::from_utf8_lossy(&raw_line);
            let segment = mask_url_credentials(decoded.trim());
            if !segment.is_empty() {
                on_line(segment.clone());
                last_lines.push(segment);
                if last_lines.len() > max_history {
                    last_lines.remove(0);
                }
            }
        }
    }

    if !pending.is_empty() {
        let decoded = String::from_utf8_lossy(&pending);
        let tail = mask_url_credentials(decoded.trim());
        if !tail.is_empty() {
            on_line(tail.clone());
            last_lines.push(tail);
        }
    }
    last_lines
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRemoteUrl {
    pub protocol: String,
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
    /// Normalized path without leading/trailing slash and without trailing `.git`
    pub path_slug: String,
    pub repo_dir_name: String,
}

pub fn parse_git_remote_url(raw: &str) -> Option<ParsedRemoteUrl> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }

    for (prefix, proto) in [
        ("ssh://", "ssh"),
        ("https://", "https"),
        ("http://", "http"),
        ("git://", "git"),
    ] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let slash = rest.find('/')?;
            let authority = &rest[..slash];
            let raw_path = rest[slash + 1..].trim_matches('/');
            if raw_path.is_empty() {
                return None;
            }
            let (user, host_port) = match authority.rsplit_once('@') {
                Some((u, hp)) => (
                    Some(u.split(':').next().unwrap_or(u).to_string()),
                    hp,
                ),
                None => (None, authority),
            };
            let (host, port) = if host_port.starts_with('[') {
                let end = host_port.find(']')?;
                let h = &host_port[1..end];
                let p = host_port[end + 1..]
                    .strip_prefix(':')
                    .and_then(|s| s.parse::<u16>().ok());
                (h.to_string(), p)
            } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
                (h.to_string(), p_str.parse::<u16>().ok())
            } else {
                (host_port.to_string(), None)
            };
            if host.is_empty() {
                return None;
            }
            let slug = raw_path
                .strip_suffix(".git")
                .unwrap_or(raw_path)
                .trim_matches('/')
                .to_string();
            let repo_dir_name = slug
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())?
                .to_string();
            return Some(ParsedRemoteUrl {
                protocol: proto.to_string(),
                user,
                host,
                port,
                path_slug: slug,
                repo_dir_name,
            });
        }
    }

    // SCP-like syntax: git@github.com:owner/repo.git
    if let Some((user_part, after_at)) = trimmed.split_once('@') {
        if !user_part.contains('/') && !user_part.contains(' ') {
            if let Some((host, raw_path)) = after_at.split_once(':') {
                let clean_path = raw_path.trim_matches('/');
                if !host.is_empty() && !host.contains('/') && !clean_path.is_empty() {
                    let slug = clean_path
                        .strip_suffix(".git")
                        .unwrap_or(clean_path)
                        .trim_matches('/')
                        .to_string();
                    let repo_dir_name = slug
                        .rsplit('/')
                        .next()
                        .filter(|s| !s.is_empty())?
                        .to_string();
                    return Some(ParsedRemoteUrl {
                        protocol: "scp".to_string(),
                        user: Some(user_part.to_string()),
                        host: host.to_string(),
                        port: None,
                        path_slug: slug,
                        repo_dir_name,
                    });
                }
            }
        }
    }

    None
}

/// Rewrite any Git URL (HTTPS / SSH / SCP) to route through the given SSH endpoint & alias.
pub fn rewrite_url_for_endpoint(
    raw_url: &str,
    ep: &SshEndpoint,
    preferred_alias: Option<&str>,
    prefer_ssh_scheme: bool,
) -> Option<(String, String)> {
    let parsed = parse_git_remote_url(raw_url)?;
    let user = if ep.user.trim().is_empty() {
        "git"
    } else {
        ep.user.trim()
    };
    let chosen_alias = preferred_alias
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            ep.aliases
                .iter()
                .map(|a| a.trim())
                .find(|a| !a.is_empty())
                .map(str::to_string)
        });

    let (target_host, is_alias) = if let Some(a) = chosen_alias {
        let alias_differs = !a.eq_ignore_ascii_case(ep.hostname.trim());
        (a, alias_differs)
    } else if !ep.hostname.trim().is_empty() {
        (ep.hostname.trim().to_string(), false)
    } else {
        return None;
    };

    let slug_git = format!("{}.git", parsed.path_slug);
    let rewritten = if !is_alias && ep.port != 22 {
        format!("ssh://{user}@{target_host}:{}/{slug_git}", ep.port)
    } else if prefer_ssh_scheme {
        format!("ssh://{user}@{target_host}/{slug_git}")
    } else {
        format!("{user}@{target_host}:{slug_git}")
    };

    Some((rewritten, target_host))
}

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

fn extract_identity_from_ssh_command(cmd: &str) -> Option<String> {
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
                ssh_cfg
                    .as_ref()
                    .and_then(|c| c.identity_files.first().cloned())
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
            if rule.kind == RuleKind::RemoteUrl && wildmatch(&rule.pattern, raw_url, false) {
                if !remote_hits.contains(&rule.profile_id) {
                    remote_hits.push(rule.profile_id.clone());
                }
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
    let origin_is_subfile = |orig: &Option<String>| -> bool {
        let Some(ref o) = orig else { return false };
        let norm = o.replace('\\', "/");
        if norm.starts_with(&gitconfig_d_norm) {
            return true;
        }
        !norm.eq_ignore_ascii_case(&gitconfig_norm)
            && !norm.ends_with("/.gitconfig")
            && !norm.ends_with("/etc/gitconfig")
            && !norm.ends_with("/.git/config")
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

    // Match to a managed Profile (via winning rule, origin file stem, or email match)
    let matched_profile: Option<&Profile> = winning_rule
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
        .or_else(|| {
            effective_email.as_deref().and_then(|em| {
                config
                    .profiles
                    .iter()
                    .find(|p| p.git_user_email.eq_ignore_ascii_case(em))
            })
        });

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

    let compiled_rules = Arc::new(compile_rules(config));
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
                            let cmd = build_endpoint_ssh_command(&ep.key_path, ep.port)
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

pub fn open_repo_in_app(repo_path: &str, target: OpenTargetApp) -> AppResult<()> {
    let p = Path::new(repo_path);
    if !p.exists() {
        return Err(AppError::NotFound(repo_path.to_string()));
    }
    if !p.is_dir() {
        return Err(AppError::Validation(format!(
            "Repository path is not a directory: {repo_path}"
        )));
    }

    #[cfg(target_os = "macos")]
    {
        let try_open = |program: &str, args: &[&str]| -> bool {
            Command::new(program)
                .args(args)
                .arg(p)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let launched = match target {
            OpenTargetApp::FileManager => try_open("open", &[]),
            OpenTargetApp::Terminal => try_open("open", &["-a", "Terminal"]),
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
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x00000010;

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
            OpenTargetApp::Terminal => Command::new("wt")
                .args(["-d"])
                .arg(p)
                .spawn()
                .or_else(|_| {
                    Command::new("cmd.exe")
                        .current_dir(p)
                        .creation_flags(CREATE_NEW_CONSOLE)
                        .spawn()
                }),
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
        let res = match target {
            OpenTargetApp::FileManager => Command::new("xdg-open").arg(p).spawn(),
            OpenTargetApp::Terminal => Command::new("x-terminal-emulator")
                .current_dir(p)
                .spawn(),
            OpenTargetApp::VsCode => Command::new("code").arg(p).spawn(),
            OpenTargetApp::Idea => Command::new("idea").arg(p).spawn(),
        };
        res.map_err(|e| AppError::CommandFailed {
            cmd: format!("{target:?}"),
            detail: e.to_string(),
        })?;
    }

    Ok(())
}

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
    let rules = compile_rules(config);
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

fn extract_percent(line: &str) -> Option<u8> {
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
    let compiled = compile_rules(config);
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

fn validate_publish_inputs(remote_url: &str, branch: &str) -> AppResult<()> {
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
        let will_commit_pre =
            !req.bind_only && (!has_commits_pre || (req.create_commit && has_changes_pre));
        if will_commit_pre {
            if req.commit_message.trim().is_empty() {
                return Err(AppError::Validation(
                    "Commit message cannot be empty".to_string(),
                ));
            }
            if !has_commits_pre && !has_changes_pre {
                return Err(AppError::Validation(
                    "Directory has no files to commit".to_string(),
                ));
            }
        } else if !req.bind_only {
            let (branch_exists, _, _) =
                run_git_step_capture(&git_bin, &dir, &["rev-parse", "--verify", "--end-of-options", &branch_ref])
                    .await?;
            if !branch_exists {
                return Err(AppError::Validation(format!(
                    "Local branch '{branch}' does not exist"
                )));
            }
        }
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
    let compiled = compile_rules(config);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{MatchScope, PlatformKind, ProtectionMode, RouteStrategy};
    use tempfile::TempDir;

    fn sample_ep(hostname: &str, port: u16, aliases: Vec<&str>) -> SshEndpoint {
        SshEndpoint {
            id: "ep1".to_string(),
            key_id: "id_ed25519_bob".to_string(),
            key_path: "~/.ssh/id_ed25519_bob".to_string(),
            platform: PlatformKind::Github,
            hostname: hostname.to_string(),
            port,
            user: "git".to_string(),
            aliases: aliases.into_iter().map(str::to_string).collect(),
            is_default_host: false,
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: true,
            proxy_jump: None,
            proxy_command: None,
            custom_key_settings_url: None,
        }
    }

    #[test]
    fn parses_and_rewrites_all_git_url_formats() {
        let ep_gh = sample_ep("github.com", 22, vec!["github-bob"]);
        let (u1, _) = rewrite_url_for_endpoint("https://github.com/bob/sshift", &ep_gh, None, false).unwrap();
        assert_eq!(u1, "git@github-bob:bob/sshift.git");

        let (u2, _) = rewrite_url_for_endpoint("git@github.com:bob/sshift.git", &ep_gh, None, true).unwrap();
        assert_eq!(u2, "ssh://git@github-bob/bob/sshift.git");

        let ep_gl = sample_ep("10.1.2.3", 2000, vec![]);
        let (u3, _) = rewrite_url_for_endpoint("https://10.1.2.3/team/sub/api.git", &ep_gl, None, false).unwrap();
        assert_eq!(u3, "ssh://git@10.1.2.3:2000/team/sub/api.git");
    }

    #[test]
    fn discovers_repos_and_skips_node_modules() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("code");
        fs::create_dir_all(root.join("app1/.git")).unwrap();
        fs::create_dir_all(root.join("group/app2/.git")).unwrap();
        fs::create_dir_all(root.join("node_modules/pkg/.git")).unwrap();
        fs::create_dir_all(root.join("wt")).unwrap();
        fs::write(root.join("wt/.git"), "gitdir: ../app1/.git/worktrees/wt\n").unwrap();

        let (found, skipped) = discover_git_repos(&[root.to_string_lossy().to_string()], 4, tmp.path());
        assert_eq!(found.len(), 3);
        assert_eq!(skipped, 1);
        assert!(found.iter().any(|(p, _, wt)| p.ends_with("wt") && *wt));
    }

    #[test]
    fn suggests_parent_merge_only_for_unmixed_directories() {
        let tmp = TempDir::new().unwrap();
        let work_dir = tmp.path().join("work");
        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![Profile {
                id: "work".to_string(),
                name: "Work".to_string(),
                color: "#10b981".to_string(),
                git_user_name: "Bob".to_string(),
                git_user_email: "bob@corp.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![],
                scopes: vec![MatchScope {
                    id: "s1".to_string(),
                    endpoint_id: None,
                    kind: ScopeKind::Gitdir,
                    values: vec![
                        work_dir.join("repo-a").to_string_lossy().to_string(),
                        work_dir.join("repo-b").to_string_lossy().to_string(),
                    ],
                    protocols: vec![],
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

        // Unmixed -> emits 1 suggestion
        let s_ok = compute_merge_suggestions(&cfg, &[], tmp.path());
        assert_eq!(s_ok.len(), 1);
        assert_eq!(s_ok[0].rule_patterns.len(), 2);

        // Mixed folder (another profile owns repo-c inside ~/work) -> suppressed safely!
        let mixed_repo = ScannedRepo {
            path: work_dir.join("repo-c").to_string_lossy().to_string(),
            display_path: "~/work/repo-c".to_string(),
            name: "repo-c".to_string(),
            root_dir: "~/work".to_string(),
            is_worktree: false,
            remotes: vec![],
            effective_name: Some("Alice".to_string()),
            effective_email: Some("alice@example.com".to_string()),
            name_origin: None,
            email_origin: None,
            local_name: None,
            local_email: None,
            local_ssh_command: None,
            identity_source: IdentitySource::Rule,
            matched_profile_id: Some("personal".to_string()),
            matched_profile_name: Some("Personal".to_string()),
            matched_profile_color: Some("#3b82f6".to_string()),
            winning_rule_condition: None,
            resolved_key_ids: vec![],
            has_conflict: false,
            conflict_profile_ids: vec![],
            ssh_identity_mismatch: false,
            ssh_mismatch_detail: None,
        };
        let s_mixed = compute_merge_suggestions(&cfg, &[mixed_repo], tmp.path());
        assert!(s_mixed.is_empty());
    }

    #[test]
    fn validates_publish_inputs_against_option_injection() {
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "main").is_ok());
        assert!(validate_publish_inputs("--upload-pack=evil", "main").is_err());
        assert!(validate_publish_inputs("", "main").is_err());
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "-f").is_err());
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "a..b").is_err());
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "bad branch").is_err());
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "+main").is_err());
        assert!(validate_publish_inputs("git@github.com:alice/demo.git", "main:other").is_err());
        assert!(validate_publish_inputs("https://example.com/a/b\nevil", "main").is_err());
    }

    #[test]
    fn masks_https_credentials_and_parses_quoted_ssh_command_identity() {
        assert_eq!(
            mask_url_credentials(
                "fatal: Authentication failed for 'https://alice:secret_tok@example.com/acme-org/repo.git/'"
            ),
            "fatal: Authentication failed for 'https://***@example.com/acme-org/repo.git/'"
        );
        assert_eq!(
            mask_url_credentials("http://token-only@example.com/repo.git"),
            "http://***@example.com/repo.git"
        );
        assert_eq!(
            mask_url_credentials("git@github.com:acme-org/repo.git"),
            "git@github.com:acme-org/repo.git"
        );

        assert_eq!(
            extract_identity_from_ssh_command("ssh -i ~/'.ssh/my key' -o IdentitiesOnly=yes")
                .as_deref(),
            Some("~/.ssh/my key")
        );
        assert_eq!(
            extract_identity_from_ssh_command(
                "ssh -i '/Users/o'\\''neil/.ssh/id ed25519' -o IdentitiesOnly=yes"
            )
            .as_deref(),
            Some("/Users/o'neil/.ssh/id ed25519")
        );
        assert_eq!(
            extract_identity_from_ssh_command("ssh -i ~/\"my dir/id_rsa\" -p 2222").as_deref(),
            Some("~/my dir/id_rsa")
        );
    }

    #[test]
    fn distinguishes_git_submodules_from_worktrees() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("code");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub/.git"), "gitdir: ../.git/modules/sub\n").unwrap();
        let (found, _) =
            discover_git_repos(&[root.to_string_lossy().to_string()], 4, tmp.path());
        assert_eq!(found.len(), 1);
        assert!(!found[0].2);
    }

    #[test]
    fn inspects_local_dir_heavy_folders_without_gitignore() {
        let tmp = TempDir::new().unwrap();
        fs::create_dir(tmp.path().join("node_modules")).unwrap();
        let paths = PathContext::from_dirs(tmp.path().to_path_buf(), tmp.path().join("app"));
        let st = tauri::async_runtime::block_on(inspect_local_dir(
            &paths,
            &ToolPaths::default(),
            tmp.path().to_str().unwrap(),
        ));
        assert!(st.exists && st.is_dir && !st.is_git_repo);
        assert!(!st.has_gitignore && st.has_heavy_unignored_dir);

        fs::write(tmp.path().join(".gitignore"), "node_modules/\n").unwrap();
        let st2 = tauri::async_runtime::block_on(inspect_local_dir(
            &paths,
            &ToolPaths::default(),
            tmp.path().to_str().unwrap(),
        ));
        assert!(st2.has_gitignore && !st2.has_heavy_unignored_dir);
    }
}
