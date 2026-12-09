use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use crate::core::managed_block::{strip_line_ranges, upsert_managed_block};
use crate::core::parser::{contract_tilde, parse_gitconfig, sanitize_profile_id};
use crate::error::{AppError, AppResult};
use crate::models::{
    GitIncludeRule, ManagedConfig, MatchScope, Profile, ProtectionMode, Protocol, RouteStrategy,
    RuleKind, RulePack, RulePackImportMode, RulePackImportPlan, ScopeKind, SshEndpoint,
    StripInstructions,
};

pub const RULE_PACK_SCHEMA: &str = "sshift.rule-pack.v1";

pub fn normalize_gitdir_path(raw: &str) -> String {
    let mut s = raw.trim().trim_matches('"').replace('\\', "/");
    if s.is_empty() {
        return s;
    }
    if !s.ends_with('/') {
        s.push('/');
    }
    s
}

fn quote_ssh_path(path: &str) -> String {
    let trimmed = path.trim().trim_matches('"');
    if trimmed.contains(' ') {
        format!("\"{trimmed}\"")
    } else {
        trimmed.to_string()
    }
}

pub(crate) fn case_variants(value: &str, include_variants: bool) -> Vec<String> {
    let trimmed = value.trim().trim_matches('/');
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = vec![trimmed.to_string()];
    if include_variants {
        let lower = trimmed.to_lowercase();
        if lower != trimmed {
            out.push(lower);
        }
    }
    out
}

pub(crate) fn resolve_scope_endpoints<'a>(profile: &'a Profile, scope: &MatchScope) -> Vec<&'a SshEndpoint> {
    if let Some(ref ep_id) = scope.endpoint_id {
        profile
            .endpoints
            .iter()
            .filter(|e| &e.id == ep_id)
            .collect()
    } else {
        profile.endpoints.iter().collect()
    }
}

fn target_hosts_for_endpoint(ep: &SshEndpoint, include_hostname_always: bool) -> Vec<(String, bool)> {
    // Returns (host_token, is_alias)
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let hn = ep.hostname.trim().to_string();
    if !hn.is_empty() && (include_hostname_always || ep.is_default_host || ep.aliases.is_empty()) {
        if seen.insert(hn.to_lowercase()) {
            out.push((hn, false));
        }
    }
    for alias in &ep.aliases {
        let a = alias.trim().to_string();
        if !a.is_empty() && seen.insert(a.to_lowercase()) {
            out.push((a, true));
        }
    }
    out
}

pub fn rule_sort_key(profile_id: &str, condition: &str) -> String {
    format!("{profile_id}::{condition}")
}

/// Format an SSH key path for Git `core.sshCommand` without quoting leading `~/`
/// (so POSIX shells properly expand tilde).
pub fn format_ssh_command_key_arg(raw_path: &str) -> String {
    let key = raw_path.trim().trim_matches('"').replace('\\', "/");
    if !key.contains(' ') {
        return key;
    }
    if let Some(rest) = key.strip_prefix("~/") {
        format!("~/\\\"{rest}\\\"")
    } else {
        format!("\\\"{key}\\\"")
    }
}

