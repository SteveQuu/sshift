use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::core::generator::{collect_instead_of_entries, contains_control_chars};
use crate::core::parser::{expand_tilde, sanitize_profile_id};
use crate::models::{
    DiscoveredSshHost, EnvironmentHealth, GitIncludeRule, IssueSeverity, ManagedConfig,
    ProtectionMode, RouteStrategy, RuleKind, ScopeKind, SshKeyMeta, ValidationIssue,
};

fn control_char_issue(
    field: &str,
    profile_id: Option<String>,
    endpoint_id: Option<String>,
) -> ValidationIssue {
    ValidationIssue {
        severity: IssueSeverity::Error,
        code: "INVALID_CONTROL_CHAR".to_string(),
        message_zh: format!("字段「{field}」不能包含换行符或空字符"),
        message_en: format!("Field \"{field}\" cannot contain line breaks or NUL characters"),
        profile_id,
        endpoint_id,
        host: None,
    }
}

fn is_invalid_ssh_hostname(hn: &str) -> bool {
    hn.chars().any(char::is_whitespace)
        || hn.starts_with('-')
        || hn.contains(['*', '?', '!', '#', '"', '\''])
}

fn is_invalid_ssh_user(user: &str) -> bool {
    user.chars().any(char::is_whitespace)
        || user.starts_with('-')
        || user.contains(['#', '"', '\''])
}

fn is_invalid_ssh_alias(alias: &str) -> bool {
    alias.starts_with('-')
        || !alias
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn same_path_components(a: &Path, b: &Path) -> bool {
    let ac: Vec<_> = a.components().collect();
    let bc: Vec<_> = b.components().collect();
    if ac.len() != bc.len() {
        return false;
    }
    ac.iter().zip(bc.iter()).all(|(x, y)| {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            x.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&y.as_os_str().to_string_lossy())
        } else {
            x == y
        }
    })
}

