use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::generator::{
    build_endpoint_ssh_command_for_endpoint, case_variants, effective_default_fallback_profile,
    normalize_gitdir_path, resolve_scope_endpoints,
};
use crate::core::parser::{expand_tilde, extract_host_from_git_url};
use crate::models::{
    GitIncludeRule, ManagedConfig, MatchedRuleHit, Profile, ProtectionMode, Protocol,
    RouteStrategy, RouteTestResult, RuleKind, ScopeKind, SshEndpoint, SshResolvedConfig,
};

#[derive(Debug, Clone)]
enum GlobToken {
    /// `**/` (matches zero or more whole path segments, including empty string)
    DoubleStarSlash,
    /// `**` (matches zero or more of any char including `/`)
    DoubleStar,
    /// `*` (matches zero or more non-`/` chars)
    Star,
    /// `?` (matches one non-`/` char)
    AnyChar,
    /// `[abc]`, `[a-z]`, `[!a-z]` (matches one non-`/` char in/out of class)
    CharClass { negated: bool, ranges: Vec<(char, char)> },
    /// Literal char
    Literal(char),
}

fn tokenize_wildmatch(p: &[char]) -> Vec<GlobToken> {
    let mut tokens = Vec::with_capacity(p.len());
    let mut i = 0usize;
    while i < p.len() {
        if p[i] == '*' {
            if i + 1 < p.len() && p[i + 1] == '*' {
                // Collapse repeated `*`
                let mut end = i + 2;
                while end < p.len() && p[end] == '*' {
                    end += 1;
                }
                if end < p.len() && p[end] == '/' {
                    tokens.push(GlobToken::DoubleStarSlash);
                    i = end + 1;
                } else {
                    tokens.push(GlobToken::DoubleStar);
                    i = end;
                }
            } else {
                tokens.push(GlobToken::Star);
                i += 1;
            }
        } else if p[i] == '?' {
            tokens.push(GlobToken::AnyChar);
            i += 1;
        } else if p[i] == '[' {
            let mut j = i + 1;
            let negated = if j < p.len() && (p[j] == '!' || p[j] == '^') {
                j += 1;
                true
            } else {
                false
            };
            let mut ranges = Vec::new();
            let mut closed = false;
            let start_j = j;
            while j < p.len() {
                if p[j] == ']' && j > start_j {
                    closed = true;
                    break;
                }
                if j + 2 < p.len() && p[j + 1] == '-' && p[j + 2] != ']' {
                    let lo = p[j].min(p[j + 2]);
                    let hi = p[j].max(p[j + 2]);
                    ranges.push((lo, hi));
                    j += 3;
                } else {
                    ranges.push((p[j], p[j]));
                    j += 1;
                }
            }
            if closed {
                tokens.push(GlobToken::CharClass { negated, ranges });
                i = j + 1;
            } else {
                tokens.push(GlobToken::Literal('['));
                i += 1;
            }
        } else if p[i] == '\\' && i + 1 < p.len() {
            tokens.push(GlobToken::Literal(p[i + 1]));
            i += 2;
        } else {
            tokens.push(GlobToken::Literal(p[i]));
            i += 1;
        }
    }
    tokens
}

/// Git wildmatch-compatible glob matcher (`**/` matches 0+ segments, `**` crosses `/`,
/// `*` does not cross `/`, `?` matches one non-`/` char, `[abc]`/`[a-z]`/`[!a-z]` char classes)
/// implemented with a 2-row rolling DP buffer.
pub fn wildmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    let p_str = if case_insensitive {
        pattern.to_lowercase()
    } else {
        pattern.to_string()
    };
    let t_str = if case_insensitive {
        text.to_lowercase()
    } else {
        text.to_string()
    };
    let p: Vec<char> = p_str.chars().collect();
    let t: Vec<char> = t_str.chars().collect();
    wildmatch_dp(&p, &t)
}

