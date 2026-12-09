use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::core::parser::{expand_tilde, sanitize_profile_id};
use crate::models::{
    DiscoveredSshHost, EnvironmentHealth, GitIncludeRule, IssueSeverity, ManagedConfig,
    ProtectionMode, RouteStrategy, RuleKind, ScopeKind, SshKeyMeta, ValidationIssue,
};

pub fn validate_config(
    config: &ManagedConfig,
    compiled_rules: &[GitIncludeRule],
    external_hosts: &[DiscoveredSshHost],
    keys: &[SshKeyMeta],
    health: &EnvironmentHealth,
    home_dir: &Path,
) -> Vec<ValidationIssue> {
    let mut issues = Vec::new();

    // Check profile IDs, names, emails
    let mut seen_pids: HashMap<String, String> = HashMap::new();
    for profile in &config.profiles {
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

    // Build index of external unmanaged SSH hosts
    let mut external_host_tokens: HashSet<String> = HashSet::new();
    for eh in external_hosts.iter().filter(|h| !h.in_managed_block) {
        for p in &eh.patterns {
            if p != "*" && !p.starts_with('!') {
                external_host_tokens.insert(p.to_lowercase());
            }
        }
    }

    // Check key metadata map by path and id
    let key_by_id: HashMap<&str, &SshKeyMeta> = keys.iter().map(|k| (k.id.as_str(), k)).collect();

    // Check Host / Alias conflicts among enabled managed endpoints & against external hosts
    let mut seen_hosts: HashMap<String, (String, String, String)> = HashMap::new();
    for profile in config.profiles.iter().filter(|p| p.enabled) {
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
            if ep.is_default_host {
                tokens.push(hn.to_string());
            }
            for alias in &ep.aliases {
                let a = alias.trim();
                if !a.is_empty() {
                    if a.contains(char::is_whitespace) {
                        issues.push(ValidationIssue {
                            severity: IssueSeverity::Error,
                            code: "INVALID_ALIAS".to_string(),
                            message_zh: format!("SSH 别名「{a}」不能包含空格"),
                            message_en: format!("SSH alias \"{a}\" cannot contain whitespace"),
                            profile_id: Some(profile.id.clone()),
                            endpoint_id: Some(ep.id.clone()),
                            host: Some(a.to_string()),
                        });
                    } else {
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
                if let Some((prev_pid, prev_pname, _)) =
                    seen_hosts.insert(lower.clone(), (profile.id.clone(), profile.name.clone(), ep.id.clone()))
                {
                    let same_profile = prev_pid == profile.id;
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
                if !expanded.exists() {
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
                } else if let Some(km) = key_by_id.get(ep.key_id.as_str()) {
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