fn ends_with_pub_suffix(path: &str) -> bool {
    let trimmed = path.trim().trim_matches('"').trim_matches('\'');
    trimmed
        .len()
        .checked_sub(4)
        .and_then(|split| trimmed.get(split..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(".pub"))
}

pub fn validate_config(
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
    external_hosts: &[DiscoveredSshHost],
    keys: &[SshKeyMeta],
    health: &EnvironmentHealth,
    home_dir: &Path,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    // Check profile IDs, control characters, names, emails
    let mut seen_pids: HashMap<String, String> = HashMap::new();
    for profile in &config.profiles {
        if contains_control_chars(&profile.id) {
            issues.push(control_char_issue("profile.id", Some(profile.id.clone()), None));
        }
        if contains_control_chars(&profile.name) {
            issues.push(control_char_issue("profile.name", Some(profile.id.clone()), None));
        }
        if contains_control_chars(&profile.git_user_name) {
            issues.push(control_char_issue("git_user_name", Some(profile.id.clone()), None));
        }
        if contains_control_chars(&profile.git_user_email) {
            issues.push(control_char_issue("git_user_email", Some(profile.id.clone()), None));
        }
        if let Some(ref sk) = profile.signing_key_path {
            if contains_control_chars(sk) {
                issues.push(control_char_issue("signing_key_path", Some(profile.id.clone()), None));
            }
        }
        for ep in &profile.endpoints {
            let pid_opt = Some(profile.id.clone());
            let eid_opt = Some(ep.id.clone());
            if contains_control_chars(&ep.hostname) {
                issues.push(control_char_issue("hostname", pid_opt.clone(), eid_opt.clone()));
            } else if is_invalid_ssh_hostname(ep.hostname.trim()) {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_HOSTNAME".to_string(),
                    message_zh: format!(
                        "SSH HostName「{}」格式无效（不能包含空白、引号、通配符或以 - 开头）",
                        ep.hostname.trim()
                    ),
                    message_en: format!(
                        "SSH HostName \"{}\" is invalid (cannot contain whitespace, quotes, wildcards, '#' or start with '-')",
                        ep.hostname.trim()
                    ),
                    profile_id: pid_opt.clone(),
                    endpoint_id: eid_opt.clone(),
                    host: Some(ep.hostname.trim().to_string()),
                });
            }
            if ep.port == 0 {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_PORT".to_string(),
                    message_zh: format!("账号「{}」的 SSH 端口不能为 0（有效范围 1–65535）", profile.name),
                    message_en: format!("SSH port in profile \"{}\" cannot be 0 (valid range 1-65535)", profile.name),
                    profile_id: pid_opt.clone(),
                    endpoint_id: eid_opt.clone(),
                    host: Some(ep.hostname.trim().to_string()),
                });
            }
            if contains_control_chars(&ep.user) {
                issues.push(control_char_issue("user", pid_opt.clone(), eid_opt.clone()));
            } else if is_invalid_ssh_user(ep.user.trim()) {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_SSH_USER".to_string(),
                    message_zh: format!(
                        "SSH User「{}」格式无效（不能包含空白、引号、# 或以 - 开头）",
                        ep.user.trim()
                    ),
                    message_en: format!(
                        "SSH User \"{}\" is invalid (cannot contain whitespace, quotes, '#' or start with '-')",
                        ep.user.trim()
                    ),
                    profile_id: pid_opt.clone(),
                    endpoint_id: eid_opt.clone(),
                    host: None,
                });
            }
            if contains_control_chars(&ep.key_path) {
                issues.push(control_char_issue("key_path", pid_opt.clone(), eid_opt.clone()));
            } else if ep.key_path.contains('"') {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_KEY_PATH".to_string(),
                    message_zh: format!("账号「{}」的密钥路径不能包含双引号（OpenSSH 配置不支持）", profile.name),
                    message_en: format!("Key path in profile \"{}\" cannot contain double quotes (unsupported by OpenSSH config)", profile.name),
                    profile_id: pid_opt.clone(),
                    endpoint_id: eid_opt.clone(),
                    host: None,
                });
            }
            for alias in &ep.aliases {
                if contains_control_chars(alias) {
                    issues.push(control_char_issue("aliases", pid_opt.clone(), eid_opt.clone()));
                }
            }
            if let Some(ref pj) = ep.proxy_jump {
                if contains_control_chars(pj) {
                    issues.push(control_char_issue("proxy_jump", pid_opt.clone(), eid_opt.clone()));
                }
            }
            if let Some(ref pc) = ep.proxy_command {
                if contains_control_chars(pc) {
                    issues.push(control_char_issue("proxy_command", pid_opt.clone(), eid_opt.clone()));
                }
            }
            if let Some(ref url) = ep.custom_key_settings_url {
                let u = url.trim();
                if contains_control_chars(u) {
                    issues.push(control_char_issue(
                        "custom_key_settings_url",
                        pid_opt.clone(),
                        eid_opt.clone(),
                    ));
                } else if !u.is_empty() && !u.to_ascii_lowercase().starts_with("https://") {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        code: "INVALID_SETTINGS_URL".to_string(),
                        message_zh: format!("账号「{}」的密钥设置链接必须以 https:// 开头", profile.name),
                        message_en: format!("Custom key settings URL in profile \"{}\" must start with https://", profile.name),
                        profile_id: pid_opt.clone(),
                        endpoint_id: eid_opt.clone(),
                        host: None,
                    });
                }
            }
        }
        for scope in &profile.scopes {
            for val in &scope.values {
                if contains_control_chars(val) {
                    issues.push(control_char_issue(
                        "scope.values",
                        Some(profile.id.clone()),
                        scope.endpoint_id.clone(),
                    ));
                }
            }
        }

        let pid = sanitize_profile_id(&profile.id);
        if profile.id.trim().is_empty() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "EMPTY_PROFILE_ID".to_string(),
                message_zh: format!("账号「{}」缺少 Profile ID", profile.name),
                message_en: format!("Profile \"{}\" is missing a Profile ID", profile.name),
                profile_id: Some(profile.id.clone()),
                endpoint_id: None,
                host: None,
            });
        } else if let Some(prev) = seen_pids.insert(pid.clone(), profile.name.clone()) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "DUPLICATE_PROFILE_ID".to_string(),
                message_zh: format!(
                    "Profile ID「{pid}」重复（与账号「{prev}」冲突，会覆盖 ~/.gitconfig.d/{pid}）"
                ),
                message_en: format!(
                    "Duplicate Profile ID \"{pid}\" (collides with \"{prev}\" at ~/.gitconfig.d/{pid})"
                ),
                profile_id: Some(profile.id.clone()),
                endpoint_id: None,
                host: None,
            });
        }

        if profile.enabled {
            if profile.git_user_name.trim().is_empty() {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "MISSING_GIT_NAME".to_string(),
                    message_zh: format!("账号「{}」未填写 Git user.name", profile.name),
                    message_en: format!("Profile \"{}\" is missing Git user.name", profile.name),
                    profile_id: Some(profile.id.clone()),
                    endpoint_id: None,
                    host: None,
                });
            }
            if profile.git_user_email.trim().is_empty() || !profile.git_user_email.contains('@') {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "INVALID_GIT_EMAIL".to_string(),
                    message_zh: format!("账号「{}」的 Git user.email 格式无效", profile.name),
                    message_en: format!("Profile \"{}\" has an invalid Git user.email", profile.name),
                    profile_id: Some(profile.id.clone()),
                    endpoint_id: None,
                    host: None,
                });
            }
        }
    }

    for cr in &config.custom_rules {
        if contains_control_chars(&cr.pattern) {
            issues.push(control_char_issue(
                "custom_rules.pattern",
                Some(cr.profile_id.clone()),
                None,
            ));
        }
    }

    // Build index of external unmanaged SSH hosts
    let mut external_host_tokens: HashSet<String> = HashSet::new();
    for eh in external_hosts.iter().filter(|h| !h.in_managed_block) {
        for p in &eh.patterns {
            if p != "*" && !p.starts_with('!') {
                external_host_tokens.insert(p.to_lowercase());
            }
        }
    }

    // Check key metadata map by filename and id (case-insensitive on macOS/Windows)
    let key_lookup_token = |name: &str| -> String {
        if cfg!(any(target_os = "macos", target_os = "windows")) {
            name.to_lowercase()
        } else {
            name.to_string()
        }
    };
    let mut key_by_name: HashMap<String, &SshKeyMeta> = HashMap::new();
    for km in keys {
        key_by_name.insert(key_lookup_token(&km.filename), km);
        if km.id != km.filename {
            key_by_name.entry(key_lookup_token(&km.id)).or_insert(km);
        }
    }
    let same_dir_or_unset = |km: &SshKeyMeta, expanded: &Path| -> bool {
        if km.path.trim().is_empty() {
            return true;
        }
        Path::new(&km.path)
            .parent()
            .zip(expanded.parent())
            .map(|(a, b)| same_path_components(a, b))
            .unwrap_or(true)
    };
    let find_key_meta = |key_id: &str, expanded: &Path| -> Option<&SshKeyMeta> {
        if let Some(fname) = expanded.file_name().map(|n| n.to_string_lossy()) {
            let trimmed = fname.trim();
            if !trimmed.is_empty() {
                if let Some(&km) = key_by_name.get(&key_lookup_token(trimmed)) {
                    if same_dir_or_unset(km, expanded) {
                        return Some(km);
                    }
                }
            }
        }
        let id_trim = key_id.trim();
        if !id_trim.is_empty() {
            if let Some(&km) = key_by_name.get(&key_lookup_token(id_trim)) {
                if same_dir_or_unset(km, expanded) {
                    return Some(km);
                }
            }
        }
        None
    };

    struct SeenHostOwner {
        owner_id: String,
        label: String,
        is_ssh_host: bool,
    }

    // Check Host / Alias conflicts among enabled managed endpoints & against external hosts
    let mut seen_hosts: HashMap<String, SeenHostOwner> = HashMap::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        if profile.route_strategy == RouteStrategy::SshCommand && profile.endpoints.len() > 1 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Warning,
                code: "SSH_COMMAND_MULTIPLE_ENDPOINTS".to_string(),
                message_zh: format!(
                    "账号「{}」使用 core.sshCommand 策略且配置了 {} 个端点，~/.gitconfig.d/{} 仅会写入第一个端点的密钥与端口",
                    profile.name,
                    profile.endpoints.len(),
                    sanitize_profile_id(&profile.id)
                ),
                message_en: format!(
                    "Profile \"{}\" uses core.sshCommand with {} endpoints; ~/.gitconfig.d/{} emits core.sshCommand from the first endpoint only",
                    profile.name,
                    profile.endpoints.len(),
                    sanitize_profile_id(&profile.id)
                ),
                profile_id: Some(profile.id.clone()),
                endpoint_id: None,
                host: None,
            });
        }
        for ep in &profile.endpoints {
            let hn = ep.hostname.trim();
            if hn.is_empty() {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "EMPTY_HOSTNAME".to_string(),
                    message_zh: format!("账号「{}」存在未填写 HostName 的端点", profile.name),
                    message_en: format!("Profile \"{}\" has an endpoint with an empty HostName", profile.name),
                    profile_id: Some(profile.id.clone()),
                    endpoint_id: Some(ep.id.clone()),
                    host: None,
                });
                continue;
            }

            let mut tokens = Vec::new();
            let mut ep_seen = HashSet::new();
            if ep.is_default_host && ep_seen.insert(hn.to_lowercase()) {
                tokens.push(hn.to_string());
            }
            for alias in &ep.aliases {
                let a = alias.trim();
                if !a.is_empty() {
                    if is_invalid_ssh_alias(a) {
                        issues.push(ValidationIssue {
                            severity: IssueSeverity::Error,
                            code: "INVALID_ALIAS".to_string(),
                            message_zh: format!(
                                "SSH 别名「{a}」格式无效（仅支持英文字母、数字、点、下划线和短横线，且不能以 - 开头）"
                            ),
                            message_en: format!(
                                "SSH alias \"{a}\" is invalid (only ASCII letters, digits, '.', '_', '-', and no leading '-')"
                            ),
                            profile_id: Some(profile.id.clone()),
                            endpoint_id: Some(ep.id.clone()),
                            host: Some(a.to_string()),
                        });
                    } else if ep_seen.insert(a.to_lowercase()) {
                        tokens.push(a.to_string());
                    }
                }
            }
            if tokens.is_empty() {
                // In `core.sshCommand` mode without default host or alias, no SSH Host block
                // is emitted, so it does not collide with another profile's default host.
                if profile.route_strategy != RouteStrategy::SshCommand {
                    tokens.push(hn.to_string());
                }
            }

            for token in tokens {
                let lower = token.to_lowercase();
                if let Some(prev) = seen_hosts.insert(
                    lower.clone(),
                    SeenHostOwner {
                        owner_id: profile.id.clone(),
                        label: profile.name.clone(),
                        is_ssh_host: false,
                    },
                ) {
                    let same_profile = !prev.is_ssh_host && prev.owner_id == profile.id;
                    let prev_pname = prev.label;
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        code: "HOST_CONFLICT_MANAGED".to_string(),
                        message_zh: if same_profile {
                            format!("Host「{token}」在账号「{}」的多个端点中重复声明", profile.name)
                        } else {
                            format!(
                                "Host「{token}」冲突：账号「{}」与「{prev_pname}」同时占用了该服务器默认账号或别名（请关闭其一的「该站默认」或改用独立别名）",
                                profile.name
                            )
                        },
                        message_en: if same_profile {
                            format!("Host \"{token}\" is declared multiple times in profile \"{}\"", profile.name)
                        } else {
                            format!(
                                "Host conflict on \"{token}\": claimed by both \"{}\" and \"{prev_pname}\" (disable default host on one or use distinct aliases)",
                                profile.name
                            )
                        },
                        profile_id: Some(profile.id.clone()),
                        endpoint_id: Some(ep.id.clone()),
                        host: Some(token.clone()),
                    });
                }

                if external_host_tokens.contains(&lower) {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Warning,
                        code: "HOST_CONFLICT_EXTERNAL".to_string(),
                        message_zh: format!(
                            "Host「{token}」与 ~/.ssh/config 托管区块外的手工配置重名，OpenSSH 会优先命中靠前的规则"
                        ),
                        message_en: format!(
                            "Host \"{token}\" collides with an unmanaged Host block outside the SSHift managed block; OpenSSH uses the first match"
                        ),
                        profile_id: Some(profile.id.clone()),
                        endpoint_id: Some(ep.id.clone()),
                        host: Some(token),
                    });
                }
            }

            // Key existence & permission check
            if ep.key_path.trim().is_empty() {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    code: "MISSING_KEY_PATH".to_string(),
                    message_zh: format!("账号「{}」的端点 {hn} 尚未绑定 SSH 密钥", profile.name),
                    message_en: format!("Endpoint {hn} in profile \"{}\" has no SSH key selected", profile.name),
                    profile_id: Some(profile.id.clone()),
                    endpoint_id: Some(ep.id.clone()),
                    host: Some(hn.to_string()),
                });
            } else {
                let expanded = expand_tilde(&ep.key_path, home_dir);
                let matched_km = find_key_meta(&ep.key_id, &expanded);
                if ends_with_pub_suffix(&ep.key_path)
                    || matched_km.is_some_and(|km| !km.has_private_key)
                {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Error,
                        code: "PUBLIC_KEY_AS_IDENTITY".to_string(),
                        message_zh: format!(
                            "账号「{}」绑定的密钥「{}」仅为公钥（缺少对应私钥文件），无法用于 SSH 认证",
                            profile.name, ep.key_path
                        ),
                        message_en: format!(
                            "Key \"{}\" in profile \"{}\" is a public-only (.pub) key without a private key and cannot authenticate over SSH",
                            ep.key_path, profile.name
                        ),
                        profile_id: Some(profile.id.clone()),
                        endpoint_id: Some(ep.id.clone()),
                        host: Some(hn.to_string()),
                    });
                } else if !expanded.exists() {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Warning,
                        code: "KEY_FILE_NOT_FOUND".to_string(),
                        message_zh: format!(
                            "账号「{}」绑定的密钥文件不存在：{}",
                            profile.name, ep.key_path
                        ),
                        message_en: format!(
                            "SSH key file not found for profile \"{}\": {}",
                            profile.name, ep.key_path
                        ),
                        profile_id: Some(profile.id.clone()),
                        endpoint_id: Some(ep.id.clone()),
                        host: Some(hn.to_string()),
                    });
                } else if let Some(km) = matched_km {
                    if !km.permission_ok {
                        issues.push(ValidationIssue {
                            severity: IssueSeverity::Warning,
                            code: "KEY_PERMISSION_UNSAFE".to_string(),
                            message_zh: format!(
                                "密钥 {} 权限过宽（{}），OpenSSH 可能拒绝认证，建议在密钥页一键修复",
                                km.filename, km.permission_mode
                            ),
                            message_en: format!(
                                "Key {} has unsafe permissions ({}); OpenSSH may reject it — fix it in the Keys view",
                                km.filename, km.permission_mode
                            ),
                            profile_id: Some(profile.id.clone()),
                            endpoint_id: Some(ep.id.clone()),
                            host: Some(hn.to_string()),
                        });
                    }
                }
            }
        }
    }

    // Validate standalone SSH hosts (server aliases share the `~/.ssh/config` Host namespace)
    let mut seen_host_ids: HashSet<String> = HashSet::new();
    for host in &config.ssh_hosts {
        let host_label = if host.name.trim().is_empty() {
            host.alias.trim()
        } else {
            host.name.trim()
        };
        if contains_control_chars(&host.id) {
            issues.push(control_char_issue("ssh_host.id", None, Some(host.id.clone())));
        }
        if contains_control_chars(&host.name) {
            issues.push(control_char_issue("ssh_host.name", None, Some(host.id.clone())));
        }
        if contains_control_chars(&host.alias) {
            issues.push(control_char_issue("ssh_host.alias", None, Some(host.id.clone())));
        }
        if contains_control_chars(&host.hostname) {
            issues.push(control_char_issue("ssh_host.hostname", None, Some(host.id.clone())));
        }
        if contains_control_chars(&host.user) {
            issues.push(control_char_issue("ssh_host.user", None, Some(host.id.clone())));
        }
        if contains_control_chars(&host.key_path) {
            issues.push(control_char_issue("ssh_host.key_path", None, Some(host.id.clone())));
        } else if host.key_path.contains('"') {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_KEY_PATH".to_string(),
                message_zh: format!("SSH 主机「{host_label}」的密钥路径不能包含双引号（OpenSSH 配置不支持）"),
                message_en: format!("Key path in SSH host \"{host_label}\" cannot contain double quotes (unsupported by OpenSSH config)"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(host.alias.trim().to_string()),
            });
        }
        if let Some(ref pj) = host.proxy_jump {
            if contains_control_chars(pj) {
                issues.push(control_char_issue("ssh_host.proxy_jump", None, Some(host.id.clone())));
            }
        }
        if let Some(ref pc) = host.proxy_command {
            if contains_control_chars(pc) {
                issues.push(control_char_issue("ssh_host.proxy_command", None, Some(host.id.clone())));
            }
        }
        if host.id.trim().is_empty() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "EMPTY_SSH_HOST_ID".to_string(),
                message_zh: format!("SSH 主机「{host_label}」缺少主机 ID"),
                message_en: format!("SSH host \"{host_label}\" is missing a host ID"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(host.alias.trim().to_string()),
            });
        } else if !seen_host_ids.insert(host.id.trim().to_lowercase()) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "DUPLICATE_SSH_HOST_ID".to_string(),
                message_zh: format!("SSH 主机 ID「{}」重复", host.id.trim()),
                message_en: format!("Duplicate SSH host ID \"{}\"", host.id.trim()),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(host.alias.trim().to_string()),
            });
        }

        if !host.enabled {
            continue;
        }

        let alias = host.alias.trim();
        let hn = host.hostname.trim();
        let user = host.user.trim();
        if alias.is_empty() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "EMPTY_SSH_HOST_ALIAS".to_string(),
                message_zh: format!("SSH 主机「{host_label}」未填写 Host 别名"),
                message_en: format!("SSH host \"{host_label}\" is missing a Host alias"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: None,
            });
        } else if alias.starts_with('-')
            || !alias
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_ALIAS".to_string(),
                message_zh: format!("SSH 主机别名「{alias}」格式无效（仅支持英文字母、数字、点、下划线和短横线，且不能以 - 开头）"),
                message_en: format!("SSH host alias \"{alias}\" is invalid (only ASCII letters, digits, '.', '_', '-', and no leading '-')"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(alias.to_string()),
            });
        } else {
            let lower = alias.to_lowercase();
            if let Some(prev) = seen_hosts.insert(
                lower.clone(),
                SeenHostOwner {
                    owner_id: format!("ssh_host:{}", host.id),
                    label: host_label.to_string(),
                    is_ssh_host: true,
                },
            ) {
                let (prev_zh, prev_en) = if prev.is_ssh_host {
                    (
                        format!("SSH 主机「{}」", prev.label),
                        format!("SSH host \"{}\"", prev.label),
                    )
                } else {
                    (
                        format!("账号「{}」", prev.label),
                        format!("profile \"{}\"", prev.label),
                    )
                };
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "HOST_CONFLICT_MANAGED".to_string(),
                    message_zh: format!(
                        "Host「{alias}」冲突：SSH 主机「{host_label}」与{prev_zh}占用了相同的 SSH Host 别名"
                    ),
                    message_en: format!(
                        "Host conflict on \"{alias}\": SSH host \"{host_label}\" collides with {prev_en}"
                    ),
                    profile_id: None,
                    endpoint_id: Some(host.id.clone()),
                    host: Some(alias.to_string()),
                });
            }
            if external_host_tokens.contains(&lower) {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    code: "HOST_CONFLICT_EXTERNAL".to_string(),
                    message_zh: format!(
                        "SSH 主机别名「{alias}」与 ~/.ssh/config 托管区块外的手工配置重名，OpenSSH 会优先命中靠前的规则"
                    ),
                    message_en: format!(
                        "SSH host alias \"{alias}\" collides with an unmanaged Host block outside the SSHift managed block"
                    ),
                    profile_id: None,
                    endpoint_id: Some(host.id.clone()),
                    host: Some(alias.to_string()),
                });
            }
        }

        if host.port == 0 {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_PORT".to_string(),
                message_zh: format!("SSH 主机「{host_label}」的端口不能为 0（有效范围 1–65535）"),
                message_en: format!("SSH host \"{host_label}\" port cannot be 0 (valid range 1-65535)"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(alias.to_string()),
            });
        }

        if hn.is_empty() {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "EMPTY_HOSTNAME".to_string(),
                message_zh: format!("SSH 主机「{host_label}」未填写服务器地址（HostName）"),
                message_en: format!("SSH host \"{host_label}\" is missing HostName"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(alias.to_string()),
            });
        } else if is_invalid_ssh_hostname(hn) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_HOSTNAME".to_string(),
                message_zh: format!("SSH 主机 HostName「{hn}」格式无效（不能包含空白、引号、通配符或以 - 开头）"),
                message_en: format!("SSH host HostName \"{hn}\" is invalid (cannot contain whitespace, quotes, wildcards, '#' or start with '-')"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(hn.to_string()),
            });
        }

        if is_invalid_ssh_user(user) {
            issues.push(ValidationIssue {
                severity: IssueSeverity::Error,
                code: "INVALID_SSH_USER".to_string(),
                message_zh: format!("SSH 主机 User「{user}」格式无效（不能包含空白、引号、# 或以 - 开头）"),
                message_en: format!("SSH host User \"{user}\" is invalid (cannot contain whitespace, quotes, '#' or start with '-')"),
                profile_id: None,
                endpoint_id: Some(host.id.clone()),
                host: Some(alias.to_string()),
            });
        }

        if !host.key_path.trim().is_empty() {
            let expanded = expand_tilde(&host.key_path, home_dir);
            let matched_km = find_key_meta(&host.key_id, &expanded);
            if ends_with_pub_suffix(&host.key_path)
                || matched_km.is_some_and(|km| !km.has_private_key)
            {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Error,
                    code: "PUBLIC_KEY_AS_IDENTITY".to_string(),
                    message_zh: format!(
                        "SSH 主机「{host_label}」绑定的密钥「{}」仅为公钥（缺少对应私钥文件），无法用于 SSH 认证",
                        host.key_path
                    ),
                    message_en: format!(
                        "Key \"{}\" in SSH host \"{host_label}\" is a public-only (.pub) key without a private key and cannot authenticate over SSH",
                        host.key_path
                    ),
                    profile_id: None,
                    endpoint_id: Some(host.id.clone()),
                    host: Some(alias.to_string()),
                });
            } else if !expanded.exists() {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    code: "KEY_FILE_NOT_FOUND".to_string(),
                    message_zh: format!(
                        "SSH 主机「{host_label}」绑定的密钥文件不存在：{}",
                        host.key_path
                    ),
                    message_en: format!(
                        "SSH key file not found for SSH host \"{host_label}\": {}",
                        host.key_path
                    ),
                    profile_id: None,
                    endpoint_id: Some(host.id.clone()),
                    host: Some(alias.to_string()),
                });
            } else if let Some(km) = matched_km {
                if !km.permission_ok {
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Warning,
                        code: "KEY_PERMISSION_UNSAFE".to_string(),
                        message_zh: format!(
                            "密钥 {} 权限过宽（{}），OpenSSH 可能拒绝认证，建议在密钥页一键修复",
                            km.filename, km.permission_mode
                        ),
                        message_en: format!(
                            "Key {} has unsafe permissions ({}); OpenSSH may reject it — fix it in the Keys view",
                            km.filename, km.permission_mode
                        ),
                        profile_id: None,
                        endpoint_id: Some(host.id.clone()),
                        host: Some(alias.to_string()),
                    });
                }
            }
        }
    }

    // Warn when two distinct enabled profiles target the same server (`hostname:port`)
    // with the exact same SSH key (GitHub / GitLab / Gitee / Bitbucket forbid binding one
    // SSH public key to two separate accounts on the same platform).
    let mut key_on_host: HashMap<(String, u16, String), (String, String)> = HashMap::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        for ep in &profile.endpoints {
            let hn = ep.hostname.trim().to_lowercase();
            let kp = ep.key_path.trim();
            if hn.is_empty() || kp.is_empty() {
                continue;
            }
            let norm_key = expand_tilde(kp, home_dir)
                .to_string_lossy()
                .to_lowercase();
            let slot = (hn.clone(), ep.port, norm_key);
            if let Some((prev_pid, prev_name)) =
                key_on_host.insert(slot, (profile.id.clone(), profile.name.clone()))
            {
                if prev_pid != profile.id {
                    let key_label = if ep.key_id.is_empty() { kp } else { &ep.key_id };
                    issues.push(ValidationIssue {
                        severity: IssueSeverity::Warning,
                        code: "DUPLICATE_KEY_SAME_PLATFORM".to_string(),
                        message_zh: format!(
                            "账号「{}」与「{prev_name}」在同一服务器 {hn} 上共用了密钥 {key_label}（GitHub/GitLab 等平台通常禁止同一公钥绑定多个账号，建议各自生成独立密钥）",
                            profile.name
                        ),
                        message_en: format!(
                            "Profiles \"{}\" and \"{prev_name}\" reuse key {key_label} on the same server {hn} (GitHub/GitLab forbid binding one public key to two accounts; generate separate keys)",
                            profile.name
                        ),
                        profile_id: Some(profile.id.clone()),
                        endpoint_id: Some(ep.id.clone()),
                        host: Some(hn),
                    });
                }
            }
        }
    }

    // Warn when multiple enabled profiles claim default `all_host` on the same hostname
    let mut all_host_owners: HashMap<String, (String, String)> = HashMap::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
        for scope in profile
            .scopes
            .iter()
            .filter(|s| s.enabled && s.kind == ScopeKind::AllHost)
        {
            for ep in &profile.endpoints {
                if scope.endpoint_id.as_deref().is_some_and(|id| id != ep.id) {
                    continue;
                }
                if !ep.is_default_host && !ep.aliases.is_empty() {
                    continue;
                }
                let hn = ep.hostname.trim().to_lowercase();
                if hn.is_empty() {
                    continue;
                }
                if let Some((prev_pid, prev_name)) =
                    all_host_owners.insert(hn.clone(), (profile.id.clone(), profile.name.clone()))
                {
                    if prev_pid != profile.id {
                        issues.push(ValidationIssue {
                            severity: IssueSeverity::Warning,
                            code: "MULTIPLE_ALL_HOST_SAME_SERVER".to_string(),
                            message_zh: format!(
                                "账号「{}」与「{prev_name}」同时对 {hn} 开启了「整站匹配」，建议改用「指定组织/用户名」或关闭副号的「该站默认」",
                                profile.name
                            ),
                            message_en: format!(
                                "Both \"{}\" and \"{prev_name}\" enable All-Host matching on {hn}; use Owner/Org scopes or SSH aliases instead",
                                profile.name
                            ),
                            profile_id: Some(profile.id.clone()),
                            endpoint_id: Some(ep.id.clone()),
                            host: Some(hn),
                        });
                    }
                }
            }
        }
    }

    // Warn when duplicate `url.*.insteadOf` prefixes collide across enabled profiles
    let mut seen_instead_of: HashMap<String, (String, String)> = HashMap::new();
    for entry in collect_instead_of_entries(config) {
        if let Some((prev_pid, prev_pname)) = seen_instead_of.insert(
            entry.from.clone(),
            (entry.profile_id.clone(), entry.profile_name.clone()),
        ) {
            if prev_pid != entry.profile_id {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    code: "DUPLICATE_INSTEAD_OF".to_string(),
                    message_zh: format!(
                        "自动重写前缀「{}」在账号「{prev_pname}」与「{}」中冲突，后者将被跳过",
                        entry.from, entry.profile_name
                    ),
                    message_en: format!(
                        "Duplicate url.*.insteadOf prefix \"{}\" collides between \"{prev_pname}\" and \"{}\"; the later entry will be ignored",
                        entry.from, entry.profile_name
                    ),
                    profile_id: Some(entry.profile_id),
                    endpoint_id: Some(entry.endpoint_id),
                    host: None,
                });
            }
        }
    }

    // Check duplicate/overlapping exact includeIf conditions across different profiles
    let mut seen_conds: HashMap<String, (String, String)> = HashMap::new();
    let mut has_remote_url_rule = false;
    for rule in compiled_rules.iter().filter(|r| r.enabled) {
        if rule.kind == RuleKind::RemoteUrl {
            has_remote_url_rule = true;
        }
        let key = rule.condition.to_lowercase();
        if let Some((prev_pid, prev_pname)) =
            seen_conds.insert(key, (rule.profile_id.clone(), rule.profile_name.clone()))
        {
            if prev_pid != rule.profile_id {
                issues.push(ValidationIssue {
                    severity: IssueSeverity::Warning,
                    code: "RULE_OVERLAP".to_string(),
                    message_zh: format!(
                        "路由规则 {} 同时被「{prev_pname}」与「{}」命中，后者将覆盖前者",
                        rule.pattern, rule.profile_name
                    ),
                    message_en: format!(
                        "Rule {} matches both \"{prev_pname}\" and \"{}\"; the later rule wins",
                        rule.pattern, rule.profile_name
                    ),
                    profile_id: Some(rule.profile_id.clone()),
                    endpoint_id: None,
                    host: None,
                });
            }
        }
    }

    // Check Git >= 2.36 for hasconfig:remote.*.url
    if has_remote_url_rule && health.git_available && !health.git_version_supported {
        let ver = health.git_version.as_deref().unwrap_or("unknown");
        issues.push(ValidationIssue {
            severity: IssueSeverity::Warning,
            code: "GIT_VERSION_TOO_OLD".to_string(),
            message_zh: format!(
                "当前 Git 版本为 {ver}，低于 2.36；hasconfig:remote.*.url 自动路由需要 Git ≥ 2.36，建议升级或改用 gitdir/i: 目录规则"
            ),
            message_en: format!(
                "Git {ver} is older than 2.36; hasconfig:remote.*.url requires Git ≥ 2.36. Upgrade Git or use gitdir/i: directory rules"
            ),
            profile_id: None,
            endpoint_id: None,
            host: None,
        });
    }

    // Strict mode with no enabled profiles
    if config.protection_mode == ProtectionMode::Strict
        && !config.profiles.iter().any(|p| p.enabled)
    {
        issues.push(ValidationIssue {
            severity: IssueSeverity::Info,
            code: "STRICT_NO_PROFILES".to_string(),
            message_zh: "当前处于严格防串号模式且没有已启用的账号档案，未配置局部身份的仓库将无法提交".to_string(),
            message_en: "Strict mode is active with no enabled profiles; commits without local repo user config will be blocked".to_string(),
            profile_id: None,
            endpoint_id: None,
            host: None,
        });
    }

    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{PlatformKind, Profile, SshEndpoint};

    fn dummy_health() -> EnvironmentHealth {
        EnvironmentHealth {
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            home_dir: "/tmp/home".to_string(),
            ssh_dir: "/tmp/home/.ssh".to_string(),
            git_available: true,
            git_version: Some("2.45.0".to_string()),
            git_version_supported: true,
            git_path: None,
            ssh_available: true,
            ssh_version: None,
            ssh_path: None,
            ssh_keygen_available: true,
            ssh_agent_available: false,
            ssh_dir_permission_ok: true,
            ssh_dir_permission_mode: "0700".to_string(),
        }
    }

    fn base_profile() -> Profile {
        Profile {
            id: "work".to_string(),
            name: "Work".to_string(),
            color: "#3b82f6".to_string(),
            git_user_name: "Alice".to_string(),
            git_user_email: "alice@example.com".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![SshEndpoint {
                id: "ep1".to_string(),
                key_id: "id_ed25519_work".to_string(),
                key_path: "~/.ssh/id_ed25519_work".to_string(),
                platform: PlatformKind::Github,
                hostname: "github.com".to_string(),
                port: 22,
                user: "git".to_string(),
                aliases: vec!["github.com".to_string()],
                is_default_host: true,
                identities_only: true,
                use_keychain: false,
                add_keys_to_agent: false,
                proxy_jump: None,
                proxy_command: None,
                custom_key_settings_url: None,
            }],
            scopes: vec![],
            sign_commits: false,
            signing_key_path: None,
            notes: None,
        }
    }

    #[test]
    fn deduplicates_host_tokens_within_same_endpoint() {
        let cfg = ManagedConfig {
            profiles: vec![base_profile()],
            ..Default::default()
        };
        let issues = validate_config(&cfg, &[], &[], &[], &dummy_health(), Path::new("/tmp/home"));
        assert!(!issues.iter().any(|i| i.code == "HOST_CONFLICT_MANAGED"));
    }

    #[test]
    fn rejects_newlines_and_whitespace_in_single_line_fields() {
        let mut prof = base_profile();
        prof.git_user_name = "Alice\n[core]\n\tsshCommand = evil".to_string();
        prof.endpoints[0].hostname = "github.com evil".to_string();
        prof.endpoints[0].user = "git user".to_string();
        prof.endpoints[0].proxy_command = Some("nc %h %p\r\nPermitLocalCommand yes".to_string());
        let cfg = ManagedConfig {
            profiles: vec![prof],
            ..Default::default()
        };
        let issues = validate_config(&cfg, &[], &[], &[], &dummy_health(), Path::new("/tmp/home"));
        assert!(issues.iter().any(|i| i.code == "INVALID_CONTROL_CHAR"));
        assert!(issues.iter().any(|i| i.code == "INVALID_HOSTNAME"));
        assert!(issues.iter().any(|i| i.code == "INVALID_SSH_USER"));
    }

    #[test]
    fn validates_ssh_host_conflicts_and_unsafe_fields() {
        use crate::models::SshHost;

        let host_conflict = SshHost {
            id: "h1".to_string(),
            name: "Collision".to_string(),
            alias: "github.com".to_string(),
            hostname: "203.0.113.10".to_string(),
            port: 22,
            user: "root".to_string(),
            key_id: String::new(),
            key_path: String::new(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: None,
            proxy_jump: None,
            proxy_command: None,
            notes: None,
            enabled: true,
        };
        let host_bad = SshHost {
            id: "h2".to_string(),
            name: "Bad".to_string(),
            alias: "-evil".to_string(),
            hostname: "bad host".to_string(),
            port: 22,
            user: "-oProxyCommand=x".to_string(),
            key_id: String::new(),
            key_path: "~/.ssh/bad\"key".to_string(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: None,
            proxy_jump: None,
            proxy_command: None,
            notes: None,
            enabled: true,
        };
        let cfg = ManagedConfig {
            profiles: vec![base_profile()],
            ssh_hosts: vec![host_conflict, host_bad],
            ..Default::default()
        };
        let issues = validate_config(&cfg, &[], &[], &[], &dummy_health(), Path::new("/tmp/home"));
        assert!(issues.iter().any(|i| i.code == "HOST_CONFLICT_MANAGED"));
        assert!(issues.iter().any(|i| i.code == "INVALID_ALIAS"));
        assert!(issues.iter().any(|i| i.code == "INVALID_HOSTNAME"));
        assert!(issues.iter().any(|i| i.code == "INVALID_SSH_USER"));
        assert!(issues.iter().any(|i| i.code == "INVALID_KEY_PATH"));
    }

    #[test]
    fn checks_empty_ssh_host_id_english_conflict_and_key_path_basename_permissions() {
        use crate::models::{KeyAlgorithm, SshHost};

        let tmp = tempfile::TempDir::new().unwrap();
        let home_dir = tmp.path();
        let ssh_dir = home_dir.join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        let key_file = ssh_dir.join("id_ed25519_work");
        std::fs::write(&key_file, "dummy").unwrap();

        let make_host = |id: &str, name: &str, alias: &str, key_path: &str| SshHost {
            id: id.to_string(),
            name: name.to_string(),
            alias: alias.to_string(),
            hostname: "203.0.113.10".to_string(),
            port: 22,
            user: "root".to_string(),
            key_id: String::new(),
            key_path: key_path.to_string(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: None,
            proxy_jump: None,
            proxy_command: None,
            notes: None,
            enabled: true,
        };

        let mut prof = base_profile();
        prof.endpoints[0].key_id.clear();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        {
            prof.endpoints[0].key_path = "~/.ssh/ID_ED25519_WORK".to_string();
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            prof.endpoints[0].key_path = "~/.ssh/id_ed25519_work".to_string();
        }

        let cfg = ManagedConfig {
            profiles: vec![prof],
            ssh_hosts: vec![
                make_host("", "No ID Host", "srv-no-id", ""),
                make_host("h1", "Tokyo Node", "dup-box", "~/.ssh/id_ed25519_work"),
                make_host("h2", "Osaka Node", "dup-box", ""),
            ],
            ..Default::default()
        };

        let unsafe_key = SshKeyMeta {
            id: "id_ed25519_work".to_string(),
            filename: "id_ed25519_work".to_string(),
            path: key_file.to_string_lossy().to_string(),
            display_path: "~/.ssh/id_ed25519_work".to_string(),
            public_key_path: None,
            algorithm: KeyAlgorithm::Ed25519,
            bits: Some(256),
            fingerprint_sha256: None,
            comment: String::new(),
            public_key_text: None,
            has_private_key: true,
            permission_ok: false,
            permission_mode: "0644".to_string(),
            permission_detail: "Too open".to_string(),
            has_passphrase: Some(false),
            in_ssh_agent: false,
            modified_at: None,
            referenced_by: vec![],
            host_references: vec![],
            external_host_references: vec![],
            declared_purpose: None,
        };

        let issues = validate_config(&cfg, &[], &[], &[unsafe_key], &dummy_health(), home_dir);
        assert!(issues.iter().any(|i| i.code == "EMPTY_SSH_HOST_ID"));

        let conflict = issues
            .iter()
            .find(|i| i.code == "HOST_CONFLICT_MANAGED")
            .expect("expected SSH host alias conflict");
        assert!(
            conflict.message_en.is_ascii(),
            "English conflict message leaked non-ASCII text: {}",
            conflict.message_en
        );
        assert!(conflict.message_en.contains("SSH host \"Tokyo Node\""));

        let unsafe_perm_count = issues
            .iter()
            .filter(|i| i.code == "KEY_PERMISSION_UNSAFE")
            .count();
        assert_eq!(
            unsafe_perm_count, 2,
            "expected KEY_PERMISSION_UNSAFE for both profile endpoint and SSH host"
        );
    }

    #[test]
    fn rejects_invalid_endpoint_port_wildcards_non_https_and_pub_only_keys() {
        use crate::models::{KeyAlgorithm, SshHost};

        let mut prof = base_profile();
        prof.endpoints[0].port = 0;
        prof.endpoints[0].hostname = "-evil.com".to_string();
        prof.endpoints[0].user = "#root".to_string();
        prof.endpoints[0].aliases = vec!["*".to_string(), "#bad".to_string()];
        prof.endpoints[0].key_path = "~/.ssh/only_pub.pub".to_string();
        prof.endpoints[0].custom_key_settings_url = Some("http://insecure.example/keys".to_string());

        let pub_only_meta = SshKeyMeta {
            id: "only_pub".to_string(),
            filename: "only_pub".to_string(),
            path: "/tmp/home/.ssh/only_pub.pub".to_string(),
            display_path: "~/.ssh/only_pub.pub".to_string(),
            public_key_path: Some("/tmp/home/.ssh/only_pub.pub".to_string()),
            algorithm: KeyAlgorithm::Ed25519,
            bits: Some(256),
            fingerprint_sha256: None,
            comment: String::new(),
            public_key_text: Some("ssh-ed25519 AAAA".to_string()),
            has_private_key: false,
            permission_ok: true,
            permission_mode: "pub-only".to_string(),
            permission_detail: "Public key only".to_string(),
            has_passphrase: None,
            in_ssh_agent: false,
            modified_at: None,
            referenced_by: vec![],
            host_references: vec![],
            external_host_references: vec![],
            declared_purpose: None,
        };

        let bad_host = SshHost {
            id: "h-pub".to_string(),
            name: "PubOnly".to_string(),
            alias: "vps-pub".to_string(),
            hostname: "203.0.113.10".to_string(),
            port: 0,
            user: "root".to_string(),
            key_id: "only_pub".to_string(),
            key_path: "~/.ssh/only_pub".to_string(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: None,
            proxy_jump: None,
            proxy_command: None,
            notes: None,
            enabled: true,
        };

        let cfg = ManagedConfig {
            profiles: vec![prof],
            ssh_hosts: vec![bad_host],
            ..Default::default()
        };
        let issues = validate_config(
            &cfg,
            &[],
            &[],
            &[pub_only_meta],
            &dummy_health(),
            Path::new("/tmp/home"),
        );
        assert!(issues.iter().filter(|i| i.code == "INVALID_PORT").count() == 2);
        assert!(issues.iter().any(|i| i.code == "INVALID_HOSTNAME"));
        assert!(issues.iter().any(|i| i.code == "INVALID_SSH_USER"));
        assert!(issues.iter().filter(|i| i.code == "INVALID_ALIAS").count() == 2);
        assert!(issues.iter().any(|i| i.code == "INVALID_SETTINGS_URL"));
        assert!(issues.iter().filter(|i| i.code == "PUBLIC_KEY_AS_IDENTITY").count() == 2);
    }
}
