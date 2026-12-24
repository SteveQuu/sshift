use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::generator::contains_private_key_header;
use crate::core::managed_block::{normalize_to_lf, split_managed_block};
use crate::models::{
    CustomRule, DiscoveredGlobalUser, DiscoveredIncludeIf, DiscoveredSshHost, DiscoveryReport,
    LineRange, ManagedConfig, MatchScope, OnboardingScenario, PlatformKind, Profile,
    ProtectionMode, Protocol, RouteStrategy, RuleKind, ScopeKind, SshEndpoint, SshHostCategory,
};

const NON_GIT_USERS: &[&str] = &[
    "root",
    "ubuntu",
    "ec2-user",
    "admin",
    "administrator",
    "centos",
    "debian",
    "opc",
    "azureuser",
    "fedora",
    "pi",
    "deploy",
    "www-data",
    "vagrant",
    "alpine",
    "rocky",
    "almalinux",
    "bitnami",
];

const GIT_HOST_KEYWORDS: &[&str] = &[
    "github.com",
    "github",
    "gitlab.com",
    "gitlab",
    "gitee.com",
    "gitee",
    "bitbucket.org",
    "bitbucket",
    "codeberg.org",
    "git.sr.ht",
    "gitea",
    "forgejo",
    "dev.azure.com",
    "ssh.dev.azure.com",
    "git-codecommit",
    "e.coding.net",
    "codeup.aliyun.com",
];

const PROFILE_PALETTE: &[&str] = &[
    "#3b82f6", "#10b981", "#8b5cf6", "#f59e0b", "#ef4444", "#06b6d4", "#ec4899", "#6366f1",
];

pub fn expand_tilde(raw: &str, home_dir: &Path) -> PathBuf {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    if trimmed == "~" {
        return home_dir.to_path_buf();
    }
    if let Some(rest) = trimmed.strip_prefix("~/").or_else(|| trimmed.strip_prefix("~\\")) {
        return home_dir.join(rest);
    }
    PathBuf::from(trimmed)
}

pub fn contract_tilde(path: &Path, home_dir: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(home_dir) {
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        if rel_str.is_empty() {
            "~".to_string()
        } else {
            format!("~/{rel_str}")
        }
    } else if cfg!(any(target_os = "macos", target_os = "windows")) {
        let home_comps: Vec<String> = home_dir
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect();
        let path_comps: Vec<_> = path.components().collect();
        if !home_comps.is_empty()
            && path_comps.len() >= home_comps.len()
            && home_comps
                .iter()
                .zip(path_comps.iter())
                .all(|(h, p)| h == &p.as_os_str().to_string_lossy().to_lowercase())
        {
            let rest: PathBuf = path_comps[home_comps.len()..].iter().collect();
            let rel_str = rest.to_string_lossy().replace('\\', "/");
            if rel_str.is_empty() {
                "~".to_string()
            } else {
                format!("~/{rel_str}")
            }
        } else {
            path.to_string_lossy().replace('\\', "/")
        }
    } else {
        path.to_string_lossy().replace('\\', "/")
    }
}

pub fn guess_platform(hostname: &str, patterns: &[String]) -> PlatformKind {
    let hay = format!("{} {}", hostname, patterns.join(" ")).to_lowercase();
    if hay.contains("github") {
        PlatformKind::Github
    } else if hay.contains("gitlab") {
        PlatformKind::Gitlab
    } else if hay.contains("gitee") {
        PlatformKind::Gitee
    } else if hay.contains("bitbucket") {
        PlatformKind::Bitbucket
    } else {
        PlatformKind::Custom
    }
}

/// Split an SSH directive line (`Key Value`, `Key=Value`, or `Key "quoted value"`).
fn parse_ssh_directive(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    // Find first whitespace or '=' outside quotes
    let mut split_idx = None;
    for (i, ch) in trimmed.char_indices() {
        if ch.is_whitespace() || ch == '=' {
            split_idx = Some(i);
            break;
        }
    }
    let idx = split_idx?;
    let key = trimmed[..idx].trim().to_lowercase();
    let rest = trimmed[idx..].trim_start_matches(|c: char| c.is_whitespace() || c == '=');
    if key.is_empty() || rest.is_empty() {
        return None;
    }
    // Strip inline comments only outside quotes
    let val = strip_ssh_inline_comment(rest).trim().to_string();
    Some((key, val))
}

fn strip_ssh_inline_comment(s: &str) -> &str {
    let mut in_quotes = false;
    for (i, ch) in s.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '#' if !in_quotes => {
                // Only treat '#' as comment if preceded by whitespace (to avoid breaking unusual paths)
                if i == 0 || s[..i].ends_with(char::is_whitespace) {
                    return &s[..i];
                }
            }
            _ => {}
        }
    }
    s
}

