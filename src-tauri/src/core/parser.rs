use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::managed_block::{normalize_to_lf, split_managed_block};
use crate::models::{
    DiscoveredGlobalUser, DiscoveredIncludeIf, DiscoveredSshHost, DiscoveryReport, LineRange,
    ManagedConfig, MatchScope, OnboardingScenario, PlatformKind, Profile, ProtectionMode, Protocol,
    RouteStrategy, ScopeKind, SshEndpoint, SshHostCategory,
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
    let mut cur_user_other_keys = false;
    let mut cur_user_name_email_lines: Vec<usize> = Vec::new();
    let mut cur_user_end = 0usize;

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
            cur_section.clear();
            cur_sub = None;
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
            cur_section = sec;
            cur_sub = sub;
            cur_sec_start = idx;
            cur_user_end = idx;
            cur_sec_in_managed = is_in_managed(idx);
            cur_user_other_keys = false;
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
            } else if cur_section == "includeif" && k == "path" {
                if let Some(cond) = cur_sub.clone() {
                    let expanded = expand_tilde(&v, home_dir);
                    let target_path = if expanded.is_relative() {
                        home_dir.join(expanded)
                    } else {
                        expanded
                    };
                    let id_info = std::fs::read_to_string(&target_path)
                        .ok()
                        .map(|txt| parse_identity_file(&txt))
                        .unwrap_or_default();
                    let raw_text = lines[cur_sec_start..=idx].join("\n");
                    result.include_ifs.push(DiscoveredIncludeIf {
                        id: format!("inc-{}-{}", include_if_counter, cur_sec_start),
                        condition: cond,
                        path: v,
                        resolved_name: id_info.name,
                        resolved_email: id_info.email,
                        resolved_ssh_command: id_info.ssh_command,
                        in_managed_block: in_m,
                        after_managed_block: is_after_managed(cur_sec_start),
                        line_range: LineRange {
                            start: cur_sec_start,
                            end: idx,
                        },
                        raw_text,
                    });
                    include_if_counter += 1;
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

/// Reconstruct a best-effort ManagedConfig from existing SSHift managed blocks (Scenario D reinstall).
pub fn recover_managed_config(
    ssh_hosts: &[DiscoveredSshHost],
    parsed_git: &ParsedGitConfig,
) -> ManagedConfig {
    let mut profiles_map: BTreeMap<String, Profile> = BTreeMap::new();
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
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            }
        });

        if let Some(dir) = inc
            .condition
            .strip_prefix("gitdir/i:")
            .or_else(|| inc.condition.strip_prefix("gitdir:"))
        {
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

        // Match profile by distinct alias first before falling back to shared hostname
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
                let ep_id = endpoint.id.clone();
                prof.endpoints.push(endpoint);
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
        let ep_id = endpoint.id.clone();
        entry.endpoints.push(endpoint);
        entry.scopes.push(MatchScope {
            id: format!("scope-host-{}", entry.scopes.len() + 1),
            endpoint_id: Some(ep_id),
            kind: ScopeKind::AllHost,
            values: Vec::new(),
            protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
            case_insensitive_variants: false,
            auto_rewrite_url: false,
            enabled: true,
        });
    }

    let protection_mode = match &parsed_git.global_user {
        Some(gu) if gu.use_config_only == Some(true) => ProtectionMode::Strict,
        Some(gu) if gu.name.is_some() || gu.email.is_some() => ProtectionMode::DefaultFallback,
        _ => ProtectionMode::Strict,
    };

    let profiles: Vec<Profile> = profiles_map.into_values().collect();
    let managed_profile_ids = profiles.iter().map(|p| p.id.clone()).collect();
    let default_profile_id = if protection_mode == ProtectionMode::DefaultFallback {
        profiles.first().map(|p| p.id.clone())
    } else {
        None
    };

    ManagedConfig {
        protection_mode,
        default_profile_id,
        profiles,
        custom_rules: Vec::new(),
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
}
