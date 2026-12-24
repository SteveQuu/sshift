mod clone;
mod publish;
mod scan;
#[cfg(test)]
mod tests;

pub use clone::{execute_smart_clone, preview_clone_url};
pub use publish::{execute_publish_repo, inspect_local_dir};
pub use scan::{
    apply_repo_switch_batch, clear_local_override_batch, open_repo_in_app,
    preview_rewrite_remotes, scan_repositories,
};

use std::process::Command;
use tokio::io::AsyncReadExt;
use tokio::process::Command as TokioCommand;

use crate::core::generator::{build_endpoint_ssh_command_for_endpoint, contains_control_chars};
use crate::error::{AppError, AppResult};
use crate::models::{ManagedConfig, SshEndpoint, ToolPaths};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub(super) const MAX_CONCURRENT_SCANS: usize = 12;

pub(super) const SKIP_DIRS: &[&str] = &[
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

pub(super) fn resolve_git_bin(tool_paths: &ToolPaths) -> String {
    tool_paths
        .git
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("git")
        .to_string()
}

pub(super) fn std_cmd(program: &str) -> Command {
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

pub(super) fn tokio_cmd(program: &str) -> TokioCommand {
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

pub(super) fn validate_remote_name(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    let name = if trimmed.is_empty() { "origin" } else { trimmed };
    if name.starts_with('-') || name.chars().any(char::is_whitespace) || contains_control_chars(name)
    {
        return Err(format!("Invalid Git remote name: {name}"));
    }
    Ok(name)
}

pub(super) fn resolve_endpoint_ssh_command(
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

    build_endpoint_ssh_command_for_endpoint(ep)
}

pub(super) async fn stream_git_stderr<R, F>(mut reader: R, max_history: usize, mut on_line: F) -> Vec<String>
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
    let rewritten = if !is_alias && ep.port != 22 && ep.port != 0 {
        format!("ssh://{user}@{target_host}:{}/{slug_git}", ep.port)
    } else if prefer_ssh_scheme {
        format!("ssh://{user}@{target_host}/{slug_git}")
    } else {
        format!("{user}@{target_host}:{slug_git}")
    };

    Some((rewritten, target_host))
}