fn wildmatch_dp(p: &[char], t: &[char]) -> bool {
    let tokens = tokenize_wildmatch(p);
    let n = t.len();
    let mut prev = vec![false; n + 1];
    let mut curr = vec![false; n + 1];
    prev[0] = true;

    for tok in &tokens {
        curr.fill(false);
        match tok {
            GlobToken::DoubleStarSlash => {
                // Matches 0 segments (epsilon) OR any prefix ending with `/` (including `/` itself).
                curr[0] = prev[0];
                let mut can_reach_slash = prev[0];
                for j in 1..=n {
                    // Zero-segment match: carry directly from prev[j]
                    if prev[j] {
                        curr[j] = true;
                        can_reach_slash = true;
                    }
                    // Consume one or more segments ending in `/`
                    if t[j - 1] == '/' && can_reach_slash {
                        curr[j] = true;
                    }
                }
            }
            GlobToken::DoubleStar => {
                // Matches 0 or more of any character including `/`
                let mut seen_true = false;
                for j in 0..=n {
                    if prev[j] {
                        seen_true = true;
                    }
                    curr[j] = seen_true;
                }
            }
            GlobToken::Star => {
                // Matches 0 or more non-`/` characters
                curr[0] = prev[0];
                for j in 1..=n {
                    curr[j] = prev[j] || (t[j - 1] != '/' && curr[j - 1]);
                }
            }
            GlobToken::AnyChar => {
                for j in 1..=n {
                    curr[j] = t[j - 1] != '/' && prev[j - 1];
                }
            }
            GlobToken::CharClass { negated, ranges } => {
                for j in 1..=n {
                    let ch = t[j - 1];
                    if ch != '/' && prev[j - 1] {
                        let in_set = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
                        curr[j] = if *negated { !in_set } else { in_set };
                    }
                }
            }
            GlobToken::Literal(lit) => {
                for j in 1..=n {
                    curr[j] = t[j - 1] == *lit && prev[j - 1];
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

pub fn is_url_input(input: &str) -> bool {
    let t = input.trim();
    if t.starts_with("ssh://")
        || t.starts_with("https://")
        || t.starts_with("http://")
        || t.starts_with("git://")
    {
        return true;
    }
    if let (Some(at), Some(colon)) = (t.find('@'), t.find(':')) {
        let before_colon = &t[..colon];
        return at > 0
            && at < colon
            && !before_colon.contains('/')
            && !before_colon.contains('\\');
    }
    false
}

/// Evaluate Git `includeIf` ordering, placing external rules declared before the managed block
/// ahead of managed rules and external rules declared after the managed block behind them.
pub fn order_rules<'a>(
    compiled_rules: &'a [GitIncludeRule],
    external_rules: &'a [GitIncludeRule],
) -> Vec<&'a GitIncludeRule> {
    external_rules
        .iter()
        .filter(|r| r.enabled && !r.after_managed_block)
        .chain(compiled_rules.iter().filter(|r| r.enabled))
        .chain(
            external_rules
                .iter()
                .filter(|r| r.enabled && r.after_managed_block),
        )
        .collect()
}

fn is_windows_drive_prefixed(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Match a `gitdir:` / `gitdir/i:` pattern against a normalized directory path following Git's
/// `gitdir` rules (`~/` expands to `home_dir`, `./` resolves relative to `home_dir`, relative
/// patterns without leading `/`, `~/`, `./`, or drive letter implicitly prepend `**/`).
pub fn matches_gitdir_pattern(
    pattern: &str,
    input_dir: &str,
    home_dir: &Path,
    case_insensitive: bool,
) -> bool {
    let raw_trimmed = pattern.trim().trim_matches('"').replace('\\', "/");
    if raw_trimmed.is_empty() {
        return false;
    }
    let pat_slashed = if let Some(rest) = raw_trimmed.strip_prefix("./") {
        home_dir.join(rest).to_string_lossy().replace('\\', "/")
    } else if raw_trimmed == "~" || raw_trimmed.starts_with("~/") {
        expand_tilde(&raw_trimmed, home_dir)
            .to_string_lossy()
            .replace('\\', "/")
    } else if raw_trimmed.starts_with('/')
        || is_windows_drive_prefixed(&raw_trimmed)
        || raw_trimmed.starts_with("**/")
    {
        raw_trimmed
    } else {
        // Git implicitly prepends `**/` to relative `gitdir:` patterns (e.g. `gitdir:work/`)
        format!("**/{raw_trimmed}")
    };

    let norm_dir = normalize_gitdir_path(input_dir);
    if pat_slashed.contains(['*', '?', '[']) {
        if pat_slashed.ends_with('/') {
            let glob_pat = format!("{pat_slashed}**");
            wildmatch(&glob_pat, &norm_dir, case_insensitive)
        } else {
            let trimmed_dir = norm_dir.trim_end_matches('/');
            wildmatch(&pat_slashed, trimmed_dir, case_insensitive)
                || wildmatch(&pat_slashed, &norm_dir, case_insensitive)
        }
    } else {
        let norm_pat = normalize_gitdir_path(&pat_slashed);
        if case_insensitive {
            norm_dir.to_lowercase().starts_with(&norm_pat.to_lowercase())
        } else {
            norm_dir.starts_with(&norm_pat)
        }
    }
}

fn parse_remotes_from_git_config(content: &str) -> Vec<String> {
    let mut origin_urls = Vec::new();
    let mut other_urls = Vec::new();
    let mut current_remote: Option<String> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let inner = line[1..line.len() - 1].trim();
            if let Some(rest) = inner
                .strip_prefix("remote ")
                .or_else(|| inner.strip_prefix("remote\t"))
            {
                let name = rest.trim().trim_matches('"').to_string();
                current_remote = if name.is_empty() { None } else { Some(name) };
            } else {
                current_remote = None;
            }
            continue;
        }
        let Some(ref rname) = current_remote else {
            continue;
        };
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case("url") {
            continue;
        }
        let url = v.trim().trim_matches('"').to_string();
        if url.is_empty() {
            continue;
        }
        if rname == "origin" {
            origin_urls.push(url);
        } else {
            other_urls.push(url);
        }
    }

    let mut seen = HashSet::new();
    origin_urls
        .into_iter()
        .chain(other_urls)
        .filter(|u| seen.insert(u.clone()))
        .collect()
}

fn resolve_git_config_paths(start_dir: &Path) -> Vec<PathBuf> {
    let mut cur = Some(start_dir);
    for _ in 0..25 {
        let Some(dir) = cur else { break };
        let dot_git = dir.join(".git");
        if dot_git.is_dir() {
            return vec![dot_git.join("config")];
        }
        if dot_git.is_file() {
            if let Ok(text) = fs::read_to_string(&dot_git) {
                if let Some(raw) = text
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("gitdir:"))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let git_dir = if Path::new(raw).is_absolute() {
                        PathBuf::from(raw)
                    } else {
                        dir.join(raw)
                    };
                    let mut out = vec![git_dir.join("config")];
                    if let Ok(common_raw) = fs::read_to_string(git_dir.join("commondir")) {
                        let c = common_raw.trim();
                        if !c.is_empty() {
                            let common_dir = if Path::new(c).is_absolute() {
                                PathBuf::from(c)
                            } else {
                                git_dir.join(c)
                            };
                            out.push(common_dir.join("config"));
                        }
                    }
                    return out;
                }
            }
            return Vec::new();
        }
        cur = dir.parent();
    }
    Vec::new()
}