/// Compile all managed `includeIf` rules from the 4-layer model + custom rules.
///
/// Default ordering is broadest -> most specific (since Git evaluates `includeIf`
/// sequentially and later matches win):
///   0: `gitdir/i:` (shorter parent paths before deeper child paths)
///   1: `all_host`
///   2: `alias_only`
///   3: `owner_group`
///   4: `single_repo`
///   5: `custom` manual rules
///
/// If `config.rule_order` is non-empty (set via drag-and-drop reordering), known rules
/// follow the user's explicit order and any newly added rules follow by specificity.
pub fn compile_rules(config: &ManagedConfig) -> Vec<GitIncludeRule> {
    let disabled_set: HashSet<&str> = config
        .disabled_rule_conditions
        .iter()
        .map(|s| s.as_str())
        .collect();

    struct StagedRule {
        tier: u8,
        gitdir_len: usize,
        seq: usize,
        rule: GitIncludeRule,
    }

    let mut staged: Vec<StagedRule> = Vec::new();
    let mut seq_counter = 0usize;

    let mut push_rule = |tier: u8,
                         profile: &Profile,
                         scope_id: Option<String>,
                         kind: RuleKind,
                         condition: String,
                         pattern: String,
                         protocol: Option<Protocol>,
                         auto_generated: bool,
                         enabled: bool,
                         seen_profile: &mut HashSet<String>| {
        if !seen_profile.insert(condition.clone()) {
            return;
        }
        let pid = sanitize_profile_id(&profile.id);
        let sort_key = rule_sort_key(&profile.id, &condition);
        let is_enabled = profile.enabled
            && enabled
            && !disabled_set.contains(condition.as_str())
            && !disabled_set.contains(sort_key.as_str());
        let gitdir_len = if kind == RuleKind::Gitdir {
            pattern.len()
        } else {
            0
        };
        staged.push(StagedRule {
            tier,
            gitdir_len,
            seq: seq_counter,
            rule: GitIncludeRule {
                id: format!("rule-{}-{}", pid, seq_counter),
                sort_key,
                profile_id: profile.id.clone(),
                profile_name: profile.name.clone(),
                profile_color: profile.color.clone(),
                scope_id,
                kind,
                condition,
                pattern,
                target_path: format!("~/.gitconfig.d/{pid}"),
                protocol,
                auto_generated,
                external: false,
                enabled: is_enabled,
                order_index: seq_counter,
            },
        });
        seq_counter += 1;
    };

    for profile in &config.profiles {
        let mut seen = HashSet::new();
        for scope in &profile.scopes {
            if scope.kind == ScopeKind::Gitdir {
                for raw_dir in &scope.values {
                    let norm = normalize_gitdir_path(raw_dir);
                    if norm.is_empty() {
                        continue;
                    }
                    let cond = format!("gitdir/i:{norm}");
                    push_rule(
                        0,
                        profile,
                        Some(scope.id.clone()),
                        RuleKind::Gitdir,
                        cond,
                        norm,
                        None,
                        true,
                        scope.enabled,
                        &mut seen,
                    );
                }
                continue;
            }

            let endpoints = resolve_scope_endpoints(profile, scope);
            for ep in endpoints {
                let user = if ep.user.trim().is_empty() {
                    "git"
                } else {
                    ep.user.trim()
                };
                let hn = ep.hostname.trim();
                let port = ep.port;
                let has_ssh = scope.protocols.contains(&Protocol::Ssh);
                let has_scp = scope.protocols.contains(&Protocol::Scp);
                let has_https = scope.protocols.contains(&Protocol::Https);

                match scope.kind {
                    ScopeKind::AllHost => {
                        // Guard multi-account platforms (e.g. multiple GitHub accounts):
                        // if this endpoint is NOT the default host and defines aliases,
                        // only emit alias wildcards so it cannot hijack `github.com`.
                        let hosts = target_hosts_for_endpoint(ep, false);
                        for (host, is_alias) in hosts {
                            if has_ssh {
                                let pat = if !is_alias && port != 22 {
                                    format!("ssh://{user}@{host}:{port}/**")
                                } else {
                                    format!("ssh://{user}@{host}/**")
                                };
                                push_rule(
                                    1,
                                    profile,
                                    Some(scope.id.clone()),
                                    RuleKind::RemoteUrl,
                                    format!("hasconfig:remote.*.url:{pat}"),
                                    pat,
                                    Some(Protocol::Ssh),
                                    true,
                                    scope.enabled,
                                    &mut seen,
                                );
                            }
                            if has_scp {
                                let pat = format!("{user}@{host}:*/**");
                                push_rule(
                                    1,
                                    profile,
                                    Some(scope.id.clone()),
                                    RuleKind::RemoteUrl,
                                    format!("hasconfig:remote.*.url:{pat}"),
                                    pat,
                                    Some(Protocol::Scp),
                                    true,
                                    scope.enabled,
                                    &mut seen,
                                );
                            }
                            if has_https && !is_alias && !hn.is_empty() {
                                let pat = format!("https://{hn}/**");
                                push_rule(
                                    1,
                                    profile,
                                    Some(scope.id.clone()),
                                    RuleKind::RemoteUrl,
                                    format!("hasconfig:remote.*.url:{pat}"),
                                    pat,
                                    Some(Protocol::Https),
                                    true,
                                    scope.enabled,
                                    &mut seen,
                                );
                                if port != 22 && port != 443 && port != 80 {
                                    let pat_port = format!("https://{hn}:{port}/**");
                                    push_rule(
                                        1,
                                        profile,
                                        Some(scope.id.clone()),
                                        RuleKind::RemoteUrl,
                                        format!("hasconfig:remote.*.url:{pat_port}"),
                                        pat_port,
                                        Some(Protocol::Https),
                                        true,
                                        scope.enabled,
                                        &mut seen,
                                    );
                                }
                            }
                        }
                    }
                    ScopeKind::AliasOnly => {
                        for alias in &ep.aliases {
                            let a = alias.trim();
                            if a.is_empty() {
                                continue;
                            }
                            if has_ssh {
                                let pat = format!("ssh://{user}@{a}/**");
                                push_rule(
                                    2,
                                    profile,
                                    Some(scope.id.clone()),
                                    RuleKind::RemoteUrl,
                                    format!("hasconfig:remote.*.url:{pat}"),
                                    pat,
                                    Some(Protocol::Ssh),
                                    true,
                                    scope.enabled,
                                    &mut seen,
                                );
                            }
                            if has_scp {
                                let pat = format!("{user}@{a}:*/**");
                                push_rule(
                                    2,
                                    profile,
                                    Some(scope.id.clone()),
                                    RuleKind::RemoteUrl,
                                    format!("hasconfig:remote.*.url:{pat}"),
                                    pat,
                                    Some(Protocol::Scp),
                                    true,
                                    scope.enabled,
                                    &mut seen,
                                );
                            }
                        }
                    }
                    ScopeKind::OwnerGroup => {
                        let hosts = target_hosts_for_endpoint(ep, true);
                        for raw_owner in &scope.values {
                            for owner in case_variants(raw_owner, scope.case_insensitive_variants) {
                                for (host, is_alias) in &hosts {
                                    if has_ssh {
                                        let pat = if !*is_alias && port != 22 {
                                            format!("ssh://{user}@{host}:{port}/{owner}/**")
                                        } else {
                                            format!("ssh://{user}@{host}/{owner}/**")
                                        };
                                        push_rule(
                                            3,
                                            profile,
                                            Some(scope.id.clone()),
                                            RuleKind::RemoteUrl,
                                            format!("hasconfig:remote.*.url:{pat}"),
                                            pat,
                                            Some(Protocol::Ssh),
                                            true,
                                            scope.enabled,
                                            &mut seen,
                                        );
                                    }
                                    if has_scp {
                                        let pat = format!("{user}@{host}:{owner}/**");
                                        push_rule(
                                            3,
                                            profile,
                                            Some(scope.id.clone()),
                                            RuleKind::RemoteUrl,
                                            format!("hasconfig:remote.*.url:{pat}"),
                                            pat,
                                            Some(Protocol::Scp),
                                            true,
                                            scope.enabled,
                                            &mut seen,
                                        );
                                    }
                                }
                                if has_https && !hn.is_empty() {
                                    let pat = format!("https://{hn}/{owner}/**");
                                    push_rule(
                                        3,
                                        profile,
                                        Some(scope.id.clone()),
                                        RuleKind::RemoteUrl,
                                        format!("hasconfig:remote.*.url:{pat}"),
                                        pat,
                                        Some(Protocol::Https),
                                        true,
                                        scope.enabled,
                                        &mut seen,
                                    );
                                }
                            }
                        }
                    }
                    ScopeKind::SingleRepo => {
                        let hosts = target_hosts_for_endpoint(ep, true);
                        for raw_repo in &scope.values {
                            let stripped = raw_repo
                                .trim()
                                .trim_matches('/')
                                .strip_suffix(".git")
                                .unwrap_or_else(|| raw_repo.trim().trim_matches('/'));
                            for repo in case_variants(stripped, scope.case_insensitive_variants) {
                                for (host, is_alias) in &hosts {
                                    if has_ssh {
                                        let base = if !*is_alias && port != 22 {
                                            format!("ssh://{user}@{host}:{port}/{repo}")
                                        } else {
                                            format!("ssh://{user}@{host}/{repo}")
                                        };
                                        for pat in [base.clone(), format!("{base}.git")] {
                                            push_rule(
                                                4,
                                                profile,
                                                Some(scope.id.clone()),
                                                RuleKind::RemoteUrl,
                                                format!("hasconfig:remote.*.url:{pat}"),
                                                pat,
                                                Some(Protocol::Ssh),
                                                true,
                                                scope.enabled,
                                                &mut seen,
                                            );
                                        }
                                    }
                                    if has_scp {
                                        let base = format!("{user}@{host}:{repo}");
                                        for pat in [base.clone(), format!("{base}.git")] {
                                            push_rule(
                                                4,
                                                profile,
                                                Some(scope.id.clone()),
                                                RuleKind::RemoteUrl,
                                                format!("hasconfig:remote.*.url:{pat}"),
                                                pat,
                                                Some(Protocol::Scp),
                                                true,
                                                scope.enabled,
                                                &mut seen,
                                            );
                                        }
                                    }
                                }
                                if has_https && !hn.is_empty() {
                                    let base = format!("https://{hn}/{repo}");
                                    for pat in [base.clone(), format!("{base}.git")] {
                                        push_rule(
                                            4,
                                            profile,
                                            Some(scope.id.clone()),
                                            RuleKind::RemoteUrl,
                                            format!("hasconfig:remote.*.url:{pat}"),
                                            pat,
                                            Some(Protocol::Https),
                                            true,
                                            scope.enabled,
                                            &mut seen,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    ScopeKind::Gitdir => {}
                }
            }
        }
    }

    // Manual custom rules default to tier 5 (highest auto precedence).
    for cr in &config.custom_rules {
        if let Some(profile) = config.profiles.iter().find(|p| p.id == cr.profile_id) {
            let pid = sanitize_profile_id(&profile.id);
            let (cond, pat, proto) = match cr.kind {
                RuleKind::Gitdir => {
                    let norm = normalize_gitdir_path(&cr.pattern);
                    (format!("gitdir/i:{norm}"), norm, None)
                }
                RuleKind::RemoteUrl => {
                    let p = cr.pattern.trim().to_string();
                    let proto = if p.starts_with("ssh://") {
                        Some(Protocol::Ssh)
                    } else if p.starts_with("http://") || p.starts_with("https://") {
                        Some(Protocol::Https)
                    } else {
                        Some(Protocol::Scp)
                    };
                    (format!("hasconfig:remote.*.url:{p}"), p, proto)
                }
            };
            let sort_key = rule_sort_key(&profile.id, &cond);
            let gitdir_len = if cr.kind == RuleKind::Gitdir {
                pat.len()
            } else {
                0
            };
            staged.push(StagedRule {
                tier: 5,
                gitdir_len,
                seq: seq_counter,
                rule: GitIncludeRule {
                    id: cr.id.clone(),
                    sort_key,
                    profile_id: profile.id.clone(),
                    profile_name: profile.name.clone(),
                    profile_color: profile.color.clone(),
                    scope_id: None,
                    kind: cr.kind,
                    condition: cond,
                    pattern: pat,
                    target_path: format!("~/.gitconfig.d/{pid}"),
                    protocol: proto,
                    auto_generated: false,
                    external: false,
                    enabled: profile.enabled && cr.enabled,
                    order_index: seq_counter,
                },
            });
            seq_counter += 1;
        }
    }

    if config.rule_order.is_empty() {
        staged.sort_by_key(|s| (s.tier, s.gitdir_len, s.seq));
    } else {
        let order_map: std::collections::HashMap<&str, usize> = config
            .rule_order
            .iter()
            .enumerate()
            .map(|(idx, k)| (k.as_str(), idx))
            .collect();
        staged.sort_by_key(|s| {
            let explicit = order_map
                .get(s.rule.sort_key.as_str())
                .or_else(|| order_map.get(s.rule.condition.as_str()))
                .copied()
                .unwrap_or(usize::MAX);
            (explicit, s.tier, s.gitdir_len, s.seq)
        });
    }

    staged
        .into_iter()
        .enumerate()
        .map(|(idx, mut s)| {
            s.rule.order_index = idx;
            s.rule
        })
        .collect()
}

/// Generate the inner content for the `~/.ssh/config` managed block.
pub fn generate_ssh_managed_inner(config: &ManagedConfig) -> String {
    let mut blocks = Vec::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        for ep in &profile.endpoints {
            let hn = ep.hostname.trim();
            if hn.is_empty() {
                continue;
            }
            let mut host_tokens = Vec::new();
            let mut seen = HashSet::new();
            if ep.is_default_host && seen.insert(hn.to_lowercase()) {
                host_tokens.push(hn.to_string());
            }
            for alias in &ep.aliases {
                let a = alias.trim();
                if !a.is_empty() && seen.insert(a.to_lowercase()) {
                    host_tokens.push(a.to_string());
                }
            }
            if host_tokens.is_empty() {
                // For `core.sshCommand` routing without default host or aliases, skip emitting
                // a duplicate `Host <hostname>` block — SSH key pinning lives in `.gitconfig.d/<id>`.
                if profile.route_strategy == RouteStrategy::SshCommand {
                    continue;
                }
                host_tokens.push(hn.to_string());
            }

            let mut lines = Vec::new();
            lines.push(format!(
                "# SSHift profile: {} ({})",
                sanitize_profile_id(&profile.id),
                profile.name.trim()
            ));
            lines.push(format!("Host {}", host_tokens.join(" ")));
            lines.push(format!("    HostName {hn}"));
            let user = if ep.user.trim().is_empty() {
                "git"
            } else {
                ep.user.trim()
            };
            lines.push(format!("    User {user}"));
            if ep.port != 22 {
                lines.push(format!("    Port {}", ep.port));
            }
            if !ep.key_path.trim().is_empty() {
                lines.push(format!("    IdentityFile {}", quote_ssh_path(&ep.key_path)));
            }
            if ep.identities_only {
                lines.push("    IdentitiesOnly yes".to_string());
            }
            if ep.add_keys_to_agent {
                lines.push("    AddKeysToAgent yes".to_string());
            }
            if ep.use_keychain {
                lines.push("    UseKeychain yes".to_string());
            }
            if let Some(ref pj) = ep.proxy_jump {
                if !pj.trim().is_empty() {
                    lines.push(format!("    ProxyJump {}", pj.trim()));
                }
            }
            if let Some(ref pc) = ep.proxy_command {
                if !pc.trim().is_empty() {
                    lines.push(format!("    ProxyCommand {}", pc.trim()));
                }
            }
            blocks.push(lines.join("\n"));
        }
    }

    if blocks.is_empty() {
        String::new()
    } else {
        format!(
            "# Managed by SSHift — standard OpenSSH syntax\n\n{}",
            blocks.join("\n\n")
        )
    }
}

/// Generate the inner content for the `~/.gitconfig` managed block.
pub fn generate_gitconfig_managed_inner(
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
) -> String {
    let mut sections = Vec::new();
    sections.push("# Managed by SSHift — standard Git includeIf routing".to_string());

    match config.protection_mode {
        ProtectionMode::Strict => {
            sections.push("[user]\n\tuseConfigOnly = true".to_string());
        }
        ProtectionMode::DefaultFallback => {
            let fallback = config
                .default_profile_id
                .as_deref()
                .and_then(|id| config.profiles.iter().find(|p| p.id == id && p.enabled))
                .or_else(|| config.profiles.iter().find(|p| p.enabled));
            if let Some(p) = fallback {
                let mut u = vec!["[user]".to_string()];
                if !p.git_user_name.trim().is_empty() {
                    u.push(format!("\tname = {}", p.git_user_name.trim()));
                }
                if !p.git_user_email.trim().is_empty() {
                    u.push(format!("\temail = {}", p.git_user_email.trim()));
                }
                u.push("\tuseConfigOnly = false".to_string());
                sections.push(u.join("\n"));
            }
        }
        ProtectionMode::ReadOnly => {}
    }

    // Optional native Git `url.<alias>.insteadOf` rules for seamless clone/push with original URLs
    let mut instead_of_blocks = Vec::new();
    let mut seen_io = HashSet::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        for scope in profile
            .scopes
            .iter()
            .filter(|s| s.enabled && s.auto_rewrite_url)
        {
            if !matches!(scope.kind, ScopeKind::OwnerGroup | ScopeKind::SingleRepo) {
                continue;
            }
            let endpoints = resolve_scope_endpoints(profile, scope);
            let has_ssh = scope.protocols.contains(&Protocol::Ssh);
            let has_scp = scope.protocols.contains(&Protocol::Scp);
            for ep in endpoints {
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
                        if scope.kind == ScopeKind::OwnerGroup {
                            if has_scp {
                                let from = format!("{user}@{hn}:{val}/");
                                let to = format!("{user}@{alias}:{val}/");
                                if seen_io.insert(from.clone()) {
                                    instead_of_blocks.push(format!(
                                        "[url \"{to}\"]\n\tinsteadOf = {from}"
                                    ));
                                }
                            }
                            if has_ssh {
                                let from = if ep.port != 22 {
                                    format!("ssh://{user}@{hn}:{}/{val}/", ep.port)
                                } else {
                                    format!("ssh://{user}@{hn}/{val}/")
                                };
                                let to = format!("ssh://{user}@{alias}/{val}/");
                                if seen_io.insert(from.clone()) {
                                    instead_of_blocks.push(format!(
                                        "[url \"{to}\"]\n\tinsteadOf = {from}"
                                    ));
                                }
                            }
                        } else if scope.kind == ScopeKind::SingleRepo {
                            // Use exact `.git` suffix so prefix matching never collides with `repo2`.
                            if has_scp {
                                let from = format!("{user}@{hn}:{val}.git");
                                let to = format!("{user}@{alias}:{val}.git");
                                if seen_io.insert(from.clone()) {
                                    instead_of_blocks.push(format!(
                                        "[url \"{to}\"]\n\tinsteadOf = {from}"
                                    ));
                                }
                            }
                            if has_ssh {
                                let from = if ep.port != 22 {
                                    format!("ssh://{user}@{hn}:{}/{val}.git", ep.port)
                                } else {
                                    format!("ssh://{user}@{hn}/{val}.git")
                                };
                                let to = format!("ssh://{user}@{alias}/{val}.git");
                                if seen_io.insert(from.clone()) {
                                    instead_of_blocks.push(format!(
                                        "[url \"{to}\"]\n\tinsteadOf = {from}"
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if !instead_of_blocks.is_empty() {
        sections.push(format!(
            "# Automatic SSH alias URL rewrites (paste original URLs directly)\n{}",
            instead_of_blocks.join("\n\n")
        ));
    }

    let enabled_rules: Vec<&GitIncludeRule> = compiled_rules.iter().filter(|r| r.enabled).collect();
    if !enabled_rules.is_empty() {
        let mut rule_blocks = Vec::new();
        for rule in enabled_rules {
            let escaped_cond = rule.condition.replace('\\', "\\\\").replace('"', "\\\"");
            rule_blocks.push(format!(
                "[includeIf \"{escaped_cond}\"]\n\tpath = {}",
                rule.target_path
            ));
        }
        sections.push(rule_blocks.join("\n\n"));
    }

    if sections.len() == 1 {
        String::new()
    } else {
        sections.join("\n\n")
    }
}

/// Generate a `~/.gitconfig.d/<id>` identity file for a Profile.
pub fn generate_identity_file(profile: &Profile) -> String {
    let pid = sanitize_profile_id(&profile.id);
    let mut lines = vec![
        format!("# Generated by SSHift — Profile: {} ({pid})", profile.name.trim()),
        "[user]".to_string(),
        format!("\tname = {}", profile.git_user_name.trim()),
        format!("\temail = {}", profile.git_user_email.trim()),
    ];

    let resolved_signing_pub = if profile.sign_commits {
        let base = profile
            .signing_key_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                profile
                    .endpoints
                    .first()
                    .map(|e| e.key_path.trim())
                    .filter(|s| !s.is_empty())
            });
        base.map(|raw| {
            let norm = raw.trim_matches('"').replace('\\', "/");
            if norm.ends_with(".pub") {
                norm
            } else {
                format!("{norm}.pub")
            }
        })
    } else {
        None
    };

    if let Some(ref pub_key) = resolved_signing_pub {
        lines.push(format!("\tsigningkey = {pub_key}"));
    }

    if resolved_signing_pub.is_some() {
        lines.push(String::new());
        lines.push("[gpg]".to_string());
        lines.push("\tformat = ssh".to_string());
        lines.push(String::new());
        lines.push("[commit]".to_string());
        lines.push("\tgpgsign = true".to_string());
    }

    if profile.route_strategy == RouteStrategy::SshCommand {
        if let Some(ep) = profile.endpoints.first() {
            if !ep.key_path.trim().is_empty() {
                let key_arg = format_ssh_command_key_arg(&ep.key_path);
                let mut cmd = format!("ssh -i {key_arg} -o IdentitiesOnly=yes");
                if ep.port != 22 {
                    cmd.push_str(&format!(" -p {}", ep.port));
                }
                lines.push(String::new());
                lines.push("[core]".to_string());
                lines.push(format!("\tsshCommand = \"{cmd}\""));
            }
        }
    }

    lines.push(String::new());
    lines.join("\n")
}

/// Sanitize a local key path into a portable `~/.ssh/<filename>` hint (never leaking local user paths).
fn sanitize_portable_key_path(raw: &str, home_dir: &Path) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let contracted = contract_tilde(Path::new(trimmed), home_dir);
    if contracted.starts_with("~/") {
        return contracted;
    }
    let fname = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if fname.is_empty() {
        String::new()
    } else {
        format!("~/.ssh/{fname}")
    }
}

/// Export a sanitized JSON rule pack (strictly zero private keys or local home path leaks).
pub fn build_rule_pack(config: &ManagedConfig, home_dir: &Path, app_version: &str) -> RulePack {
    let profiles = config
        .profiles
        .iter()
        .map(|p| {
            let mut copy = p.clone();
            copy.endpoints = copy
                .endpoints
                .into_iter()
                .map(|mut ep| {
                    ep.key_path = sanitize_portable_key_path(&ep.key_path, home_dir);
                    ep
                })
                .collect();
            copy.signing_key_path = copy
                .signing_key_path
                .map(|s| sanitize_portable_key_path(&s, home_dir))
                .filter(|s| !s.is_empty());
            copy.scopes = copy
                .scopes
                .into_iter()
                .map(|mut sc| {
                    if sc.kind == ScopeKind::Gitdir {
                        sc.values = sc
                            .values
                            .into_iter()
                            .map(|v| normalize_gitdir_path(&contract_tilde(Path::new(&v), home_dir)))
                            .collect();
                    }
                    sc
                })
                .collect();
            copy
        })
        .collect();

    RulePack {
        schema: RULE_PACK_SCHEMA.to_string(),
        exported_at: chrono::Utc::now().to_rfc3339(),
        app_version: app_version.to_string(),
        protection_mode: config.protection_mode,
        default_profile_id: config.default_profile_id.clone(),
        profiles,
        custom_rules: config.custom_rules.clone(),
        rule_order: config.rule_order.clone(),
    }
}

pub fn reject_if_contains_private_key(text: &str) -> AppResult<()> {
    let upper = text.to_uppercase();
    if upper.contains("PRIVATE KEY-----") {
        return Err(AppError::Validation(
            "Refusing to process content containing a private key block; rule packs must never hold private keys"
                .to_string(),
        ));
    }
    Ok(())
}

/// Parse & merge/replace a JSON rule pack without modifying disk (caller presents Diff preview).
pub fn prepare_rule_pack_import(
    current: &ManagedConfig,
    raw_json: &str,
    mode: RulePackImportMode,
) -> AppResult<RulePackImportPlan> {
    reject_if_contains_private_key(raw_json)?;
    let pack: RulePack = serde_json::from_str(raw_json)
        .map_err(|e| AppError::Validation(format!("Invalid rule pack JSON: {e}")))?;

    if !pack.schema.starts_with("sshift.rule-pack.") {
        return Err(AppError::Validation(format!(
            "Unsupported rule pack schema: '{}'",
            pack.schema
        )));
    }

    let total_in_pack = pack.profiles.len();
    let mut added_profiles = Vec::new();
    let mut skipped_profiles = Vec::new();
    let mut renamed_profiles = Vec::new();
    let mut added_custom_rules = 0usize;

    let next_config = match mode {
        RulePackImportMode::Replace => {
            for p in &pack.profiles {
                added_profiles.push(p.name.clone());
            }
            added_custom_rules = pack.custom_rules.len();
            ManagedConfig {
                protection_mode: if pack.protection_mode == ProtectionMode::ReadOnly {
                    ProtectionMode::Strict
                } else {
                    pack.protection_mode
                },
                default_profile_id: pack.default_profile_id,
                profiles: pack.profiles,
                custom_rules: pack.custom_rules,
                managed_profile_ids: current.managed_profile_ids.clone(),
                disabled_rule_conditions: Vec::new(),
                rule_order: pack.rule_order,
            }
        }
        RulePackImportMode::Merge => {
            let mut merged = current.clone();
            if merged.protection_mode == ProtectionMode::ReadOnly {
                merged.protection_mode = if pack.protection_mode == ProtectionMode::ReadOnly {
                    ProtectionMode::Strict
                } else {
                    pack.protection_mode
                };
            }
            let mut id_remap: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            let mut used_ids: HashSet<String> = merged
                .profiles
                .iter()
                .map(|p| sanitize_profile_id(&p.id))
                .collect();

            for mut incoming in pack.profiles {
                let orig_id = incoming.id.clone();
                let clean_id = sanitize_profile_id(&orig_id);
                let exact_dup = merged.profiles.iter().any(|existing| {
                    sanitize_profile_id(&existing.id) == clean_id
                        && existing
                            .git_user_email
                            .eq_ignore_ascii_case(&incoming.git_user_email)
                });
                if exact_dup {
                    skipped_profiles.push(incoming.name.clone());
                    id_remap.insert(orig_id, clean_id);
                    continue;
                }

                let mut final_id = clean_id.clone();
                if used_ids.contains(&final_id) {
                    let mut n = 2usize;
                    while used_ids.contains(&format!("{clean_id}-{n}")) {
                        n += 1;
                    }
                    final_id = format!("{clean_id}-{n}");
                    renamed_profiles.push(format!("{clean_id} → {final_id}"));
                }
                used_ids.insert(final_id.clone());
                id_remap.insert(orig_id, final_id.clone());
                incoming.id = final_id;
                added_profiles.push(incoming.name.clone());
                merged.profiles.push(incoming);
            }

            for mut cr in pack.custom_rules {
                if let Some(mapped) = id_remap.get(&cr.profile_id) {
                    cr.profile_id = mapped.clone();
                }
                let exists = merged.custom_rules.iter().any(|e| {
                    e.profile_id == cr.profile_id
                        && e.kind == cr.kind
                        && e.pattern.eq_ignore_ascii_case(&cr.pattern)
                });
                if !exists {
                    merged.custom_rules.push(cr);
                    added_custom_rules += 1;
                }
            }
            merged
        }
    };

    Ok(RulePackImportPlan {
        next_config,
        pack_exported_at: pack.exported_at,
        pack_app_version: pack.app_version,
        total_in_pack,
        added_profiles,
        skipped_profiles,
        renamed_profiles,
        added_custom_rules,
    })
}

#[derive(Debug, Clone)]
pub struct PlannedFile {
    pub path: PathBuf,
    pub display_path: String,
    pub original: Option<String>,
    pub proposed: Option<String>,
    /// True if file should have strict 0600 permissions (e.g. ~/.ssh/config)
    pub strict_perm: bool,
}

#[derive(Debug, Clone)]
pub struct PathContext {
    pub home_dir: PathBuf,
    pub ssh_dir: PathBuf,
    pub ssh_config_path: PathBuf,
    pub gitconfig_path: PathBuf,
    pub gitconfig_d_dir: PathBuf,
    pub app_data_dir: PathBuf,
}

impl PathContext {
    pub fn from_dirs(home_dir: PathBuf, app_data_dir: PathBuf) -> Self {
        let ssh_dir = home_dir.join(".ssh");
        let ssh_config_path = ssh_dir.join("config");
        let gitconfig_path = home_dir.join(".gitconfig");
        let gitconfig_d_dir = home_dir.join(".gitconfig.d");
        Self {
            home_dir,
            ssh_dir,
            ssh_config_path,
            gitconfig_path,
            gitconfig_d_dir,
            app_data_dir,
        }
    }

    pub fn display_path(&self, path: &Path) -> String {
        contract_tilde(path, &self.home_dir)
    }

    pub fn store_path(&self) -> PathBuf {
        self.app_data_dir.join("state.json")
    }

    pub fn snapshots_dir(&self) -> PathBuf {
        self.app_data_dir.join("snapshots")
    }
}

/// Build the complete planned set of native file writes/deletions without mutating disk.
pub fn build_apply_plan(
    paths: &PathContext,
    config: &ManagedConfig,
    previous_managed_ids: &[String],
    strip: Option<&StripInstructions>,
) -> (Vec<PlannedFile>, Vec<GitIncludeRule>) {
    let compiled_rules = compile_rules(config);
    let mut planned = Vec::new();

    // 1. ~/.ssh/config
    let orig_ssh = std::fs::read_to_string(&paths.ssh_config_path).ok();
    let ssh_base = match (&orig_ssh, strip) {
        (Some(text), Some(s)) if !s.ssh_config_ranges.is_empty() => {
            strip_line_ranges(text, &s.ssh_config_ranges)
        }
        (Some(text), _) => text.clone(),
        (None, _) => String::new(),
    };
    let ssh_inner = generate_ssh_managed_inner(config);
    let new_ssh = upsert_managed_block(&ssh_base, &ssh_inner);
    let proposed_ssh = if orig_ssh.is_none() && new_ssh.is_empty() {
        None
    } else {
        Some(new_ssh)
    };
    planned.push(PlannedFile {
        path: paths.ssh_config_path.clone(),
        display_path: paths.display_path(&paths.ssh_config_path),
        original: orig_ssh,
        proposed: proposed_ssh,
        strict_perm: true,
    });

    // 2. ~/.gitconfig
    let orig_git = std::fs::read_to_string(&paths.gitconfig_path).ok();
    let mut git_ranges = strip
        .map(|s| s.gitconfig_ranges.clone())
        .unwrap_or_default();
    let should_strip_global_user = strip.map(|s| s.strip_external_global_user).unwrap_or(false)
        || config.protection_mode == ProtectionMode::Strict
        || (config.protection_mode == ProtectionMode::DefaultFallback
            && config.default_profile_id.is_some());

    if should_strip_global_user {
        if let Some(ref text) = orig_git {
            let parsed = parse_gitconfig(text, &paths.home_dir);
            git_ranges.extend(parsed.external_global_user_line_ranges);
        }
    }

    let git_base = match &orig_git {
        Some(text) if !git_ranges.is_empty() => strip_line_ranges(text, &git_ranges),
        Some(text) => text.clone(),
        None => String::new(),
    };
    let git_inner = generate_gitconfig_managed_inner(config, &compiled_rules);
    let new_git = upsert_managed_block(&git_base, &git_inner);
    let proposed_git = if orig_git.is_none() && new_git.is_empty() {
        None
    } else {
        Some(new_git)
    };
    planned.push(PlannedFile {
        path: paths.gitconfig_path.clone(),
        display_path: paths.display_path(&paths.gitconfig_path),
        original: orig_git,
        proposed: proposed_git,
        strict_perm: false,
    });

    // 3. ~/.gitconfig.d/<profile_id> (active & previously managed)
    let mut desired_files: BTreeMap<String, String> = BTreeMap::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        let pid = sanitize_profile_id(&profile.id);
        desired_files.insert(pid, generate_identity_file(profile));
    }

    let mut all_ids: HashSet<String> = desired_files.keys().cloned().collect();
    for old in previous_managed_ids {
        all_ids.insert(sanitize_profile_id(old));
    }
    for old in &config.managed_profile_ids {
        all_ids.insert(sanitize_profile_id(old));
    }

    let mut sorted_ids: Vec<String> = all_ids.into_iter().collect();
    sorted_ids.sort();

    for pid in sorted_ids {
        let file_path = paths.gitconfig_d_dir.join(&pid);
        let original = std::fs::read_to_string(&file_path).ok();
        let proposed = desired_files.get(&pid).cloned();
        // Only delete if it currently exists AND was generated/tracked by SSHift
        let final_proposed = match (&original, proposed) {
            (_, Some(p)) => Some(p),
            (Some(_), None) => None,
            (None, None) => continue,
        };
        planned.push(PlannedFile {
            path: file_path.clone(),
            display_path: paths.display_path(&file_path),
            original,
            proposed: final_proposed,
            strict_perm: false,
        });
    }

    (planned, compiled_rules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::PlatformKind;

    fn sample_config() -> ManagedConfig {
        ManagedConfig {
            protection_mode: ProtectionMode::Strict,
            default_profile_id: None,
            profiles: vec![
                Profile {
                    id: "personal".to_string(),
                    name: "Personal GitHub".to_string(),
                    color: "#3b82f6".to_string(),
                    git_user_name: "Alice".to_string(),
                    git_user_email: "alice@example.com".to_string(),
                    route_strategy: RouteStrategy::SshAlias,
                    enabled: true,
                    endpoints: vec![SshEndpoint {
                        id: "ep1".to_string(),
                        key_id: "id_ed25519_personal".to_string(),
                        key_path: "~/.ssh/id_ed25519_personal".to_string(),
                        platform: PlatformKind::Github,
                        hostname: "github.com".to_string(),
                        port: 22,
                        user: "git".to_string(),
                        aliases: vec!["github-alice".to_string()],
                        is_default_host: true,
                        identities_only: true,
                        use_keychain: true,
                        add_keys_to_agent: true,
                        proxy_jump: None,
                        proxy_command: None,
                        custom_key_settings_url: None,
                    }],
                    scopes: vec![
                        MatchScope {
                            id: "s1".to_string(),
                            endpoint_id: Some("ep1".to_string()),
                            kind: ScopeKind::OwnerGroup,
                            values: vec!["AliceOrg".to_string()],
                            protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
                            case_insensitive_variants: true,
                            auto_rewrite_url: false,
                            enabled: true,
                        },
                        MatchScope {
                            id: "s2".to_string(),
                            endpoint_id: None,
                            kind: ScopeKind::Gitdir,
                            values: vec!["C:\\Projects\\personal".to_string()],
                            protocols: vec![],
                            case_insensitive_variants: false,
                            auto_rewrite_url: false,
                            enabled: true,
                        },
                    ],
                    notes: None,
                    sign_commits: false,
                    signing_key_path: None,
                },
            ],
            custom_rules: vec![],
            managed_profile_ids: vec![],
            disabled_rule_conditions: vec![],
            rule_order: vec![],
        }
    }

    #[test]
    fn compiles_case_variants_and_normalizes_windows_gitdir() {
        let cfg = sample_config();
        let rules = compile_rules(&cfg);
        assert!(rules.iter().any(|r| r.condition == "gitdir/i:C:/Projects/personal/"));
        assert!(rules.iter().any(|r| r.condition == "hasconfig:remote.*.url:git@github.com:AliceOrg/**"));
        assert!(rules.iter().any(|r| r.condition == "hasconfig:remote.*.url:git@github.com:aliceorg/**"));
        assert!(rules.iter().any(|r| r.condition == "hasconfig:remote.*.url:ssh://git@github-alice/aliceorg/**"));
        assert!(rules.iter().any(|r| r.condition == "hasconfig:remote.*.url:https://github.com/AliceOrg/**"));
    }

    #[test]
    fn generates_ssh_and_git_managed_blocks() {
        let cfg = sample_config();
        let ssh = generate_ssh_managed_inner(&cfg);
        assert!(ssh.contains("Host github.com github-alice"));
        assert!(ssh.contains("IdentitiesOnly yes"));
        assert!(ssh.contains("UseKeychain yes"));

        let rules = compile_rules(&cfg);
        let git = generate_gitconfig_managed_inner(&cfg, &rules);
        assert!(git.contains("useConfigOnly = true"));
        assert!(git.contains("path = ~/.gitconfig.d/personal"));
    }

    #[test]
    fn multi_github_specificity_instead_of_and_ssh_command() {
        let mut cfg = sample_config();
        // Add second GitHub account using alias + insteadOf + non-default all_host (must not hijack github.com!)
        cfg.profiles.push(Profile {
            id: "alt".to_string(),
            name: "Alt GitHub".to_string(),
            color: "#10b981".to_string(),
            git_user_name: "Bob".to_string(),
            git_user_email: "bob@example.com".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![SshEndpoint {
                id: "ep2".to_string(),
                key_id: "id_ed25519_bob".to_string(),
                key_path: "~/.ssh/id_ed25519_bob".to_string(),
                platform: PlatformKind::Github,
                hostname: "github.com".to_string(),
                port: 22,
                user: "git".to_string(),
                aliases: vec!["github-bob".to_string()],
                is_default_host: false,
                identities_only: true,
                use_keychain: false,
                add_keys_to_agent: true,
                proxy_jump: None,
                proxy_command: None,
                custom_key_settings_url: None,
            }],
            scopes: vec![
                MatchScope {
                    id: "s-alt-all".to_string(),
                    endpoint_id: Some("ep2".to_string()),
                    kind: ScopeKind::AllHost,
                    values: vec![],
                    protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                },
                MatchScope {
                    id: "s-alt-org".to_string(),
                    endpoint_id: Some("ep2".to_string()),
                    kind: ScopeKind::OwnerGroup,
                    values: vec!["BobDev".to_string()],
                    protocols: vec![Protocol::Ssh, Protocol::Scp],
                    case_insensitive_variants: true,
                    auto_rewrite_url: true,
                    enabled: true,
                },
            ],
            notes: None,
            sign_commits: false,
            signing_key_path: None,
        });

        // Add third GitHub account using core.sshCommand with NO alias and NO default host
        cfg.profiles.push(Profile {
            id: "cmd".to_string(),
            name: "Cmd GitHub".to_string(),
            color: "#8b5cf6".to_string(),
            git_user_name: "Carol".to_string(),
            git_user_email: "carol@example.com".to_string(),
            route_strategy: RouteStrategy::SshCommand,
            enabled: true,
            endpoints: vec![SshEndpoint {
                id: "ep3".to_string(),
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
                proxy_jump: None,
                proxy_command: None,
                custom_key_settings_url: None,
            }],
            scopes: vec![MatchScope {
                id: "s-cmd-repo".to_string(),
                endpoint_id: Some("ep3".to_string()),
                kind: ScopeKind::SingleRepo,
                values: vec!["carol/secret".to_string()],
                protocols: vec![Protocol::Scp],
                case_insensitive_variants: false,
                auto_rewrite_url: false,
                enabled: true,
            }],
            notes: None,
            sign_commits: false,
            signing_key_path: None,
        });

        let rules = compile_rules(&cfg);
        // Non-default `all_host` must NOT emit `git@github.com:*/**`
        assert!(!rules
            .iter()
            .any(|r| r.profile_id == "alt" && r.pattern == "git@github.com:*/**"));
        assert!(rules
            .iter()
            .any(|r| r.profile_id == "alt" && r.pattern == "git@github-bob:*/**"));

        // Ordering: gitdir < all_host < owner_group < single_repo
        let idx_dir = rules.iter().position(|r| r.kind == RuleKind::Gitdir).unwrap();
        let idx_all = rules
            .iter()
            .position(|r| r.pattern == "git@github-bob:*/**")
            .unwrap();
        let idx_org = rules
            .iter()
            .position(|r| r.pattern == "git@github.com:AliceOrg/**")
            .unwrap();
        let idx_repo = rules
            .iter()
            .position(|r| r.pattern == "git@github.com:carol/secret.git")
            .unwrap();
        assert!(idx_dir < idx_all && idx_all < idx_org && idx_org < idx_repo);

        // `insteadOf` generated cleanly with case variant
        let git_inner = generate_gitconfig_managed_inner(&cfg, &rules);
        assert!(git_inner.contains("[url \"git@github-bob:BobDev/\"]"));
        assert!(git_inner.contains("insteadOf = git@github.com:BobDev/"));
        assert!(git_inner.contains("insteadOf = git@github.com:bobdev/"));

        // `core.sshCommand` account without alias skips emitting duplicate `Host github.com`
        let ssh_inner = generate_ssh_managed_inner(&cfg);
        assert_eq!(ssh_inner.matches("Host github.com").count(), 1);

        // `core.sshCommand` keeps `~/` unquoted for shell tilde expansion
        let id_file = generate_identity_file(&cfg.profiles[2]);
        assert!(id_file.contains("sshCommand = \"ssh -i ~/.ssh/id_ed25519_carol -o IdentitiesOnly=yes\""));

        // Explicit rule_order overrides default specificity
        cfg.rule_order = vec![rules[idx_repo].sort_key.clone(), rules[idx_dir].sort_key.clone()];
        let reordered = compile_rules(&cfg);
        assert_eq!(reordered[0].pattern, "git@github.com:carol/secret.git");
        assert_eq!(reordered[1].kind, RuleKind::Gitdir);
    }

    #[test]
    fn generates_ssh_commit_signing_and_handles_rule_packs() {
        let mut cfg = sample_config();
        cfg.profiles[0].sign_commits = true;
        let id_text = generate_identity_file(&cfg.profiles[0]);
        assert!(id_text.contains("signingkey = ~/.ssh/id_ed25519_personal.pub"));
        assert!(id_text.contains("[gpg]\n\tformat = ssh"));
        assert!(id_text.contains("[commit]\n\tgpgsign = true"));

        let home = PathBuf::from("/Users/alice");
        cfg.profiles[0].endpoints[0].key_path = "/Users/alice/.ssh/id_ed25519_personal".to_string();
        let pack = build_rule_pack(&cfg, &home, "0.1.0");
        assert_eq!(
            pack.profiles[0].endpoints[0].key_path,
            "~/.ssh/id_ed25519_personal"
        );
        let json = serde_json::to_string_pretty(&pack).unwrap();

        // Merging same id + different email must auto-rename cleanly
        let mut other_cfg = sample_config();
        other_cfg.profiles[0].git_user_email = "different@example.com".to_string();
        let plan = prepare_rule_pack_import(&other_cfg, &json, RulePackImportMode::Merge).unwrap();
        assert_eq!(plan.next_config.profiles.len(), 2);
        assert_eq!(plan.renamed_profiles, vec!["personal → personal-2"]);

        // Rejects private key content
        let evil = "-----BEGIN OPENSSH PRIVATE KEY-----";
        assert!(prepare_rule_pack_import(&cfg, evil, RulePackImportMode::Merge).is_err());
    }
}