fn split_ssh_tokens(s: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in s.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn classify_ssh_host(
    patterns: &[String],
    hostname: Option<&str>,
    user: Option<&str>,
    identity_files: &[String],
    include_if_hosts: &HashSet<String>,
) -> (SshHostCategory, String) {
    // Wildcard global blocks (`Host *`) are always preserved outside managed blocks.
    if patterns.iter().all(|p| p == "*" || p.starts_with('!')) {
        return (
            SshHostCategory::NonGitHost,
            "Global wildcard Host block".to_string(),
        );
    }

    let host_lower = hostname.unwrap_or("").to_lowercase();
    let user_lower = user.unwrap_or("").to_lowercase();

    let matches_include_if = patterns
        .iter()
        .any(|p| include_if_hosts.contains(&p.to_lowercase()))
        || (!host_lower.is_empty() && include_if_hosts.contains(&host_lower));
    if matches_include_if {
        return (
            SshHostCategory::GitHost,
            "Referenced by Git includeIf remote URL".to_string(),
        );
    }

    let is_known_git_host = GIT_HOST_KEYWORDS
        .iter()
        .any(|kw| host_lower.contains(kw) || patterns.iter().any(|p| p.to_lowercase().contains(kw)))
        || host_lower.starts_with("git.")
        || patterns.iter().any(|p| p.to_lowercase().starts_with("git."));

    if !user_lower.is_empty() && NON_GIT_USERS.contains(&user_lower.as_str()) && !is_known_git_host {
        return (
            SshHostCategory::NonGitHost,
            format!("Server login user ({user_lower})"),
        );
    }

    if user_lower == "git" {
        return (SshHostCategory::GitHost, "SSH User is git".to_string());
    }

    if is_known_git_host {
        return (
            SshHostCategory::GitHost,
            "Matches known Git platform hostname or alias".to_string(),
        );
    }

    let key_hints_git = identity_files.iter().any(|k| {
        let kl = k.to_lowercase();
        kl.contains("github") || kl.contains("gitlab") || kl.contains("gitee") || kl.contains("bitbucket")
    });
    if key_hints_git && (user_lower.is_empty() || !NON_GIT_USERS.contains(&user_lower.as_str())) {
        return (
            SshHostCategory::GitHost,
            "IdentityFile references Git platform key".to_string(),
        );
    }

    (
        SshHostCategory::NonGitHost,
        "Non-Git / generic SSH host (safely skipped by default)".to_string(),
    )
}

pub fn parse_ssh_config(
    content: &str,
    include_if_hosts: &HashSet<String>,
) -> Vec<DiscoveredSshHost> {
    let split = split_managed_block(content);
    let lf = normalize_to_lf(content);
    if lf.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = lf.lines().collect();

    struct BlockBuilder {
        start: usize,
        end: usize,
        patterns: Vec<String>,
        hostname: Option<String>,
        user: Option<String>,
        port: u16,
        identity_files: Vec<String>,
        identities_only: bool,
        use_keychain: bool,
        add_keys_to_agent: bool,
        proxy_jump: Option<String>,
        proxy_command: Option<String>,
        server_alive_interval: Option<u32>,
        managed_comment: Option<String>,
        in_managed: bool,
    }

    let is_in_managed = |idx: usize| -> bool {
        match (split.start_line, split.end_line) {
            (Some(s), Some(e)) => idx >= s && idx <= e,
            _ => false,
        }
    };

    let mut builders: Vec<BlockBuilder> = Vec::new();
    let mut current: Option<BlockBuilder> = None;

    for (idx, line) in lines.iter().enumerate() {
        // Never allow a Host block to span across managed block boundaries
        if Some(idx) == split.start_line || Some(idx) == split.end_line {
            if let Some(b) = current.take() {
                builders.push(b);
            }
            continue;
        }

        if let Some((key, val)) = parse_ssh_directive(line) {
            if key == "host" {
                if let Some(b) = current.take() {
                    builders.push(b);
                }
                let patterns = split_ssh_tokens(&val);
                if !patterns.is_empty() {
                    let in_managed = is_in_managed(idx);
                    let managed_comment = if in_managed && idx > 0 {
                        let prev = lines[idx - 1].trim();
                        if prev.starts_with("# SSHift ") {
                            Some(prev.to_string())
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    current = Some(BlockBuilder {
                        start: idx,
                        end: idx,
                        patterns,
                        hostname: None,
                        user: None,
                        port: 22,
                        identity_files: Vec::new(),
                        identities_only: false,
                        use_keychain: false,
                        add_keys_to_agent: false,
                        proxy_jump: None,
                        proxy_command: None,
                        server_alive_interval: None,
                        managed_comment,
                        in_managed,
                    });
                }
                continue;
            }
            if key == "match" {
                if let Some(b) = current.take() {
                    builders.push(b);
                }
                continue;
            }

            if let Some(ref mut b) = current {
                b.end = idx;
                match key.as_str() {
                    "hostname" => b.hostname = Some(unquote(&val)),
                    "user" => b.user = Some(unquote(&val)),
                    "port" => {
                        if let Ok(p) = unquote(&val).parse::<u16>() {
                            b.port = p;
                        }
                    }
                    "identityfile" => b.identity_files.push(unquote(&val)),
                    "identitiesonly" => b.identities_only = val.eq_ignore_ascii_case("yes"),
                    "usekeychain" => b.use_keychain = val.eq_ignore_ascii_case("yes"),
                    "addkeystoagent" => b.add_keys_to_agent = val.eq_ignore_ascii_case("yes"),
                    "proxyjump" => b.proxy_jump = Some(unquote(&val)),
                    "proxycommand" => b.proxy_command = Some(val),
                    "serveraliveinterval" => {
                        if let Ok(secs) = unquote(&val).parse::<u32>() {
                            if secs > 0 {
                                b.server_alive_interval = Some(secs);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Some(b) = current.take() {
        builders.push(b);
    }

    builders
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            let (category, reason) = classify_ssh_host(
                &b.patterns,
                b.hostname.as_deref(),
                b.user.as_deref(),
                &b.identity_files,
                include_if_hosts,
            );
            let effective_host = b
                .hostname
                .as_deref()
                .unwrap_or_else(|| b.patterns.first().map(|s| s.as_str()).unwrap_or(""));
            let platform_guess = guess_platform(effective_host, &b.patterns);
            let raw_text = lines[b.start..=b.end].join("\n");
            DiscoveredSshHost {
                id: format!("ssh-host-{}-{}", i, b.start),
                patterns: b.patterns,
                hostname: b.hostname,
                user: b.user,
                port: b.port,
                identity_files: b.identity_files,
                identities_only: b.identities_only,
                use_keychain: b.use_keychain,
                add_keys_to_agent: b.add_keys_to_agent,
                proxy_jump: b.proxy_jump,
                proxy_command: b.proxy_command,
                server_alive_interval: b.server_alive_interval,
                managed_comment: b.managed_comment,
                category,
                reason,
                in_managed_block: b.in_managed,
                line_range: LineRange {
                    start: b.start,
                    end: b.end,
                },
                raw_text,
                platform_guess,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Default)]
pub struct ParsedGitConfig {
    pub global_user: Option<DiscoveredGlobalUser>,
    pub external_global_user_line_ranges: Vec<LineRange>,
    pub include_ifs: Vec<DiscoveredIncludeIf>,
    pub other_include_count: usize,
    /// `(from, to)` pairs from `[url "<to>"] insteadOf = <from>` inside the managed block.
    pub managed_instead_ofs: Vec<(String, String)>,
}

fn read_safe_git_include(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > 65_536 {
        return None;
    }
    let content = std::fs::read_to_string(path).ok()?;
    if contains_private_key_header(&content) {
        return None;
    }
    Some(content)
}

fn parse_ini_section_header(line: &str) -> Option<(String, Option<String>)> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let mut in_quotes = false;
    let mut escaped = false;
    let mut close_idx = None;
    for (i, ch) in trimmed.char_indices().skip(1) {
        if in_quotes {
            if escaped {
                escaped = false;
                continue;
            }
            match ch {
                '\\' => escaped = true,
                '"' => in_quotes = false,
                _ => {}
            }
        } else {
            match ch {
                '"' => in_quotes = true,
                ']' => {
                    close_idx = Some(i);
                    break;
                }
                '#' | ';' => return None,
                _ => {}
            }
        }
    }
    let close = close_idx?;
    let trailing = strip_git_inline_comment(&trimmed[close + 1..]).trim();
    if !trailing.is_empty() {
        return None;
    }
    let inside = trimmed[1..close].trim();
    if let Some(q_start) = inside.find('"') {
        let section = inside[..q_start].trim().to_lowercase();
        let mut subsection = String::new();
        let mut esc = false;
        let mut closed = false;
        let mut chars = inside[q_start + 1..].chars();
        for ch in chars.by_ref() {
            if esc {
                subsection.push(ch);
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                closed = true;
                break;
            } else {
                subsection.push(ch);
            }
        }
        if !closed || !chars.as_str().trim().is_empty() {
            return None;
        }
        Some((section, Some(subsection)))
    } else if inside.is_empty() {
        None
    } else {
        Some((inside.to_lowercase(), None))
    }
}

fn unescape_git_ini_value(s: &str) -> String {
    let t = s.trim();
    if !(t.contains('"') || t.contains('\\')) {
        return t.to_string();
    }
    let mut out = String::with_capacity(t.len());
    let mut in_quotes = false;
    let mut chars = t.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('b') => out.push('\u{0008}'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    if !in_quotes {
                        out.push('\\');
                    }
                    out.push(other);
                }
                None => out.push('\\'),
            },
            _ => out.push(ch),
        }
    }
    out
}

fn parse_ini_kv(line: &str) -> Option<(String, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') || trimmed.starts_with('[') {
        return None;
    }
    let eq = trimmed.find('=')?;
    let key = trimmed[..eq].trim().to_lowercase();
    let raw_val = trimmed[eq + 1..].trim();
    let val = strip_git_inline_comment(raw_val).trim();
    Some((key, unescape_git_ini_value(val)))
}

fn strip_git_inline_comment(s: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (i, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '"' => in_quotes = !in_quotes,
            '#' | ';' if !in_quotes => return &s[..i],
            _ => {}
        }
    }
    s
}

#[derive(Debug, Clone, Default)]
pub struct ParsedIdentityFile {
    pub name: Option<String>,
    pub email: Option<String>,
    pub ssh_command: Option<String>,
    pub signing_key: Option<String>,
    pub gpg_sign: bool,
    pub gpg_format_ssh: bool,
}

pub fn parse_identity_file(content: &str) -> ParsedIdentityFile {
    let mut out = ParsedIdentityFile::default();
    let mut section = String::new();
    for line in normalize_to_lf(content).lines() {
        if let Some((sec, _)) = parse_ini_section_header(line) {
            section = sec;
            continue;
        }
        if let Some((k, v)) = parse_ini_kv(line) {
            match (section.as_str(), k.as_str()) {
                ("user", "name") => out.name = Some(v),
                ("user", "email") => out.email = Some(v),
                ("user", "signingkey") => out.signing_key = Some(v),
                ("core", "sshcommand") => out.ssh_command = Some(v),
                ("commit", "gpgsign") => out.gpg_sign = v.eq_ignore_ascii_case("true"),
                ("gpg", "format") => out.gpg_format_ssh = v.eq_ignore_ascii_case("ssh"),
                _ => {}
            }
        }
    }
    out
}

pub fn parse_gitconfig(content: &str, home_dir: &Path) -> ParsedGitConfig {
    let split = split_managed_block(content);
    let lf = normalize_to_lf(content);
    let mut result = ParsedGitConfig::default();
    if lf.is_empty() {
        return result;
    }

    let lines: Vec<&str> = lf.lines().collect();
    let is_in_managed = |idx: usize| -> bool {
        match (split.start_line, split.end_line) {
            (Some(s), Some(e)) => idx >= s && idx <= e,
            _ => false,
        }
    };
    let is_after_managed = |idx: usize| -> bool {
        split.end_line.is_some_and(|e| idx > e)
    };

    let mut cur_section = String::new();
    let mut cur_sub: Option<String> = None;
    let mut cur_sec_start = 0usize;
    let mut cur_sec_in_managed = false;
    let mut cur_sec_after_managed = false;
    let mut cur_user_other_keys = false;
    let mut cur_user_name_email_lines: Vec<usize> = Vec::new();
    let mut cur_user_end = 0usize;
    let mut cur_inc_entries: Vec<(usize, String, String, bool)> = Vec::new();
    let mut cur_inc_other_keys = false;

    let flush_user_section = |sec: &str,
                              in_managed: bool,
                              sec_start: usize,
                              sec_end: usize,
                              has_other: bool,
                              ne_lines: &mut Vec<usize>,
                              out_ranges: &mut Vec<LineRange>| {
        if sec == "user" && !in_managed && !ne_lines.is_empty() {
            if !has_other {
                out_ranges.push(LineRange {
                    start: sec_start,
                    end: sec_end,
                });
            } else {
                for &ln in ne_lines.iter() {
                    out_ranges.push(LineRange { start: ln, end: ln });
                }
            }
        }
        ne_lines.clear();
    };

    let mut global_user = DiscoveredGlobalUser::default();
    let mut has_any_global_user = false;
    let mut include_if_counter = 0usize;

    let flush_include_if_section = |sec_start: usize,
                                    after_managed: bool,
                                    has_other: bool,
                                    entries: &mut Vec<(usize, String, String, bool)>,
                                    counter: &mut usize,
                                    lines: &[&str],
                                    home_dir: &Path,
                                    out: &mut Vec<DiscoveredIncludeIf>| {
        let single_clean = entries.len() == 1 && !has_other;
        for (line_idx, cond, path_val, in_m) in entries.drain(..) {
            let expanded = expand_tilde(&path_val, home_dir);
            let target_path = if expanded.is_relative() {
                home_dir.join(expanded)
            } else {
                expanded
            };
            let id_info = read_safe_git_include(&target_path)
                .map(|txt| parse_identity_file(&txt))
                .unwrap_or_default();
            let (start_line, end_line, raw_text) = if single_clean {
                (sec_start, line_idx, lines[sec_start..=line_idx].join("\n"))
            } else {
                (line_idx, line_idx, lines[line_idx].to_string())
            };
            out.push(DiscoveredIncludeIf {
                id: format!("inc-{}-{}", *counter, start_line),
                condition: cond,
                path: path_val,
                resolved_name: id_info.name,
                resolved_email: id_info.email,
                resolved_ssh_command: id_info.ssh_command,
                resolved_signing_key: id_info.signing_key,
                resolved_gpg_sign: id_info.gpg_sign,
                resolved_gpg_format_ssh: id_info.gpg_format_ssh,
                in_managed_block: in_m,
                after_managed_block: after_managed,
                line_range: LineRange {
                    start: start_line,
                    end: end_line,
                },
                raw_text,
            });
            *counter += 1;
        }
    };

    for (idx, line) in lines.iter().enumerate() {
        if Some(idx) == split.start_line || Some(idx) == split.end_line {
            flush_user_section(
                &cur_section,
                cur_sec_in_managed,
                cur_sec_start,
                cur_user_end,
                cur_user_other_keys,
                &mut cur_user_name_email_lines,
                &mut result.external_global_user_line_ranges,
            );
            flush_include_if_section(
                cur_sec_start,
                cur_sec_after_managed,
                cur_inc_other_keys,
                &mut cur_inc_entries,
                &mut include_if_counter,
                &lines,
                home_dir,
                &mut result.include_ifs,
            );
            cur_section.clear();
            cur_sub = None;
            cur_inc_other_keys = false;
            continue;
        }

        if let Some((sec, sub)) = parse_ini_section_header(line) {
            flush_user_section(
                &cur_section,
                cur_sec_in_managed,
                cur_sec_start,
                cur_user_end,
                cur_user_other_keys,
                &mut cur_user_name_email_lines,
                &mut result.external_global_user_line_ranges,
            );
            flush_include_if_section(
                cur_sec_start,
                cur_sec_after_managed,
                cur_inc_other_keys,
                &mut cur_inc_entries,
                &mut include_if_counter,
                &lines,
                home_dir,
                &mut result.include_ifs,
            );
            cur_section = sec;
            cur_sub = sub;
            cur_sec_start = idx;
            cur_user_end = idx;
            cur_sec_in_managed = is_in_managed(idx);
            cur_sec_after_managed = is_after_managed(idx);
            cur_user_other_keys = false;
            cur_inc_other_keys = false;
            if cur_section == "include" {
                result.other_include_count += 1;
            }
            continue;
        }

        if let Some((k, v)) = parse_ini_kv(line) {
            let in_m = is_in_managed(idx);
            if cur_section == "user" && cur_sub.is_none() {
                cur_user_end = idx;
                match k.as_str() {
                    "name" => {
                        global_user.name = Some(v);
                        global_user.in_managed_block = in_m;
                        has_any_global_user = true;
                        cur_user_name_email_lines.push(idx);
                    }
                    "email" => {
                        global_user.email = Some(v);
                        global_user.in_managed_block = in_m;
                        has_any_global_user = true;
                        cur_user_name_email_lines.push(idx);
                    }
                    "useconfigonly" => {
                        global_user.use_config_only = Some(v.eq_ignore_ascii_case("true"));
                        has_any_global_user = true;
                        cur_user_name_email_lines.push(idx);
                    }
                    _ => {
                        cur_user_other_keys = true;
                    }
                }
            } else if cur_section == "includeif" {
                if k == "path" {
                    if let Some(cond) = cur_sub.clone() {
                        cur_inc_entries.push((idx, cond, v, in_m));
                    }
                } else {
                    cur_inc_other_keys = true;
                }
            } else if cur_section == "url" && in_m && k == "insteadof" {
                if let Some(ref to_url) = cur_sub {
                    if !v.is_empty() && !to_url.is_empty() {
                        result.managed_instead_ofs.push((v, to_url.clone()));
                    }
                }
            }
        }
    }

    flush_user_section(
        &cur_section,
        cur_sec_in_managed,
        cur_sec_start,
        cur_user_end,
        cur_user_other_keys,
        &mut cur_user_name_email_lines,
        &mut result.external_global_user_line_ranges,
    );
    flush_include_if_section(
        cur_sec_start,
        cur_sec_after_managed,
        cur_inc_other_keys,
        &mut cur_inc_entries,
        &mut include_if_counter,
        &lines,
        home_dir,
        &mut result.include_ifs,
    );

    if has_any_global_user {
        result.global_user = Some(global_user);
    }

    result
}

/// Extract hostnames referenced inside `hasconfig:remote.*.url:...` patterns.
pub fn extract_host_from_remote_pattern(condition: &str) -> Option<String> {
    let url = condition.strip_prefix("hasconfig:remote.*.url:")?;
    extract_host_from_git_url(url)
}

pub fn extract_host_from_git_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if let Some(rest) = trimmed
        .strip_prefix("ssh://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("git://"))
    {
        let authority = rest.split('/').next()?;
        let host_port = authority.rsplit('@').next()?;
        if host_port.starts_with('[') {
            let end = host_port.find(']')?;
            return Some(host_port[1..end].to_lowercase());
        }
        let host = host_port.split(':').next()?;
        if !host.is_empty() && !host.contains('*') {
            return Some(host.to_lowercase());
        }
        return None;
    }

    // SCP-like syntax: git@github.com:org/repo.git
    if let Some(at_pos) = trimmed.find('@') {
        let after_at = &trimmed[at_pos + 1..];
        let colon_pos = after_at.find(':')?;
        let host = &after_at[..colon_pos];
        if !host.is_empty() && !host.contains('/') && !host.contains('*') {
            return Some(host.to_lowercase());
        }
    }
    None
}

pub fn sanitize_profile_id(raw: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in raw.trim().to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
            last_dash = false;
        } else if (ch == '-' || ch == '.' || ch == ' ' || ch == '/') && !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "profile".to_string()
    } else {
        trimmed
    }
}

fn parse_managed_profile_comment(comment: &str) -> Option<(String, Option<String>)> {
    let rest = comment.strip_prefix("# SSHift profile:")?.trim();
    if let Some((id_part, name_part)) = rest.split_once(" (") {
        let pid = sanitize_profile_id(id_part.trim());
        let trimmed_name = name_part.trim();
        let clean_name = trimmed_name
            .strip_suffix(')')
            .unwrap_or(trimmed_name)
            .trim();
        Some((
            pid,
            (!clean_name.is_empty()).then(|| clean_name.to_string()),
        ))
    } else if !rest.is_empty() {
        Some((sanitize_profile_id(rest), None))
    } else {
        None
    }
}

fn split_shell_words_simple(input: &str) -> Vec<String> {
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

struct ParsedSshCmdFields {
    key_path: String,
    port: u16,
    proxy_jump: Option<String>,
    proxy_command: Option<String>,
    add_keys_to_agent: bool,
    use_keychain: bool,
}

fn parse_ssh_command_fields(cmd: &str) -> ParsedSshCmdFields {
    let tokens = split_shell_words_simple(cmd);
    let mut out = ParsedSshCmdFields {
        key_path: String::new(),
        port: 22,
        proxy_jump: None,
        proxy_command: None,
        add_keys_to_agent: false,
        use_keychain: false,
    };
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok == "-i" {
            if let Some(val) = tokens.get(i + 1) {
                out.key_path = val.clone();
                i += 2;
                continue;
            }
        } else if let Some(rest) = tok.strip_prefix("-i") {
            if !rest.is_empty() {
                out.key_path = rest.to_string();
                i += 1;
                continue;
            }
        } else if tok == "-p" {
            if let Some(val) = tokens.get(i + 1) {
                if let Ok(p) = val.parse::<u16>() {
                    if p != 0 {
                        out.port = p;
                    }
                }
                i += 2;
                continue;
            }
        } else if let Some(rest) = tok.strip_prefix("-p") {
            if let Ok(p) = rest.parse::<u16>() {
                if p != 0 {
                    out.port = p;
                }
                i += 1;
                continue;
            }
        } else if tok == "-o" {
            if let Some(opt) = tokens.get(i + 1) {
                if let Some((k, v)) = opt.split_once('=') {
                    match k.trim().to_ascii_lowercase().as_str() {
                        "proxyjump" if !v.trim().is_empty() => {
                            out.proxy_jump = Some(v.trim().to_string());
                        }
                        "proxycommand" if !v.trim().is_empty() => {
                            out.proxy_command = Some(v.trim().to_string());
                        }
                        "addkeystoagent" => {
                            out.add_keys_to_agent = v.trim().eq_ignore_ascii_case("yes");
                        }
                        "usekeychain" => {
                            out.use_keychain = v.trim().eq_ignore_ascii_case("yes");
                        }
                        _ => {}
                    }
                }
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    out
}

enum RecoveredRemotePat {
    AllHost {
        host: String,
        port: Option<u16>,
        proto: Protocol,
    },
    OwnerGroup {
        host: String,
        port: Option<u16>,
        owner: String,
        proto: Protocol,
    },
    SingleRepo {
        host: String,
        port: Option<u16>,
        repo: String,
        proto: Protocol,
    },
    Custom(String),
}

fn parse_managed_remote_url_pattern(pat: &str) -> RecoveredRemotePat {
    let trimmed = pat.trim();
    let (proto, host, port, path_part) = if let Some(rest) = trimmed.strip_prefix("ssh://") {
        let Some((authority, path)) = rest.split_once('/') else {
            return RecoveredRemotePat::Custom(trimmed.to_string());
        };
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        let (h, p) = if host_port.starts_with('[') {
            match host_port.find(']') {
                Some(end) => (
                    &host_port[1..end],
                    host_port[end + 1..]
                        .strip_prefix(':')
                        .and_then(|s| s.parse::<u16>().ok()),
                ),
                None => return RecoveredRemotePat::Custom(trimmed.to_string()),
            }
        } else if let Some((h, ps)) = host_port.rsplit_once(':') {
            (h, ps.parse::<u16>().ok())
        } else {
            (host_port, None)
        };
        (Protocol::Ssh, h.to_string(), p, path)
    } else if let Some(rest) = trimmed.strip_prefix("https://") {
        let Some((authority, path)) = rest.split_once('/') else {
            return RecoveredRemotePat::Custom(trimmed.to_string());
        };
        let host_port = authority.rsplit('@').next().unwrap_or(authority);
        let (h, p) = if let Some((h, ps)) = host_port.rsplit_once(':') {
            (h, ps.parse::<u16>().ok())
        } else {
            (host_port, None)
        };
        (Protocol::Https, h.to_string(), p, path)
    } else if let Some(at_pos) = trimmed.find('@') {
        let after_at = &trimmed[at_pos + 1..];
        let Some((h, path)) = after_at.split_once(':') else {
            return RecoveredRemotePat::Custom(trimmed.to_string());
        };
        if h.contains('/') || h.contains('*') {
            return RecoveredRemotePat::Custom(trimmed.to_string());
        }
        (Protocol::Scp, h.to_string(), None, path)
    } else {
        return RecoveredRemotePat::Custom(trimmed.to_string());
    };

    if host.is_empty() || host.contains('*') {
        return RecoveredRemotePat::Custom(trimmed.to_string());
    }

    if path_part == "**" || path_part == "*/**" {
        return RecoveredRemotePat::AllHost { host, port, proto };
    }
    if let Some(owner_raw) = path_part.strip_suffix("/**") {
        let owner = owner_raw.trim_matches('/');
        if !owner.is_empty() && !owner.contains(['*', '?', '[']) {
            return RecoveredRemotePat::OwnerGroup {
                host,
                port,
                owner: owner.to_string(),
                proto,
            };
        }
    }
    if !path_part.is_empty() && !path_part.contains(['*', '?', '[']) {
        let clean = path_part.trim_matches('/');
        let repo = clean.strip_suffix(".git").unwrap_or(clean);
        if !repo.is_empty() && repo.contains('/') {
            return RecoveredRemotePat::SingleRepo {
                host,
                port,
                repo: repo.to_string(),
                proto,
            };
        }
    }
    RecoveredRemotePat::Custom(trimmed.to_string())
}

fn push_unique_protocol(list: &mut Vec<Protocol>, proto: Protocol) {
    if !list.contains(&proto) {
        list.push(proto);
    }
}

fn has_matching_instead_of(
    instead_ofs: &[(String, String)],
    ep: &SshEndpoint,
    kind: ScopeKind,
    value: &str,
) -> bool {
    let hn = ep.hostname.trim().to_ascii_lowercase();
    if hn.is_empty() || ep.aliases.is_empty() {
        return false;
    }
    let val_low = value.trim().trim_matches('/').to_ascii_lowercase();
    let suffix = match kind {
        ScopeKind::OwnerGroup => format!("{val_low}/"),
        ScopeKind::SingleRepo => format!("{val_low}.git"),
        _ => return false,
    };
    instead_ofs.iter().any(|(from, to)| {
        let from_low = from.to_ascii_lowercase();
        let to_low = to.to_ascii_lowercase();
        let from_has_host = from_low.contains(&format!("@{hn}:"))
            || from_low.contains(&format!("@{hn}/"));
        let to_has_alias = ep.aliases.iter().any(|a| {
            let al = a.trim().to_ascii_lowercase();
            !al.is_empty()
                && (to_low.contains(&format!("@{al}:")) || to_low.contains(&format!("@{al}/")))
        });
        from_has_host && to_has_alias && from_low.ends_with(&suffix)
    })
}

/// Reconstruct a best-effort ManagedConfig from existing SSHift managed blocks (Scenario D reinstall).
pub fn recover_managed_config(
    ssh_hosts: &[DiscoveredSshHost],
    parsed_git: &ParsedGitConfig,
) -> ManagedConfig {
    let mut profiles_map: BTreeMap<String, Profile> = BTreeMap::new();
    let mut profile_remote_pats: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut profile_ssh_cmds: BTreeMap<String, String> = BTreeMap::new();
    let mut color_idx = 0usize;

    for inc in parsed_git.include_ifs.iter().filter(|i| i.in_managed_block) {
        let file_stem = Path::new(&inc.path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "default".to_string());
        let profile_id = sanitize_profile_id(&file_stem);

        let entry = profiles_map.entry(profile_id.clone()).or_insert_with(|| {
            let color = PROFILE_PALETTE[color_idx % PROFILE_PALETTE.len()].to_string();
            color_idx += 1;
            let route_strategy = if inc.resolved_ssh_command.is_some() {
                RouteStrategy::SshCommand
            } else {
                RouteStrategy::SshAlias
            };
            let sign_commits = inc.resolved_gpg_sign && inc.resolved_gpg_format_ssh;
            Profile {
                id: profile_id.clone(),
                name: profile_id.replace('-', " "),
                color,
                git_user_name: inc.resolved_name.clone().unwrap_or_default(),
                git_user_email: inc.resolved_email.clone().unwrap_or_default(),
                route_strategy,
                enabled: true,
                endpoints: Vec::new(),
                scopes: Vec::new(),
                sign_commits,
                signing_key_path: if sign_commits {
                    inc.resolved_signing_key.clone()
                } else {
                    None
                },
                notes: None,
            }
        });

        if let Some(ref ssh_cmd) = inc.resolved_ssh_command {
            profile_ssh_cmds
                .entry(profile_id.clone())
                .or_insert_with(|| ssh_cmd.clone());
        }

        if let Some(dir) = inc
            .condition
            .strip_prefix("gitdir/i:")
            .or_else(|| inc.condition.strip_prefix("gitdir:"))
        {
            if let Some(existing_dir_scope) = entry
                .scopes
                .iter_mut()
                .find(|s| s.kind == ScopeKind::Gitdir && s.endpoint_id.is_none())
            {
                if !existing_dir_scope.values.iter().any(|v| v == dir) {
                    existing_dir_scope.values.push(dir.to_string());
                }
            } else {
                entry.scopes.push(MatchScope {
                    id: format!("scope-dir-{}", entry.scopes.len() + 1),
                    endpoint_id: None,
                    kind: ScopeKind::Gitdir,
                    values: vec![dir.to_string()],
                    protocols: vec![],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                });
            }
        } else if let Some(pat) = inc.condition.strip_prefix("hasconfig:remote.*.url:") {
            profile_remote_pats
                .entry(profile_id.clone())
                .or_default()
                .push(pat.to_string());
        }
    }

    // Attach managed SSH host blocks to matching profiles, or recover standalone SSH hosts.
    let mut recovered_ssh_hosts: Vec<crate::models::SshHost> = Vec::new();
    for (idx, h) in ssh_hosts.iter().filter(|h| h.in_managed_block).enumerate() {
        let hostname = h
            .hostname
            .clone()
            .unwrap_or_else(|| h.patterns.first().cloned().unwrap_or_default());
        let is_default_host = h.patterns.iter().any(|p| p.eq_ignore_ascii_case(&hostname));
        let aliases: Vec<String> = h
            .patterns
            .iter()
            .filter(|p| !p.eq_ignore_ascii_case(&hostname))
            .cloned()
            .collect();
        let key_path = h.identity_files.first().cloned().unwrap_or_default();
        let key_id = Path::new(&key_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let explicit_server_host = h
            .managed_comment
            .as_deref()
            .is_some_and(|c| c.starts_with("# SSHift host:"));
        if explicit_server_host {
            let alias = h
                .patterns
                .first()
                .cloned()
                .unwrap_or_else(|| hostname.clone());
            let (host_id, host_name) = h
                .managed_comment
                .as_deref()
                .and_then(|c| c.strip_prefix("# SSHift host:"))
                .map(|rest| {
                    let trimmed = rest.trim();
                    if let Some((id_part, name_part)) = trimmed.split_once(" (") {
                        let trimmed_name = name_part.trim();
                        let clean_name = trimmed_name
                            .strip_suffix(')')
                            .unwrap_or(trimmed_name)
                            .trim();
                        (
                            if id_part.trim().is_empty() {
                                format!("host-rec-{}", idx + 1)
                            } else {
                                id_part.trim().to_string()
                            },
                            if clean_name.is_empty() {
                                alias.clone()
                            } else {
                                clean_name.to_string()
                            },
                        )
                    } else {
                        (format!("host-rec-{}", idx + 1), alias.clone())
                    }
                })
                .unwrap_or_else(|| (format!("host-rec-{}", idx + 1), alias.clone()));
            recovered_ssh_hosts.push(crate::models::SshHost {
                id: host_id,
                name: host_name,
                alias,
                hostname,
                port: h.port,
                user: h.user.clone().unwrap_or_else(|| "root".to_string()),
                key_id,
                key_path,
                identities_only: h.identities_only,
                use_keychain: h.use_keychain,
                add_keys_to_agent: h.add_keys_to_agent,
                server_alive_interval: h.server_alive_interval,
                proxy_jump: h.proxy_jump.clone(),
                proxy_command: h.proxy_command.clone(),
                notes: None,
                enabled: true,
            });
            continue;
        }

        let endpoint = SshEndpoint {
            id: format!("ep-rec-{}", idx + 1),
            key_id,
            key_path,
            platform: h.platform_guess,
            hostname: hostname.clone(),
            port: h.port,
            user: h.user.clone().unwrap_or_else(|| "git".to_string()),
            aliases: aliases.clone(),
            is_default_host,
            identities_only: h.identities_only,
            use_keychain: h.use_keychain,
            add_keys_to_agent: h.add_keys_to_agent,
            proxy_jump: h.proxy_jump.clone(),
            proxy_command: h.proxy_command.clone(),
            custom_key_settings_url: None,
        };

        // 1. Prefer authoritative `# SSHift profile: <id> (<name>)` comment
        if let Some((comment_pid, comment_name)) = h
            .managed_comment
            .as_deref()
            .and_then(parse_managed_profile_comment)
        {
            let entry = profiles_map.entry(comment_pid.clone()).or_insert_with(|| {
                let color = PROFILE_PALETTE[color_idx % PROFILE_PALETTE.len()].to_string();
                color_idx += 1;
                Profile {
                    id: comment_pid.clone(),
                    name: comment_name
                        .clone()
                        .unwrap_or_else(|| comment_pid.replace('-', " ")),
                    color,
                    git_user_name: String::new(),
                    git_user_email: String::new(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: Vec::new(),
                    scopes: Vec::new(),
                    sign_commits: false,
                    signing_key_path: None,
                    notes: None,
                }
            });
            if let Some(ref nice_name) = comment_name {
                entry.name = nice_name.clone();
            }
            entry.endpoints.push(endpoint);
            continue;
        }

        // 2. Fallback: match profile by distinct alias first before shared hostname
        let match_by = |predicate: &dyn Fn(&str) -> bool| -> Option<String> {
            parsed_git
                .include_ifs
                .iter()
                .filter(|i| i.in_managed_block)
                .find_map(|i| {
                    let ref_host = extract_host_from_remote_pattern(&i.condition)?;
                    if predicate(&ref_host) {
                        Path::new(&i.path)
                            .file_name()
                            .map(|n| sanitize_profile_id(&n.to_string_lossy()))
                    } else {
                        None
                    }
                })
        };
        let matched_pid =
            match_by(&|ref_host| aliases.iter().any(|a| a.eq_ignore_ascii_case(ref_host)))
                .or_else(|| match_by(&|ref_host| ref_host.eq_ignore_ascii_case(&hostname)));

        if let Some(pid) = matched_pid {
            if let Some(prof) = profiles_map.get_mut(&pid) {
                prof.endpoints.push(endpoint);
                continue;
            }
        }

        let pid = sanitize_profile_id(aliases.first().map(|s| s.as_str()).unwrap_or(&hostname));
        let entry = profiles_map.entry(pid.clone()).or_insert_with(|| {
            let color = PROFILE_PALETTE[color_idx % PROFILE_PALETTE.len()].to_string();
            color_idx += 1;
            Profile {
                id: pid.clone(),
                name: pid.clone(),
                color,
                git_user_name: String::new(),
                git_user_email: String::new(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: Vec::new(),
                scopes: Vec::new(),
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            }
        });
        entry.endpoints.push(endpoint);
    }

    // 3. Synthesize endpoints for `core.sshCommand` profiles that emitted no `~/.ssh/config` block
    let mut synth_ep_counter = 1usize;
    for (pid, prof) in profiles_map.iter_mut() {
        if prof.route_strategy == RouteStrategy::SshCommand && prof.endpoints.is_empty() {
            if let Some(ssh_cmd) = profile_ssh_cmds.get(pid) {
                let fields = parse_ssh_command_fields(ssh_cmd);
                let inferred_host = profile_remote_pats
                    .get(pid)
                    .and_then(|pats| pats.iter().find_map(|p| extract_host_from_git_url(p)))
                    .unwrap_or_default();
                let key_id = Path::new(&fields.key_path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                prof.endpoints.push(SshEndpoint {
                    id: format!("ep-rec-cmd-{synth_ep_counter}"),
                    key_id,
                    key_path: fields.key_path,
                    platform: guess_platform(&inferred_host, &[]),
                    hostname: inferred_host,
                    port: fields.port,
                    user: "git".to_string(),
                    aliases: Vec::new(),
                    is_default_host: false,
                    identities_only: true,
                    use_keychain: fields.use_keychain,
                    add_keys_to_agent: fields.add_keys_to_agent,
                    proxy_jump: fields.proxy_jump,
                    proxy_command: fields.proxy_command,
                    custom_key_settings_url: None,
                });
                synth_ep_counter += 1;
            }
        }
    }

    // 4. Reconstruct `hasconfig:remote.*.url:` scopes (AllHost / AliasOnly / OwnerGroup / SingleRepo)
    //    or preserve unmatched patterns as `custom_rules`.
    let mut custom_rules: Vec<CustomRule> = Vec::new();
    let mut custom_rule_counter = 1usize;

    for (pid, prof) in profiles_map.iter_mut() {
        let mut had_any_remote_pat = false;
        if let Some(pats) = profile_remote_pats.get(pid) {
            had_any_remote_pat = !pats.is_empty();
            // Track reconstructed scopes keyed by endpoint index
            struct EndpointScopeAcc {
                all_host_protos: Vec<Protocol>,
                all_host_matched_hostname: bool,
                all_host_matched_alias: bool,
                owners: BTreeMap<String, (String, bool)>,
                owner_protos: Vec<Protocol>,
                repos: BTreeMap<String, (String, bool)>,
                repo_protos: Vec<Protocol>,
            }
            let mut per_ep: BTreeMap<usize, EndpointScopeAcc> = BTreeMap::new();

            let find_ep_idx = |host: &str, port: Option<u16>, eps: &[SshEndpoint]| -> Option<usize> {
                // Prefer exact alias match first, then hostname+port, then hostname
                eps.iter()
                    .position(|e| e.aliases.iter().any(|a| a.eq_ignore_ascii_case(host)))
                    .or_else(|| {
                        port.and_then(|p| {
                            eps.iter()
                                .position(|e| e.hostname.eq_ignore_ascii_case(host) && e.port == p)
                        })
                    })
                    .or_else(|| {
                        eps.iter()
                            .position(|e| e.hostname.eq_ignore_ascii_case(host))
                    })
            };

            let insert_case_folded =
                |map: &mut BTreeMap<String, (String, bool)>, raw_val: &str| {
                    let key = raw_val.to_lowercase();
                    map.entry(key)
                        .and_modify(|(canonical, ci)| {
                            if canonical != raw_val {
                                *ci = true;
                                // Prefer the mixed-case variant as the primary value
                                if canonical.chars().all(|c| !c.is_uppercase())
                                    && raw_val.chars().any(|c| c.is_uppercase())
                                {
                                    *canonical = raw_val.to_string();
                                }
                            }
                        })
                        .or_insert_with(|| (raw_val.to_string(), false));
                };

            for raw_pat in pats {
                match parse_managed_remote_url_pattern(raw_pat) {
                    RecoveredRemotePat::AllHost { host, port, proto } => {
                        if let Some(ep_idx) = find_ep_idx(&host, port, &prof.endpoints) {
                            let ep = &prof.endpoints[ep_idx];
                            let acc = per_ep.entry(ep_idx).or_insert_with(|| EndpointScopeAcc {
                                all_host_protos: Vec::new(),
                                all_host_matched_hostname: false,
                                all_host_matched_alias: false,
                                owners: BTreeMap::new(),
                                owner_protos: Vec::new(),
                                repos: BTreeMap::new(),
                                repo_protos: Vec::new(),
                            });
                            push_unique_protocol(&mut acc.all_host_protos, proto);
                            if ep.hostname.eq_ignore_ascii_case(&host) {
                                acc.all_host_matched_hostname = true;
                            }
                            if ep.aliases.iter().any(|a| a.eq_ignore_ascii_case(&host)) {
                                acc.all_host_matched_alias = true;
                            }
                        } else {
                            custom_rules.push(CustomRule {
                                id: format!("cr-rec-{custom_rule_counter}"),
                                profile_id: prof.id.clone(),
                                kind: RuleKind::RemoteUrl,
                                pattern: raw_pat.clone(),
                                enabled: true,
                            });
                            custom_rule_counter += 1;
                        }
                    }
                    RecoveredRemotePat::OwnerGroup {
                        host,
                        port,
                        owner,
                        proto,
                    } => {
                        if let Some(ep_idx) = find_ep_idx(&host, port, &prof.endpoints) {
                            let acc = per_ep.entry(ep_idx).or_insert_with(|| EndpointScopeAcc {
                                all_host_protos: Vec::new(),
                                all_host_matched_hostname: false,
                                all_host_matched_alias: false,
                                owners: BTreeMap::new(),
                                owner_protos: Vec::new(),
                                repos: BTreeMap::new(),
                                repo_protos: Vec::new(),
                            });
                            insert_case_folded(&mut acc.owners, &owner);
                            push_unique_protocol(&mut acc.owner_protos, proto);
                        } else {
                            custom_rules.push(CustomRule {
                                id: format!("cr-rec-{custom_rule_counter}"),
                                profile_id: prof.id.clone(),
                                kind: RuleKind::RemoteUrl,
                                pattern: raw_pat.clone(),
                                enabled: true,
                            });
                            custom_rule_counter += 1;
                        }
                    }
                    RecoveredRemotePat::SingleRepo {
                        host,
                        port,
                        repo,
                        proto,
                    } => {
                        if let Some(ep_idx) = find_ep_idx(&host, port, &prof.endpoints) {
                            let acc = per_ep.entry(ep_idx).or_insert_with(|| EndpointScopeAcc {
                                all_host_protos: Vec::new(),
                                all_host_matched_hostname: false,
                                all_host_matched_alias: false,
                                owners: BTreeMap::new(),
                                owner_protos: Vec::new(),
                                repos: BTreeMap::new(),
                                repo_protos: Vec::new(),
                            });
                            insert_case_folded(&mut acc.repos, &repo);
                            push_unique_protocol(&mut acc.repo_protos, proto);
                        } else {
                            custom_rules.push(CustomRule {
                                id: format!("cr-rec-{custom_rule_counter}"),
                                profile_id: prof.id.clone(),
                                kind: RuleKind::RemoteUrl,
                                pattern: raw_pat.clone(),
                                enabled: true,
                            });
                            custom_rule_counter += 1;
                        }
                    }
                    RecoveredRemotePat::Custom(pat_str) => {
                        custom_rules.push(CustomRule {
                            id: format!("cr-rec-{custom_rule_counter}"),
                            profile_id: prof.id.clone(),
                            kind: RuleKind::RemoteUrl,
                            pattern: pat_str,
                            enabled: true,
                        });
                        custom_rule_counter += 1;
                    }
                }
            }

            for (ep_idx, acc) in per_ep {
                let ep = &prof.endpoints[ep_idx];
                let ep_id = ep.id.clone();
                if !acc.all_host_protos.is_empty() {
                    let kind = if acc.all_host_matched_alias
                        && !acc.all_host_matched_hostname
                        && ep.is_default_host
                    {
                        ScopeKind::AliasOnly
                    } else {
                        ScopeKind::AllHost
                    };
                    prof.scopes.push(MatchScope {
                        id: format!("scope-host-{}", prof.scopes.len() + 1),
                        endpoint_id: Some(ep_id.clone()),
                        kind,
                        values: Vec::new(),
                        protocols: acc.all_host_protos,
                        case_insensitive_variants: false,
                        auto_rewrite_url: false,
                        enabled: true,
                    });
                }
                if !acc.owners.is_empty() {
                    let values: Vec<String> = acc.owners.values().map(|(v, _)| v.clone()).collect();
                    let ci = acc.owners.values().any(|(_, c)| *c);
                    let auto_rewrite = values.iter().any(|v| {
                        has_matching_instead_of(
                            &parsed_git.managed_instead_ofs,
                            ep,
                            ScopeKind::OwnerGroup,
                            v,
                        )
                    });
                    prof.scopes.push(MatchScope {
                        id: format!("scope-owner-{}", prof.scopes.len() + 1),
                        endpoint_id: Some(ep_id.clone()),
                        kind: ScopeKind::OwnerGroup,
                        values,
                        protocols: acc.owner_protos,
                        case_insensitive_variants: ci,
                        auto_rewrite_url: auto_rewrite,
                        enabled: true,
                    });
                }
                if !acc.repos.is_empty() {
                    let values: Vec<String> = acc.repos.values().map(|(v, _)| v.clone()).collect();
                    let ci = acc.repos.values().any(|(_, c)| *c);
                    let auto_rewrite = values.iter().any(|v| {
                        has_matching_instead_of(
                            &parsed_git.managed_instead_ofs,
                            ep,
                            ScopeKind::SingleRepo,
                            v,
                        )
                    });
                    prof.scopes.push(MatchScope {
                        id: format!("scope-repo-{}", prof.scopes.len() + 1),
                        endpoint_id: Some(ep_id),
                        kind: ScopeKind::SingleRepo,
                        values,
                        protocols: acc.repo_protos,
                        case_insensitive_variants: ci,
                        auto_rewrite_url: auto_rewrite,
                        enabled: true,
                    });
                }
            }
        }

        // Only synthesize fallback AllHost scopes when a recovered SSH-only profile has no rules at all
        if !had_any_remote_pat && prof.scopes.is_empty() && !prof.endpoints.is_empty() {
            let ep_ids: Vec<String> = prof.endpoints.iter().map(|e| e.id.clone()).collect();
            for ep_id in ep_ids {
                prof.scopes.push(MatchScope {
                    id: format!("scope-host-{}", prof.scopes.len() + 1),
                    endpoint_id: Some(ep_id),
                    kind: ScopeKind::AllHost,
                    values: Vec::new(),
                    protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                });
            }
        }
    }

    let protection_mode = match &parsed_git.global_user {
        Some(gu) if gu.use_config_only == Some(true) => ProtectionMode::Strict,
        Some(gu) if gu.name.is_some() || gu.email.is_some() => ProtectionMode::DefaultFallback,
        _ => ProtectionMode::Strict,
    };

    let profiles: Vec<Profile> = profiles_map.into_values().collect();
    let managed_profile_ids = profiles.iter().map(|p| p.id.clone()).collect();
    let default_profile_id = if protection_mode == ProtectionMode::DefaultFallback {
        parsed_git
            .global_user
            .as_ref()
            .and_then(|gu| gu.email.as_deref())
            .and_then(|em| {
                profiles
                    .iter()
                    .find(|p| p.git_user_email.eq_ignore_ascii_case(em))
                    .map(|p| p.id.clone())
            })
            .or_else(|| profiles.first().map(|p| p.id.clone()))
    } else {
        None
    };

    ManagedConfig {
        protection_mode,
        default_profile_id,
        profiles,
        custom_rules,
        managed_profile_ids,
        disabled_rule_conditions: Vec::new(),
        rule_order: Vec::new(),
        ssh_hosts: recovered_ssh_hosts,
        key_purposes: BTreeMap::new(),
    }
}

/// Strictly read-only first-launch probe classifying the machine into Scenario A / B / C / D.
pub fn discover_environment(
    ssh_config_content: Option<&str>,
    gitconfig_content: Option<&str>,
    home_dir: &Path,
    key_count: usize,
) -> DiscoveryReport {
    let ssh_text = ssh_config_content.unwrap_or("");
    let git_text = gitconfig_content.unwrap_or("");

    let ssh_split = split_managed_block(ssh_text);
    let git_split = split_managed_block(git_text);

    let parsed_git = parse_gitconfig(git_text, home_dir);
    let include_if_hosts: HashSet<String> = parsed_git
        .include_ifs
        .iter()
        .filter_map(|inc| extract_host_from_remote_pattern(&inc.condition))
        .collect();

    let ssh_hosts = parse_ssh_config(ssh_text, &include_if_hosts);
    let git_host_count = ssh_hosts
        .iter()
        .filter(|h| h.category == SshHostCategory::GitHost)
        .count();
    let non_git_host_count = ssh_hosts
        .iter()
        .filter(|h| h.category == SshHostCategory::NonGitHost)
        .count();

    let has_managed = ssh_split.has_block || git_split.has_block;
    let has_global_identity = parsed_git
        .global_user
        .as_ref()
        .is_some_and(|u| u.name.is_some() || u.email.is_some());

    let scenario = if has_managed {
        OnboardingScenario::AlreadyManaged
    } else if !parsed_git.include_ifs.is_empty()
        || parsed_git.other_include_count > 0
        || git_host_count > 0
        || non_git_host_count > 0
    {
        OnboardingScenario::ComplexExisting
    } else if has_global_identity {
        OnboardingScenario::SingleGlobal
    } else {
        OnboardingScenario::Blank
    };

    let recovered_config = if has_managed {
        Some(recover_managed_config(&ssh_hosts, &parsed_git))
    } else {
        None
    };

    DiscoveryReport {
        scenario,
        ssh_config_exists: ssh_config_content.is_some(),
        gitconfig_exists: gitconfig_content.is_some(),
        has_ssh_managed_block: ssh_split.has_block,
        has_git_managed_block: git_split.has_block,
        global_user: parsed_git.global_user,
        ssh_hosts,
        git_host_count,
        non_git_host_count,
        include_ifs: parsed_git.include_ifs,
        key_count,
        other_include_count: parsed_git.other_include_count,
        recovered_config,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_git_and_non_git_hosts_accurately() {
        let ssh = r#"
Host bastion-prod
    HostName 10.0.0.10
    User root
    Port 2222

Host *
    ServerAliveInterval 60

Host github.com github-alice
    HostName github.com
    User git
    IdentityFile ~/.ssh/id_ed25519_alice
    IdentitiesOnly yes

Host gitlab-corp
    HostName 10.1.2.3
    Port 2000
    User git
    IdentityFile ~/.ssh/id_ed25519_work
"#;
        let hosts = parse_ssh_config(ssh, &HashSet::new());
        assert_eq!(hosts.len(), 4);
        assert_eq!(hosts[0].category, SshHostCategory::NonGitHost);
        assert_eq!(hosts[1].category, SshHostCategory::NonGitHost);
        assert_eq!(hosts[2].category, SshHostCategory::GitHost);
        assert_eq!(hosts[2].platform_guess, PlatformKind::Github);
        assert_eq!(hosts[3].category, SshHostCategory::GitHost);
        assert_eq!(hosts[3].port, 2000);
    }

    #[test]
    fn detects_all_four_onboarding_scenarios() {
        let tmp = PathBuf::from("/tmp/fake-home");

        // A: Blank
        let r_a = discover_environment(None, None, &tmp, 0);
        assert_eq!(r_a.scenario, OnboardingScenario::Blank);

        // B: Single global
        let r_b = discover_environment(None, Some("[user]\n\tname = Alice\n\temail = alice@example.com\n"), &tmp, 1);
        assert_eq!(r_b.scenario, OnboardingScenario::SingleGlobal);

        // C: Complex existing
        let r_c = discover_environment(
            Some("Host cloud\n  HostName 1.2.3.4\n  User ubuntu\n"),
            Some("[includeIf \"gitdir/i:~/work/\"]\n\tpath = ~/.gitconfig-work\n"),
            &tmp,
            2,
        );
        assert_eq!(r_c.scenario, OnboardingScenario::ComplexExisting);
        assert_eq!(r_c.non_git_host_count, 1);

        // D: Already managed
        let r_d = discover_environment(
            Some("# >>> SSHift managed start (do not edit manually) >>>\nHost github.com\n  HostName github.com\n  User git\n# <<< SSHift managed end <<<\n"),
            None,
            &tmp,
            1,
        );
        assert_eq!(r_d.scenario, OnboardingScenario::AlreadyManaged);
    }

    #[test]
    fn preserves_parentheses_in_recovered_ssh_host_names() {
        let ssh = "# >>> SSHift managed start (do not edit manually) >>>\n# SSHift host: host-db-1 (Prod DB (Tokyo))\nHost prod-db\n    HostName 10.0.0.5\n    User ubuntu\n# <<< SSHift managed end <<<\n";
        let report = discover_environment(Some(ssh), None, Path::new("/tmp/fake-home"), 0);
        let recovered = report.recovered_config.expect("expected recovered config");
        assert_eq!(recovered.ssh_hosts.len(), 1);
        assert_eq!(recovered.ssh_hosts[0].id, "host-db-1");
        assert_eq!(recovered.ssh_hosts[0].name, "Prod DB (Tokyo)");
        assert_eq!(recovered.ssh_hosts[0].alias, "prod-db");
    }

    #[test]
    fn recovers_full_scenario_d_scopes_signing_insteadof_ssh_command_and_gitdir_profiles() {
        use crate::core::generator::{
            compile_rules_with_home, generate_gitconfig_managed_inner, generate_identity_file,
            generate_ssh_managed_inner,
        };
        use crate::core::managed_block::upsert_managed_block;

        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path();
        let gd = home.join(".gitconfig.d");
        std::fs::create_dir_all(&gd).unwrap();

        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::DefaultFallback,
            default_profile_id: Some("work".to_string()),
            profiles: vec![
                Profile {
                    id: "personal".to_string(),
                    name: "Personal (Home)".to_string(),
                    color: "#3b82f6".to_string(),
                    git_user_name: "Alice".to_string(),
                    git_user_email: "alice@example.com".to_string(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-p".to_string(),
                        key_id: "id_ed25519_alice".to_string(),
                        key_path: "~/.ssh/id_ed25519_alice".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec![],
                        is_default_host: true,
                        identities_only: true,
                        use_keychain: false,
                        add_keys_to_agent: false,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-dir".to_string(),
                        endpoint_id: None,
                        kind: ScopeKind::Gitdir,
                        values: vec!["~/personal/".to_string()],
                        protocols: vec![],
                        case_insensitive_variants: false,
                        auto_rewrite_url: false,
                        enabled: true,
                    }],
                    sign_commits: true,
                    signing_key_path: Some("~/.ssh/id_ed25519_alice.pub".to_string()),
                    notes: None,
                },
                Profile {
                    id: "work".to_string(),
                    name: "Work Org".to_string(),
                    color: "#10b981".to_string(),
                    git_user_name: "Alice Work".to_string(),
                    git_user_email: "alice@corp.example.com".to_string(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-w".to_string(),
                        key_id: "id_ed25519_work".to_string(),
                        key_path: "~/.ssh/id_ed25519_work".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec!["github-work".to_string()],
                        is_default_host: false,
                        identities_only: true,
                        use_keychain: false,
                        add_keys_to_agent: false,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-org".to_string(),
                        endpoint_id: Some("ep-w".to_string()),
                        kind: ScopeKind::OwnerGroup,
                        values: vec!["AcmeOrg".to_string()],
                        protocols: vec![Protocol::Scp, Protocol::Ssh],
                        case_insensitive_variants: true,
                        auto_rewrite_url: true,
                        enabled: true,
                    }],
                    sign_commits: false,
                    signing_key_path: None,
                    notes: None,
                },
                Profile {
                    id: "cmd".to_string(),
                    name: "Cmd Repo".to_string(),
                    color: "#8b5cf6".to_string(),
                    git_user_name: "Carol".to_string(),
                    git_user_email: "carol@example.com".to_string(),
                    route_strategy: RouteStrategy::SshCommand,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-c".to_string(),
                        key_id: "id_ed25519_carol".to_string(),
                        key_path: "~/.ssh/id_ed25519_carol".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec![],
                        is_default_host: false,
                        identities_only: true,
                        use_keychain: false,
                        add_keys_to_agent: false,
                        proxy_jump: Some("bastion".to_string()),
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-repo".to_string(),
                        endpoint_id: Some("ep-c".to_string()),
                        kind: ScopeKind::SingleRepo,
                        values: vec!["carol/secret".to_string()],
                        protocols: vec![Protocol::Scp],
                        case_insensitive_variants: false,
                        auto_rewrite_url: false,
                        enabled: true,
                    }],
                    sign_commits: false,
                    signing_key_path: None,
                    notes: None,
                },
            ],
            ..Default::default()
        };

        for p in &cfg.profiles {
            std::fs::write(gd.join(&p.id), generate_identity_file(p)).unwrap();
        }
        let rules = compile_rules_with_home(&cfg, Some(home));
        let ssh_full = upsert_managed_block("", &generate_ssh_managed_inner(&cfg)).unwrap();
        let git_full = upsert_managed_block("", &generate_gitconfig_managed_inner(&cfg, &rules)).unwrap();

        let report = discover_environment(Some(&ssh_full), Some(&git_full), home, 3);
        let rec = report.recovered_config.expect("expected Scenario D recovery");

        // Must have exact 3 profiles (no duplicate empty profile spawned for gitdir-only `personal`)
        assert_eq!(rec.profiles.len(), 3);
        assert_eq!(rec.protection_mode, ProtectionMode::DefaultFallback);
        assert_eq!(rec.default_profile_id.as_deref(), Some("work"));

        let rec_p = rec.profiles.iter().find(|p| p.id == "personal").unwrap();
        assert_eq!(rec_p.name, "Personal (Home)");
        assert_eq!(rec_p.endpoints.len(), 1);
        assert!(rec_p.sign_commits);
        assert_eq!(
            rec_p.signing_key_path.as_deref(),
            Some("~/.ssh/id_ed25519_alice.pub")
        );
        assert!(rec_p.scopes.iter().any(|s| s.kind == ScopeKind::Gitdir));
        assert!(!rec_p.scopes.iter().any(|s| s.kind == ScopeKind::AllHost));

        let rec_w = rec.profiles.iter().find(|p| p.id == "work").unwrap();
        assert_eq!(rec_w.name, "Work Org");
        let owner_sc = rec_w
            .scopes
            .iter()
            .find(|s| s.kind == ScopeKind::OwnerGroup)
            .expect("expected OwnerGroup recovered");
        assert!(owner_sc.case_insensitive_variants);
        assert!(owner_sc.auto_rewrite_url);
        assert!(owner_sc.values.iter().any(|v| v == "AcmeOrg"));

        let rec_c = rec.profiles.iter().find(|p| p.id == "cmd").unwrap();
        assert_eq!(rec_c.route_strategy, RouteStrategy::SshCommand);
        assert_eq!(rec_c.endpoints.len(), 1);
        assert_eq!(rec_c.endpoints[0].key_path, "~/.ssh/id_ed25519_carol");
        assert_eq!(rec_c.endpoints[0].proxy_jump.as_deref(), Some("bastion"));
        assert!(rec_c.scopes.iter().any(|s| s.kind == ScopeKind::SingleRepo));
    }

    #[test]
    fn handles_multi_path_include_if_without_overlapping_header_ranges() {
        let git = "[includeIf \"gitdir:~/work/\"]\n\tpath = ~/.gitconfig-a\n\tpath = ~/.gitconfig-b\n";
        let parsed = parse_gitconfig(git, Path::new("/tmp/fake-home"));
        assert_eq!(parsed.include_ifs.len(), 2);
        // Each multi-path entry targets ONLY its own line, never the shared header or sibling
        assert_eq!(parsed.include_ifs[0].line_range, LineRange { start: 1, end: 1 });
        assert_eq!(parsed.include_ifs[1].line_range, LineRange { start: 2, end: 2 });
    }

    #[test]
    fn parses_ssh_config_include_match_multi_pattern_quoted_identity_and_malformed_lines() {
        let ssh = "\
Include config.d/*\r\n\
\r\n\
Host github.com github-work \"work alias\"\r\n\
    HostName=github.com # inline comment\r\n\
    User \"git\"\r\n\
    Port=2222\r\n\
    IdentityFile \"~/.ssh/my work key\"\r\n\
    IdentityFile ~/.ssh/id_backup\r\n\
    IdentitiesOnly yes\r\n\
    ProxyJump bastion-1\r\n\
    Include extra.conf\r\n\
\r\n\
Match host *.corp.internal exec \"true\"\r\n\
    User match-only-user\r\n\
    IdentityFile ~/.ssh/should_not_bleed\r\n\
\r\n\
Host prod-box\r\n\
    HostName 10.20.30.40\r\n\
    Port not-a-number\r\n\
    HostName\r\n\
    User deploy\r\n\
    ServerAliveInterval 45\r\n";

        let hosts = parse_ssh_config(ssh, &HashSet::new());
        assert_eq!(hosts.len(), 2);

        let gh = &hosts[0];
        assert_eq!(gh.patterns, vec!["github.com", "github-work", "work alias"]);
        assert_eq!(gh.hostname.as_deref(), Some("github.com"));
        assert_eq!(gh.user.as_deref(), Some("git"));
        assert_eq!(gh.port, 2222);
        assert_eq!(
            gh.identity_files,
            vec!["~/.ssh/my work key", "~/.ssh/id_backup"]
        );
        assert!(gh.identities_only);
        assert_eq!(gh.proxy_jump.as_deref(), Some("bastion-1"));
        assert_eq!(gh.category, SshHostCategory::GitHost);
        // Must NOT have absorbed directives from the following Match block
        assert!(!gh
            .identity_files
            .iter()
            .any(|p| p.contains("should_not_bleed")));

        let prod = &hosts[1];
        assert_eq!(prod.patterns, vec!["prod-box"]);
        assert_eq!(prod.hostname.as_deref(), Some("10.20.30.40"));
        assert_eq!(prod.port, 22); // invalid port ignored, stays default 22
        assert_eq!(prod.user.as_deref(), Some("deploy"));
        assert_eq!(prod.server_alive_interval, Some(45));
        assert_eq!(prod.category, SshHostCategory::NonGitHost);
    }

    #[test]
    fn guards_external_include_if_against_symlinks_oversize_and_private_keys() {
        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path();

        // 1. Valid regular include file
        let valid_inc = home.join(".gitconfig-valid");
        std::fs::write(
            &valid_inc,
            "[user]\n\tname = Valid User\n\temail = valid@example.com\n\tsigningKey = ~/.ssh/id_ed25519.pub\n[commit]\n\tgpgsign = true\n[gpg]\n\tformat = ssh\n[core]\n\tsshCommand = ssh -i ~/.ssh/id_ed25519 -o IdentitiesOnly=yes\n",
        )
        .unwrap();

        // 2. Oversized (> 64 KB) include file
        let big_inc = home.join(".gitconfig-big");
        let mut big_content = "[user]\n\tname = Big User\n\temail = big@example.com\n".to_string();
        big_content.push_str(&"#".repeat(70_000));
        std::fs::write(&big_inc, big_content).unwrap();

        // 3. Private-key-tainted include file
        let key_inc = home.join(".gitconfig-key");
        std::fs::write(
            &key_inc,
            "-----BEGIN OPENSSH PRIVATE KEY-----\n[user]\n\tname = Leak\n",
        )
        .unwrap();

        // 4. Symlinked include file (Unix)
        #[cfg(unix)]
        {
            let target = home.join("secret-target");
            std::fs::write(&target, "[user]\n\tname = Symlinked\n\temail = sym@example.com\n")
                .unwrap();
            std::os::unix::fs::symlink(&target, home.join(".gitconfig-sym")).unwrap();
        }

        #[cfg(unix)]
        let gitconfig = "\
[includeIf \"gitdir:~/valid/\"]\n\tpath = ~/.gitconfig-valid\n\
[includeIf \"gitdir:~/big/\"]\n\tpath = ~/.gitconfig-big\n\
[includeIf \"gitdir:~/key/\"]\n\tpath = ~/.gitconfig-key\n\
[includeIf \"gitdir:~/sym/\"]\n\tpath = ~/.gitconfig-sym\n";
        #[cfg(not(unix))]
        let gitconfig = "\
[includeIf \"gitdir:~/valid/\"]\n\tpath = ~/.gitconfig-valid\n\
[includeIf \"gitdir:~/big/\"]\n\tpath = ~/.gitconfig-big\n\
[includeIf \"gitdir:~/key/\"]\n\tpath = ~/.gitconfig-key\n";

        let parsed = parse_gitconfig(gitconfig, home);
        let find_cond = |c: &str| {
            parsed
                .include_ifs
                .iter()
                .find(|i| i.condition == c)
                .unwrap_or_else(|| panic!("missing includeIf {c}"))
        };

        let inc_valid = find_cond("gitdir:~/valid/");
        assert_eq!(inc_valid.resolved_name.as_deref(), Some("Valid User"));
        assert_eq!(inc_valid.resolved_email.as_deref(), Some("valid@example.com"));
        assert_eq!(
            inc_valid.resolved_signing_key.as_deref(),
            Some("~/.ssh/id_ed25519.pub")
        );
        assert!(inc_valid.resolved_gpg_sign);
        assert!(inc_valid.resolved_gpg_format_ssh);
        assert!(inc_valid
            .resolved_ssh_command
            .as_deref()
            .is_some_and(|s| s.contains("id_ed25519")));

        let inc_big = find_cond("gitdir:~/big/");
        assert!(inc_big.resolved_name.is_none());
        assert!(inc_big.resolved_email.is_none());

        let inc_key = find_cond("gitdir:~/key/");
        assert!(inc_key.resolved_name.is_none());

        #[cfg(unix)]
        {
            let inc_sym = find_cond("gitdir:~/sym/");
            assert!(inc_sym.resolved_name.is_none());
            assert!(inc_sym.resolved_email.is_none());
        }
    }

    #[test]
    fn distinguishes_pre_and_post_managed_block_external_include_ifs() {
        let git = "\
[includeIf \"gitdir:~/before/\"]\r\n\
\tpath = ~/.gitconfig-before\r\n\
# >>> SSHift managed start (do not edit manually) >>>\r\n\
[includeIf \"gitdir:~/managed/\"]\r\n\
\tpath = ~/.gitconfig.d/work\r\n\
# <<< SSHift managed end <<<\r\n\
[includeIf \"hasconfig:remote.*.url:git@github.com:override/**\"]\r\n\
\tpath = ~/.gitconfig-after\r\n";

        let parsed = parse_gitconfig(git, Path::new("/tmp/fake-home"));
        assert_eq!(parsed.include_ifs.len(), 3);
        assert!(!parsed.include_ifs[0].in_managed_block);
        assert!(!parsed.include_ifs[0].after_managed_block);
        assert!(parsed.include_ifs[1].in_managed_block);
        assert!(!parsed.include_ifs[1].after_managed_block);
        assert!(!parsed.include_ifs[2].in_managed_block);
        assert!(parsed.include_ifs[2].after_managed_block);
    }

    #[test]
    fn recovers_gitdir_only_profile_without_endpoints_and_round_trips_stably() {
        use crate::core::generator::{
            compile_rules_with_home, generate_gitconfig_managed_inner, generate_identity_file,
            generate_ssh_managed_inner,
        };
        use crate::core::managed_block::upsert_managed_block;

        let tmp = tempfile::TempDir::new().unwrap();
        let home = tmp.path();
        let gd = home.join(".gitconfig.d");
        std::fs::create_dir_all(&gd).unwrap();

        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![Profile {
                id: "local-dir-only".to_string(),
                name: "Local Only".to_string(),
                color: "#06b6d4".to_string(),
                git_user_name: "Dir User".to_string(),
                git_user_email: "dir@example.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![],
                scopes: vec![MatchScope {
                    id: "sc-dir".to_string(),
                    endpoint_id: None,
                    kind: ScopeKind::Gitdir,
                    values: vec!["~/sandbox/".to_string()],
                    protocols: vec![],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                }],
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            }],
            ..Default::default()
        };

        for p in &cfg.profiles {
            std::fs::write(gd.join(&p.id), generate_identity_file(p)).unwrap();
        }
        let rules = compile_rules_with_home(&cfg, Some(home));
        let ssh_full = upsert_managed_block("", &generate_ssh_managed_inner(&cfg)).unwrap();
        let git_full =
            upsert_managed_block("", &generate_gitconfig_managed_inner(&cfg, &rules)).unwrap();

        let report = discover_environment(Some(&ssh_full), Some(&git_full), home, 0);
        let rec = report.recovered_config.expect("expected recovered config");
        assert_eq!(rec.protection_mode, ProtectionMode::Strict);
        assert_eq!(rec.profiles.len(), 1);
        assert_eq!(rec.profiles[0].id, "local-dir-only");
        assert_eq!(rec.profiles[0].git_user_name, "Dir User");
        assert_eq!(rec.profiles[0].git_user_email, "dir@example.com");
        assert!(rec.profiles[0].endpoints.is_empty());
        assert_eq!(rec.profiles[0].scopes.len(), 1);
        assert_eq!(rec.profiles[0].scopes[0].kind, ScopeKind::Gitdir);
        assert_eq!(rec.profiles[0].scopes[0].values, vec!["~/sandbox/"]);

        // Re-generating from recovered config produces identical managed gitconfig block
        let rules2 = compile_rules_with_home(&rec, Some(home));
        let git_full2 =
            upsert_managed_block("", &generate_gitconfig_managed_inner(&rec, &rules2)).unwrap();
        assert_eq!(git_full, git_full2);
    }
}