/// Read `remote.<name>.url` entries (with `origin` first) from the Git repository enclosing `dir`.
pub fn read_repo_remote_urls(dir: &Path) -> Vec<String> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for cfg_path in resolve_git_config_paths(dir) {
        if let Ok(content) = fs::read_to_string(&cfg_path) {
            for u in parse_remotes_from_git_config(&content) {
                if seen.insert(u.clone()) {
                    out.push(u);
                }
            }
        }
    }
    out
}

fn is_http_url(input: &str) -> bool {
    let lower = input.trim().to_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

struct AliasRewriteHit<'a> {
    rewritten_url: String,
    alias: String,
    endpoint: &'a SshEndpoint,
}

fn find_alias_rewrite<'a>(input: &str, config: &'a ManagedConfig) -> Option<AliasRewriteHit<'a>> {
    let mut best: Option<(usize, AliasRewriteHit<'a>)> = None;
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        for scope in profile
            .scopes
            .iter()
            .filter(|s| s.enabled && s.auto_rewrite_url)
        {
            if !matches!(scope.kind, ScopeKind::OwnerGroup | ScopeKind::SingleRepo) {
                continue;
            }
            let has_ssh = scope.protocols.contains(&Protocol::Ssh);
            let has_scp = scope.protocols.contains(&Protocol::Scp);
            for ep in resolve_scope_endpoints(profile, scope) {
                let hn = ep.hostname.trim();
                let Some(alias) = ep
                    .aliases
                    .iter()
                    .map(|a| a.trim())
                    .find(|a| !a.is_empty() && !a.eq_ignore_ascii_case(hn))
                else {
                    continue;
                };
                if hn.is_empty() {
                    continue;
                }
                let user = if ep.user.trim().is_empty() {
                    "git"
                } else {
                    ep.user.trim()
                };
                for raw_val in &scope.values {
                    let cleaned = match scope.kind {
                        ScopeKind::SingleRepo => raw_val
                            .trim()
                            .trim_matches('/')
                            .strip_suffix(".git")
                            .unwrap_or_else(|| raw_val.trim().trim_matches('/')),
                        _ => raw_val.trim().trim_matches('/'),
                    };
                    for val in case_variants(cleaned, scope.case_insensitive_variants) {
                        let mut candidates: Vec<(String, String)> = Vec::new();
                        if scope.kind == ScopeKind::OwnerGroup {
                            if has_scp {
                                candidates.push((
                                    format!("{user}@{hn}:{val}/"),
                                    format!("{user}@{alias}:{val}/"),
                                ));
                            }
                            if has_ssh {
                                let from = if ep.port != 22 {
                                    format!("ssh://{user}@{hn}:{}/{val}/", ep.port)
                                } else {
                                    format!("ssh://{user}@{hn}/{val}/")
                                };
                                candidates.push((from, format!("ssh://{user}@{alias}/{val}/")));
                            }
                        } else if scope.kind == ScopeKind::SingleRepo {
                            if has_scp {
                                candidates.push((
                                    format!("{user}@{hn}:{val}.git"),
                                    format!("{user}@{alias}:{val}.git"),
                                ));
                            }
                            if has_ssh {
                                let from = if ep.port != 22 {
                                    format!("ssh://{user}@{hn}:{}/{val}.git", ep.port)
                                } else {
                                    format!("ssh://{user}@{hn}/{val}.git")
                                };
                                candidates.push((from, format!("ssh://{user}@{alias}/{val}.git")));
                            }
                        }
                        for (from, to) in candidates {
                            if let Some(rest) = input.strip_prefix(&from) {
                                let score = from.len();
                                if best.as_ref().map_or(true, |(b, _)| score > *b) {
                                    best = Some((
                                        score,
                                        AliasRewriteHit {
                                            rewritten_url: format!("{to}{rest}"),
                                            alias: alias.to_string(),
                                            endpoint: ep,
                                        },
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    best.map(|(_, hit)| hit)
}

fn find_endpoint_by_alias<'a>(
    host: &str,
    config: &'a ManagedConfig,
    winner: Option<&'a Profile>,
) -> Option<(&'a SshEndpoint, String)> {
    let iter_profiles = winner.into_iter().chain(
        config
            .profiles
            .iter()
            .filter(move |p| p.enabled && winner.map_or(true, |w| w.id != p.id)),
    );
    for p in iter_profiles {
        for ep in &p.endpoints {
            for alias in &ep.aliases {
                let a = alias.trim();
                if !a.is_empty() && a.eq_ignore_ascii_case(host) {
                    return Some((ep, a.to_string()));
                }
            }
        }
    }
    None
}

fn find_default_host_endpoint<'a>(
    host: &str,
    config: &'a ManagedConfig,
    winner: Option<&'a Profile>,
) -> Option<&'a SshEndpoint> {
    let iter_profiles = winner.into_iter().chain(
        config
            .profiles
            .iter()
            .filter(move |p| p.enabled && winner.map_or(true, |w| w.id != p.id)),
    );
    for p in iter_profiles {
        for ep in &p.endpoints {
            let hn = ep.hostname.trim();
            let has_non_empty_alias = ep.aliases.iter().any(|a| !a.trim().is_empty());
            let claims_host = ep.is_default_host
                || (!has_non_empty_alias && p.route_strategy != RouteStrategy::SshCommand);
            if claims_host && !hn.is_empty() && hn.eq_ignore_ascii_case(host) {
                return Some(ep);
            }
        }
    }
    None
}

fn build_ssh_command_preview(ep: &SshEndpoint) -> Option<String> {
    build_endpoint_ssh_command_for_endpoint(ep).ok()
}

/// Merge OpenSSH `ssh -G` output onto a computed `RouteTestResult`, keeping `core.sshCommand` key overrides authoritative.
pub fn attach_ssh_resolved(
    result: &mut RouteTestResult,
    config: &ManagedConfig,
    ssh_resolved: Option<SshResolvedConfig>,
) {
    if result.ssh_via.as_deref() == Some("https") {
        result.ssh_resolved = None;
        return;
    }
    if result.ssh_via.as_deref() == Some("ssh_command") {
        let ep = result.effective_endpoint_id.as_deref().and_then(|eid| {
            config
                .profiles
                .iter()
                .flat_map(|p| p.endpoints.iter())
                .find(|e| e.id == eid)
        });
        let key_list = result
            .effective_key_path
            .clone()
            .filter(|k| !k.trim().is_empty())
            .into_iter()
            .collect::<Vec<_>>();
        result.ssh_resolved = match (ssh_resolved, ep) {
            (Some(mut resolved), ep_opt) => {
                if !key_list.is_empty() {
                    resolved.identity_files = key_list;
                    resolved.identities_only = true;
                }
                if let Some(e) = ep_opt {
                    if e.port != 22 {
                        resolved.port = Some(e.port);
                    }
                }
                Some(resolved)
            }
            (None, Some(e)) => Some(SshResolvedConfig {
                input_host: result
                    .effective_host_alias
                    .clone()
                    .unwrap_or_else(|| e.hostname.clone()),
                hostname: Some(e.hostname.clone()),
                port: Some(e.port),
                user: Some(if e.user.trim().is_empty() {
                    "git".to_string()
                } else {
                    e.user.trim().to_string()
                }),
                identity_files: key_list,
                identities_only: true,
            }),
            (None, None) => None,
        };
        return;
    }

    if result.effective_key_path.is_none() {
        result.effective_key_path = ssh_resolved
            .as_ref()
            .and_then(|s| s.identity_files.first().cloned());
    }
    result.ssh_resolved = ssh_resolved;
}

fn non_empty_key(ep: &SshEndpoint) -> Option<String> {
    let k = ep.key_path.trim();
    if k.is_empty() {
        None
    } else {
        Some(k.to_string())
    }
}

#[cfg(test)]
pub fn match_route(
    input: &str,
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
    external_rules: &[GitIncludeRule],
    home_dir: &Path,
    ssh_resolved: Option<SshResolvedConfig>,
) -> RouteTestResult {
    match_route_with_remotes(
        input,
        config,
        compiled_rules,
        external_rules,
        home_dir,
        &[],
        ssh_resolved,
    )
}

pub fn match_route_with_remotes(
    input: &str,
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
    external_rules: &[GitIncludeRule],
    home_dir: &Path,
    repo_remotes: &[String],
    ssh_resolved: Option<SshResolvedConfig>,
) -> RouteTestResult {
    let trimmed = input.trim();
    let url_mode = is_url_input(trimmed);

    let all_rules = order_rules(compiled_rules, external_rules);

    let mut hits: Vec<MatchedRuleHit> = Vec::new();
    let mut last_matched_remote: Option<String> = None;
    let expanded_input_dir = if !url_mode {
        expand_tilde(trimmed, home_dir).to_string_lossy().to_string()
    } else {
        String::new()
    };

    for rule in all_rules {
        let matched_remote = match rule.kind {
            RuleKind::RemoteUrl if url_mode => {
                wildmatch(&rule.pattern, trimmed, false).then(|| trimmed.to_string())
            }
            RuleKind::RemoteUrl if !repo_remotes.is_empty() => repo_remotes
                .iter()
                .find(|u| wildmatch(&rule.pattern, u, false))
                .cloned(),
            _ => None,
        };
        let matched = match rule.kind {
            RuleKind::RemoteUrl => matched_remote.is_some(),
            RuleKind::Gitdir if !url_mode => {
                let ci = rule.condition.starts_with("gitdir/i:");
                matches_gitdir_pattern(&rule.pattern, &expanded_input_dir, home_dir, ci)
            }
            _ => false,
        };

        if matched {
            if let Some(rm) = matched_remote {
                last_matched_remote = Some(rm);
            }
            let prof = config.profiles.iter().find(|p| p.id == rule.profile_id);
            hits.push(MatchedRuleHit {
                rule: rule.clone(),
                effective_name: prof
                    .map(|p| p.git_user_name.clone())
                    .or_else(|| rule.resolved_name.clone()),
                effective_email: prof
                    .map(|p| p.git_user_email.clone())
                    .or_else(|| rule.resolved_email.clone()),
                is_winner: false,
            });
        }
    }

    let detected_remote_url = if url_mode {
        None
    } else {
        last_matched_remote.or_else(|| repo_remotes.first().cloned())
    };
    let effective_url_str: Option<&str> = if url_mode {
        Some(trimmed)
    } else {
        detected_remote_url.as_deref()
    };
    let extracted_host = effective_url_str.and_then(extract_host_from_git_url);

    if let Some(last) = hits.last_mut() {
        last.is_winner = true;
    }

    let distinct_profiles: HashSet<&str> = hits
        .iter()
        .map(|h| h.rule.profile_id.as_str())
        .collect();
    let has_conflict = distinct_profiles.len() > 1;

    let (winner_profile_id, winner_name, winner_email, fallback_used, blocked_by_strict) =
        if let Some(winner) = hits.last() {
            (
                Some(winner.rule.profile_id.clone()),
                winner.effective_name.clone(),
                winner.effective_email.clone(),
                false,
                false,
            )
        } else {
            match config.protection_mode {
                ProtectionMode::Strict => (None, None, None, false, true),
                ProtectionMode::DefaultFallback => {
                    if let Some(p) = effective_default_fallback_profile(config) {
                        (
                            Some(p.id.clone()),
                            Some(p.git_user_name.clone()),
                            Some(p.git_user_email.clone()),
                            true,
                            false,
                        )
                    } else {
                        (None, None, None, false, false)
                    }
                }
                ProtectionMode::ReadOnly => (None, None, None, false, false),
            }
        };

    let winner_profile = winner_profile_id
        .as_deref()
        .and_then(|id| config.profiles.iter().find(|p| p.id == id));

    let rewrite_hit = effective_url_str
        .filter(|u| !is_http_url(u))
        .and_then(|u| find_alias_rewrite(u, config));

    let mut ssh_via: Option<String> = None;
    let mut rewritten_url: Option<String> = None;
    let mut effective_host_alias: Option<String> = None;
    let mut effective_endpoint_id: Option<String> = None;
    let mut effective_key_path: Option<String> = None;
    let mut ssh_command_preview: Option<String> = None;

    if effective_url_str.is_some_and(is_http_url) {
        ssh_via = Some("https".to_string());
    } else if let Some(cmd_ep) = winner_profile.and_then(|p| {
        if p.route_strategy == RouteStrategy::SshCommand {
            p.endpoints.first().filter(|e| !e.key_path.trim().is_empty())
        } else {
            None
        }
    }) {
        ssh_via = Some("ssh_command".to_string());
        effective_endpoint_id = Some(cmd_ep.id.clone());
        effective_key_path = non_empty_key(cmd_ep);
        ssh_command_preview = build_ssh_command_preview(cmd_ep);
        if let Some(rw) = rewrite_hit {
            rewritten_url = Some(rw.rewritten_url);
            effective_host_alias = Some(rw.alias);
        } else {
            effective_host_alias = extracted_host.clone().or_else(|| {
                let hn = cmd_ep.hostname.trim();
                (!hn.is_empty()).then(|| hn.to_string())
            });
        }
    } else if effective_url_str.is_some() {
        if let Some(rw) = rewrite_hit {
            ssh_via = Some("alias_rewrite".to_string());
            rewritten_url = Some(rw.rewritten_url);
            effective_host_alias = Some(rw.alias);
            effective_endpoint_id = Some(rw.endpoint.id.clone());
            effective_key_path = non_empty_key(rw.endpoint);
        } else if let Some(ref host) = extracted_host {
            if let Some((ep, alias)) = find_endpoint_by_alias(host, config, winner_profile) {
                ssh_via = Some("alias_direct".to_string());
                effective_host_alias = Some(alias);
                effective_endpoint_id = Some(ep.id.clone());
                effective_key_path = non_empty_key(ep);
            } else if let Some(ep) = find_default_host_endpoint(host, config, winner_profile) {
                ssh_via = Some("default_host".to_string());
                effective_host_alias = Some(ep.hostname.trim().to_string());
                effective_endpoint_id = Some(ep.id.clone());
                effective_key_path = non_empty_key(ep);
            } else {
                ssh_via = Some("system_ssh".to_string());
                effective_host_alias = Some(host.clone());
            }
        }
    } else if let Some(wp) = winner_profile {
        ssh_via = Some("config_only".to_string());
        if let Some(ep) = wp
            .endpoints
            .iter()
            .find(|e| e.is_default_host)
            .or_else(|| wp.endpoints.first())
        {
            effective_endpoint_id = Some(ep.id.clone());
            effective_key_path = non_empty_key(ep);
            effective_host_alias = if ep.is_default_host {
                Some(ep.hostname.trim().to_string())
            } else {
                ep.aliases
                    .iter()
                    .map(|a| a.trim())
                    .find(|a| !a.is_empty())
                    .map(String::from)
                    .or_else(|| Some(ep.hostname.trim().to_string()))
            };
        }
    }

    let mut result = RouteTestResult {
        input: trimmed.to_string(),
        detected_kind: if url_mode {
            "remote_url".to_string()
        } else {
            "gitdir".to_string()
        },
        extracted_host,
        hits,
        winner_profile_id,
        winner_name,
        winner_email,
        fallback_used,
        blocked_by_strict,
        has_conflict,
        ssh_resolved: None,
        detected_remote_url,
        ssh_via,
        rewritten_url,
        effective_host_alias,
        effective_endpoint_id,
        effective_key_path,
        ssh_command_preview,
    };
    attach_ssh_resolved(&mut result, config, ssh_resolved);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_git_remote_globs() {
        assert!(wildmatch(
            "ssh://git@git.corp.com:2000/**",
            "ssh://git@git.corp.com:2000/team/sub/api.git",
            false
        ));
        assert!(wildmatch(
            "git@github.com:*/**",
            "git@github.com:alice/sshift.git",
            false
        ));
        assert!(!wildmatch(
            "git@github.com:alice/**",
            "git@github.com:Alice/sshift.git",
            false
        ));
        assert!(wildmatch(
            "git@github.com:bob/demo.git",
            "git@github.com:bob/demo.git",
            false
        ));
        assert!(!wildmatch(
            "git@github.com:bob/demo",
            "git@github.com:bob/demo2",
            false
        ));
    }

    #[test]
    fn traces_effective_ssh_via_for_multi_github_accounts() {
        use crate::core::generator::compile_rules;
        use crate::models::{MatchScope, PlatformKind, SshEndpoint};

        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![
                Profile {
                    id: "p-alice".to_string(),
                    name: "Personal".to_string(),
                    color: "#10b981".to_string(),
                    git_user_name: "Alice".to_string(),
                    git_user_email: "alice@example.com".to_string(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-alice".to_string(),
                        key_id: "k-alice".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec![],
                        is_default_host: true,
                        key_path: "~/.ssh/id_ed25519_personal".to_string(),
                        identities_only: true,
                        add_keys_to_agent: false,
                        use_keychain: false,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-alice".to_string(),
                        kind: ScopeKind::OwnerGroup,
                        endpoint_id: Some("ep-alice".to_string()),
                        values: vec!["alice".to_string()],
                        protocols: vec![Protocol::Scp],
                        case_insensitive_variants: false,
                        auto_rewrite_url: false,
                        enabled: true,
                    }],
                    notes: None,
                    sign_commits: false,
                    signing_key_path: None,
                },
                Profile {
                    id: "p-work".to_string(),
                    name: "Work".to_string(),
                    color: "#2f6feb".to_string(),
                    git_user_name: "Alice Work".to_string(),
                    git_user_email: "alice@acme.example.com".to_string(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-work".to_string(),
                        key_id: "k-work".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec!["github-acme".to_string()],
                        is_default_host: false,
                        key_path: "~/.ssh/id_ed25519_work".to_string(),
                        identities_only: true,
                        add_keys_to_agent: false,
                        use_keychain: false,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-work".to_string(),
                        kind: ScopeKind::OwnerGroup,
                        endpoint_id: Some("ep-work".to_string()),
                        values: vec!["acme-org".to_string()],
                        protocols: vec![Protocol::Scp],
                        case_insensitive_variants: true,
                        auto_rewrite_url: true,
                        enabled: true,
                    }],
                    notes: None,
                    sign_commits: false,
                    signing_key_path: None,
                },
                Profile {
                    id: "p-carol".to_string(),
                    name: "Carol".to_string(),
                    color: "#8b5cf6".to_string(),
                    git_user_name: "Carol".to_string(),
                    git_user_email: "carol@example.com".to_string(),
                    route_strategy: RouteStrategy::SshCommand,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep-carol".to_string(),
                        key_id: "k-carol".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec![],
                        is_default_host: false,
                        key_path: "~/.ssh/id_ed25519_carol".to_string(),
                        identities_only: true,
                        add_keys_to_agent: false,
                        use_keychain: false,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![MatchScope {
                        id: "sc-carol".to_string(),
                        kind: ScopeKind::OwnerGroup,
                        endpoint_id: Some("ep-carol".to_string()),
                        values: vec!["carol".to_string()],
                        protocols: vec![Protocol::Scp],
                        case_insensitive_variants: false,
                        auto_rewrite_url: false,
                        enabled: true,
                    }],
                    notes: None,
                    sign_commits: false,
                    signing_key_path: None,
                },
            ],
            custom_rules: vec![],
            disabled_rule_conditions: vec![],
            rule_order: vec![],
            managed_profile_ids: vec![],
            ..Default::default()
        };
        let rules = compile_rules(&cfg);
        let home = Path::new("/tmp/home");

        let r_personal = match_route("git@github.com:alice/notes.git", &cfg, &rules, &[], home, None);
        assert_eq!(r_personal.ssh_via.as_deref(), Some("default_host"));
        assert_eq!(r_personal.effective_endpoint_id.as_deref(), Some("ep-alice"));
        assert_eq!(r_personal.effective_key_path.as_deref(), Some("~/.ssh/id_ed25519_personal"));

        let r_work = match_route("git@github.com:acme-org/api.git", &cfg, &rules, &[], home, None);
        assert_eq!(r_work.ssh_via.as_deref(), Some("alias_rewrite"));
        assert_eq!(r_work.rewritten_url.as_deref(), Some("git@github-acme:acme-org/api.git"));
        assert_eq!(r_work.effective_host_alias.as_deref(), Some("github-acme"));
        assert_eq!(r_work.effective_key_path.as_deref(), Some("~/.ssh/id_ed25519_work"));

        let r_carol = match_route("git@github.com:carol/tool.git", &cfg, &rules, &[], home, None);
        assert_eq!(r_carol.ssh_via.as_deref(), Some("ssh_command"));
        assert_eq!(r_carol.effective_key_path.as_deref(), Some("~/.ssh/id_ed25519_carol"));
        assert_eq!(
            r_carol.ssh_resolved.as_ref().map(|s| s.identity_files.as_slice()),
            Some(&["~/.ssh/id_ed25519_carol".to_string()][..])
        );
    }

    #[test]
    fn matches_local_repo_directory_using_git_config_remote() {
        use crate::core::generator::compile_rules;
        use crate::models::{MatchScope, PlatformKind, SshEndpoint};

        let tmp = std::env::temp_dir().join(format!("sshift_matcher_test_{}", std::process::id()));
        let dot_git = tmp.join(".git");
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&dot_git).unwrap();
        fs::write(
            dot_git.join("config"),
            "[remote \"upstream\"]\n\turl = git@github.com:other/lib.git\n[remote \"origin\"]\n\turl = ssh://git@git.example.com:2000/acme/web.git\n",
        )
        .unwrap();

        let remotes = read_repo_remote_urls(&tmp);
        assert_eq!(
            remotes,
            vec![
                "ssh://git@git.example.com:2000/acme/web.git".to_string(),
                "git@github.com:other/lib.git".to_string(),
            ]
        );

        let cfg = ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![Profile {
                id: "p-corp".to_string(),
                name: "Corp".to_string(),
                color: "#2f6feb".to_string(),
                git_user_name: "Alice".to_string(),
                git_user_email: "alice@acme.example.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![SshEndpoint {
                    id: "ep-corp".to_string(),
                    key_id: "k-corp".to_string(),
                    platform: PlatformKind::Gitlab,
                    hostname: "git.example.com".to_string(),
                    port: 2000,
                    user: "git".to_string(),
                    aliases: vec![],
                    is_default_host: true,
                    key_path: "~/.ssh/id_ed25519_corp".to_string(),
                    identities_only: true,
                    add_keys_to_agent: false,
                    use_keychain: false,
                    proxy_jump: None,
                    proxy_command: None,
                    custom_key_settings_url: None,
                }],
                scopes: vec![MatchScope {
                    id: "sc-corp".to_string(),
                    kind: ScopeKind::AllHost,
                    endpoint_id: Some("ep-corp".to_string()),
                    values: vec![],
                    protocols: vec![Protocol::Ssh],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                }],
                notes: None,
                sign_commits: false,
                signing_key_path: None,
            }],
            custom_rules: vec![],
            managed_profile_ids: vec![],
            disabled_rule_conditions: vec![],
            rule_order: vec![],
            ..Default::default()
        };
        let rules = compile_rules(&cfg);
        let res = match_route_with_remotes(
            tmp.to_str().unwrap(),
            &cfg,
            &rules,
            &[],
            Path::new("/tmp/home"),
            &remotes,
            None,
        );
        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(res.winner_profile_id.as_deref(), Some("p-corp"));
        assert_eq!(
            res.detected_remote_url.as_deref(),
            Some("ssh://git@git.example.com:2000/acme/web.git")
        );
        assert_eq!(res.ssh_via.as_deref(), Some("default_host"));
        assert_eq!(res.effective_endpoint_id.as_deref(), Some("ep-corp"));
        assert_eq!(res.effective_key_path.as_deref(), Some("~/.ssh/id_ed25519_corp"));
    }

    #[test]
    fn classifies_windows_path_with_at_sign_as_local_path() {
        assert!(!is_url_input(r"C:\Users\alice@corp\repo"));
        assert!(!is_url_input("/Users/alice@corp:work/repo"));
        assert!(is_url_input("git@github.com:acme-org/repo.git"));
        assert!(is_url_input("ssh://git@github.com/acme-org/repo.git"));
        assert!(is_url_input("https://github.com/acme-org/repo.git"));
    }

    #[test]
    fn matches_wildcard_gitdir_and_external_rule_order() {
        let home = Path::new("/tmp/home");
        assert!(matches_gitdir_pattern(
            "~/work/**",
            "/tmp/home/work/team/app",
            home,
            true
        ));
        assert!(!matches_gitdir_pattern(
            "~/work/app",
            "/tmp/home/work/app2",
            home,
            true
        ));

        let managed = GitIncludeRule {
            id: "m1".to_string(),
            sort_key: "work::gitdir".to_string(),
            profile_id: "work".to_string(),
            profile_name: "Work".to_string(),
            profile_color: "#3b82f6".to_string(),
            scope_id: None,
            kind: RuleKind::Gitdir,
            condition: "gitdir/i:~/work/".to_string(),
            pattern: "~/work/".to_string(),
            target_path: "~/.gitconfig.d/work".to_string(),
            protocol: None,
            auto_generated: true,
            external: false,
            after_managed_block: false,
            resolved_name: None,
            resolved_email: None,
            enabled: true,
            order_index: 0,
        };
        let mut ext_after = managed.clone();
        ext_after.id = "ext-after".to_string();
        ext_after.profile_id = "external:0".to_string();
        ext_after.external = true;
        ext_after.after_managed_block = true;

        let res = match_route(
            "/tmp/home/work/repo",
            &ManagedConfig::default(),
            &[managed],
            &[ext_after],
            home,
            None,
        );
        assert_eq!(res.winner_profile_id.as_deref(), Some("external:0"));
    }

    #[test]
    fn wildmatch_supports_zero_segment_double_star_char_classes_relative_gitdir_and_external_identity() {
        assert!(wildmatch("a/**/b", "a/b", false));
        assert!(wildmatch("a/**/b", "a/x/y/b", false));
        assert!(!wildmatch("a/**/b", "a/xb", false));
        assert!(wildmatch("**/work/**", "/Users/alice/work/repo", false));
        assert!(wildmatch("**/work/**", "work/repo", false));
        assert!(!wildmatch("**/work/**", "/Users/mywork/repo", false));
        assert!(wildmatch("repo-[a-z][!0-9]", "repo-ax", false));
        assert!(!wildmatch("repo-[a-z][!0-9]", "repo-a5", false));

        let home = Path::new("/tmp/home");
        // Relative `gitdir:work/` matches anywhere via implicit `**/`
        assert!(matches_gitdir_pattern("work/", "/tmp/home/projects/work/app", home, true));
        assert!(!matches_gitdir_pattern("work/", "/tmp/home/projects/mywork/app", home, true));
        // `./sub/` resolves relative to home_dir
        assert!(matches_gitdir_pattern("./sub/", "/tmp/home/sub/app", home, true));
        assert!(!matches_gitdir_pattern("./sub/", "/other/sub/app", home, true));

        // External winning rule carries resolved_name & resolved_email
        let ext_rule = GitIncludeRule {
            id: "ext-0".to_string(),
            sort_key: "external:0::gitdir/i:~/ext/".to_string(),
            profile_id: "external:0".to_string(),
            profile_name: "ext@example.com".to_string(),
            profile_color: "#64748b".to_string(),
            scope_id: None,
            kind: RuleKind::Gitdir,
            condition: "gitdir/i:~/ext/".to_string(),
            pattern: "~/ext/".to_string(),
            target_path: "~/.gitconfig-ext".to_string(),
            protocol: None,
            auto_generated: false,
            external: true,
            after_managed_block: true,
            resolved_name: Some("Ext User".to_string()),
            resolved_email: Some("ext@example.com".to_string()),
            enabled: true,
            order_index: 0,
        };
        let res = match_route(
            "/tmp/home/ext/proj",
            &ManagedConfig::default(),
            &[],
            &[ext_rule],
            home,
            None,
        );
        assert_eq!(res.winner_name.as_deref(), Some("Ext User"));
        assert_eq!(res.winner_email.as_deref(), Some("ext@example.com"));
    }
}
