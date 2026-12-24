use super::publish::{validate_existing_repo_publish_preflight, validate_publish_inputs};
use super::scan::{
    compute_merge_suggestions, discover_git_repos, extract_identity_from_ssh_command,
    inspect_single_repo,
};
use super::*;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Mutex;
use crate::core::generator::{build_apply_plan, compile_rules_with_home, PathContext};
use crate::infra::atomic_fs::atomic_write;
use crate::models::{IdentitySource, Profile, Protocol, RepoSwitchMode, ScannedRepo, ScopeKind};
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

#[test]
fn publish_preflight_checks_missing_branch_before_mutating_existing_repo() {
    // Existing repo with commits AND uncommitted changes (`will_commit_pre == true`)
    // MUST still fail preflight when target branch does not exist!
    let err = validate_existing_repo_publish_preflight(
        false,
        true,
        "feat: update",
        "main",
        true,
        true,
        false,
    )
    .unwrap_err();
    assert_eq!(err.code(), "VALIDATION_ERROR");
    assert!(err.to_string().contains("main"));

    // Existing repo with valid target branch passes preflight
    assert!(validate_existing_repo_publish_preflight(
        false,
        true,
        "feat: update",
        "master",
        true,
        true,
        true,
    )
    .is_ok());

    // Bind-only mode does not require pushing/checking branch existence
    assert!(validate_existing_repo_publish_preflight(
        true,
        false,
        "",
        "main",
        true,
        false,
        false,
    )
    .is_ok());
}

/// Create a hermetic `git` wrapper script in `temp_root` pinned to `home_dir/.gitconfig`
/// (with `GIT_CONFIG_NOSYSTEM=1`) so integration tests NEVER read real `~/.gitconfig`
/// and NEVER mutate process-global environment variables across parallel test threads.
fn make_isolated_git_tools(temp_root: &Path, home_dir: &Path) -> Option<ToolPaths> {
    if std_cmd("git")
        .arg("--version")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .is_err()
    {
        return None;
    }

    let gitconfig = home_dir.join(".gitconfig");

    #[cfg(unix)]
    let wrapper_path = {
        use std::os::unix::fs::PermissionsExt;
        let p = temp_root.join("isolated-git.sh");
        let sq = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let script = format!(
            "#!/bin/sh\nexport HOME={}\nexport GIT_CONFIG_GLOBAL={}\nexport GIT_CONFIG_NOSYSTEM=1\nexec git \"$@\"\n",
            sq(&home_dir.to_string_lossy()),
            sq(&gitconfig.to_string_lossy()),
        );
        fs::write(&p, script).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    };

    #[cfg(windows)]
    let wrapper_path = {
        let p = temp_root.join("isolated-git.cmd");
        let home_str = home_dir.to_string_lossy();
        let script = format!(
            "@echo off\r\nset \"HOME={home_str}\"\r\nset \"USERPROFILE={home_str}\"\r\nset \"GIT_CONFIG_GLOBAL={}\"\r\nset \"GIT_CONFIG_NOSYSTEM=1\"\r\ngit.exe %*\r\n",
            gitconfig.to_string_lossy(),
        );
        fs::write(&p, script).unwrap();
        p
    };

    Some(ToolPaths {
        git: Some(wrapper_path.to_string_lossy().to_string()),
        ..Default::default()
    })
}

fn run_isolated_git(tools: &ToolPaths, dir: &Path, args: &[&str]) -> String {
    let git_bin = resolve_git_bin(tools);
    let out = std_cmd(&git_bin)
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .expect("failed to spawn isolated git");
    assert!(
        out.status.success(),
        "git {:?} in {} failed: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn two_profile_managed_config() -> ManagedConfig {
    ManagedConfig {
        protection_mode: ProtectionMode::Strict,
        default_profile_id: None,
        profiles: vec![
            Profile {
                id: "work".to_string(),
                name: "Work".to_string(),
                color: "#10b981".to_string(),
                git_user_name: "Alice Work".to_string(),
                git_user_email: "alice@corp.example.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![SshEndpoint {
                    id: "ep-work".to_string(),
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
                    id: "sc-work".to_string(),
                    endpoint_id: Some("ep-work".to_string()),
                    kind: ScopeKind::OwnerGroup,
                    values: vec!["acme".to_string()],
                    protocols: vec![Protocol::Scp, Protocol::Ssh, Protocol::Https],
                    case_insensitive_variants: false,
                    auto_rewrite_url: false,
                    enabled: true,
                }],
                sign_commits: false,
                signing_key_path: None,
                notes: None,
            },
            Profile {
                id: "personal".to_string(),
                name: "Personal".to_string(),
                color: "#3b82f6".to_string(),
                git_user_name: "Alice Personal".to_string(),
                git_user_email: "alice@personal.example.com".to_string(),
                route_strategy: RouteStrategy::SshAlias,
                enabled: true,
                endpoints: vec![SshEndpoint {
                    id: "ep-personal".to_string(),
                    key_id: "id_ed25519_personal".to_string(),
                    key_path: "~/.ssh/id_ed25519_personal".to_string(),
                    platform: PlatformKind::Github,
                    hostname: "github.com".to_string(),
                    port: 22,
                    user: "git".to_string(),
                    aliases: vec!["github-personal".to_string()],
                    is_default_host: true,
                    identities_only: true,
                    use_keychain: false,
                    add_keys_to_agent: false,
                    proxy_jump: None,
                    proxy_command: None,
                    custom_key_settings_url: None,
                }],
                scopes: vec![MatchScope {
                    id: "sc-personal".to_string(),
                    endpoint_id: Some("ep-personal".to_string()),
                    kind: ScopeKind::Gitdir,
                    values: vec!["~/code/personal/".to_string()],
                    protocols: vec![],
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
    }
}

#[test]
fn inspect_single_repo_and_scan_repositories_prioritize_local_override_and_detect_worktree() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let app = tmp.path().join("app");
    let paths = PathContext::from_dirs(home.clone(), app);
    fs::create_dir_all(&paths.ssh_dir).unwrap();
    let Some(tools) = make_isolated_git_tools(tmp.path(), &home) else {
        return;
    };

    let cfg = two_profile_managed_config();
    let (planned, _) = build_apply_plan(&paths, &cfg, &[], None).unwrap();
    for pf in &planned {
        if let Some(ref content) = pf.proposed {
            atomic_write(&pf.path, content, pf.strict_perm).unwrap();
        }
    }

    let code_root = home.join("code");
    let work_repo = code_root.join("acme-api");
    let override_repo = code_root.join("acme-override");
    let wt_repo = code_root.join("acme-wt");
    let sub_repo = code_root.join("sub-mod");
    fs::create_dir_all(&work_repo).unwrap();
    fs::create_dir_all(&override_repo).unwrap();
    fs::create_dir_all(&sub_repo).unwrap();

    // 1. Work repo with initial commit + real git worktree
    run_isolated_git(&tools, &work_repo, &["init", "-b", "main"]);
    run_isolated_git(
        &tools,
        &work_repo,
        &["remote", "add", "origin", "git@github-work:acme/api.git"],
    );
    fs::write(work_repo.join("README.md"), "hello\n").unwrap();
    run_isolated_git(&tools, &work_repo, &["add", "README.md"]);
    run_isolated_git(
        &tools,
        &work_repo,
        &[
            "-c",
            "user.name=Alice Work",
            "-c",
            "user.email=alice@corp.example.com",
            "commit",
            "-m",
            "init",
        ],
    );
    run_isolated_git(
        &tools,
        &work_repo,
        &["worktree", "add", "-b", "feat", wt_repo.to_str().unwrap()],
    );

    // 2. Repo whose remote URL matches `work`, but has a LocalOverride for `personal`
    run_isolated_git(&tools, &override_repo, &["init", "-b", "main"]);
    run_isolated_git(
        &tools,
        &override_repo,
        &["remote", "add", "origin", "git@github-work:acme/override.git"],
    );
    run_isolated_git(&tools, &override_repo, &["config", "--local", "user.name", "Alice Personal"]);
    run_isolated_git(
        &tools,
        &override_repo,
        &["config", "--local", "user.email", "alice@personal.example.com"],
    );

    // 3. Submodule-style `.git` file pointing into an external `.git/modules/...` dir (NOT a worktree!)
    let fake_mod_dir = home.join("super").join(".git").join("modules").join("sub-mod");
    fs::create_dir_all(&fake_mod_dir).unwrap();
    run_isolated_git(&tools, &fake_mod_dir, &["init", "--bare"]);
    fs::write(
        sub_repo.join(".git"),
        "gitdir: ../../super/.git/modules/sub-mod\n",
    )
    .unwrap();

    // Directly test `inspect_single_repo` on override_repo first
    let compiled = compile_rules_with_home(&cfg, Some(&paths.home_dir));
    let ssh_cache = Arc::new(Mutex::new(HashMap::new()));
    let inspected = tauri::async_runtime::block_on(inspect_single_repo(
        override_repo.clone(),
        "~/code".to_string(),
        false,
        &paths,
        &tools,
        &cfg,
        &compiled,
        &[],
        ssh_cache,
    ));
    assert_eq!(inspected.identity_source, IdentitySource::LocalOverride);
    assert_eq!(
        inspected.local_email.as_deref(),
        Some("alice@personal.example.com")
    );
    // LocalOverride email MUST take precedence over rule match (`work`)!
    assert_eq!(inspected.matched_profile_id.as_deref(), Some("personal"));

    // Run full `scan_repositories` over `code_root`
    let scan = tauri::async_runtime::block_on(scan_repositories(
        &paths,
        &tools,
        &cfg,
        &[],
        &[code_root.to_string_lossy().to_string()],
        3,
    ))
    .unwrap();
    assert_eq!(scan.repos.len(), 4);

    let r_work = scan.repos.iter().find(|r| r.name == "acme-api").unwrap();
    assert!(!r_work.is_worktree);
    assert_eq!(r_work.matched_profile_id.as_deref(), Some("work"));
    assert_eq!(
        r_work.effective_email.as_deref(),
        Some("alice@corp.example.com")
    );
    assert_eq!(r_work.identity_source, IdentitySource::Rule);

    let r_wt = scan.repos.iter().find(|r| r.name == "acme-wt").unwrap();
    assert!(r_wt.is_worktree);
    assert_eq!(r_wt.matched_profile_id.as_deref(), Some("work"));

    let r_ov = scan.repos.iter().find(|r| r.name == "acme-override").unwrap();
    assert_eq!(r_ov.identity_source, IdentitySource::LocalOverride);
    assert_eq!(r_ov.matched_profile_id.as_deref(), Some("personal"));

    let r_sub = scan.repos.iter().find(|r| r.name == "sub-mod").unwrap();
    assert!(!r_sub.is_worktree);
}

#[test]
fn apply_repo_switch_batch_and_clear_local_override_round_trip() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    let Some(tools) = make_isolated_git_tools(tmp.path(), &home) else {
        return;
    };

    let cfg = two_profile_managed_config();
    let work = &cfg.profiles[0];
    let work_ep = &work.endpoints[0];

    let repo = tmp.path().join("service");
    fs::create_dir_all(&repo).unwrap();
    run_isolated_git(&tools, &repo, &["init", "-b", "main"]);
    run_isolated_git(
        &tools,
        &repo,
        &["remote", "add", "origin", "https://github.com/acme/service.git"],
    );
    run_isolated_git(
        &tools,
        &repo,
        &[
            "remote",
            "set-url",
            "--push",
            "origin",
            "https://github.com/acme/service.git",
        ],
    );

    let repo_str = repo.to_string_lossy().to_string();

    // 1. Preview rewrite
    let previews = preview_rewrite_remotes(
        std::slice::from_ref(&repo_str),
        "origin",
        work_ep,
        Some("github-work"),
        false,
        &tools,
    );
    assert_eq!(previews.len(), 1);
    assert!(previews[0].can_rewrite);
    assert_eq!(
        previews[0].new_url.as_deref(),
        Some("git@github-work:acme/service.git")
    );

    // 2. Apply RewriteRemote batch (updates BOTH url and pushurl)
    let rw_res = apply_repo_switch_batch(
        std::slice::from_ref(&repo_str),
        RepoSwitchMode::RewriteRemote,
        "origin",
        work,
        Some(work_ep),
        Some("github-work"),
        false,
        false,
        &tools,
    );
    assert_eq!(rw_res.succeeded, 1);
    assert_eq!(rw_res.failed, 0);
    assert_eq!(
        run_isolated_git(&tools, &repo, &["config", "--local", "--get", "remote.origin.url"]),
        "git@github-work:acme/service.git"
    );
    assert_eq!(
        run_isolated_git(
            &tools,
            &repo,
            &["config", "--local", "--get", "remote.origin.pushurl"]
        ),
        "git@github-work:acme/service.git"
    );

    // 3. Apply LocalOverride with core.sshCommand
    let ov_res = apply_repo_switch_batch(
        std::slice::from_ref(&repo_str),
        RepoSwitchMode::LocalOverride,
        "origin",
        work,
        Some(work_ep),
        None,
        false,
        true,
        &tools,
    );
    assert_eq!(ov_res.succeeded, 1);
    assert_eq!(
        run_isolated_git(&tools, &repo, &["config", "--local", "--get", "user.name"]),
        "Alice Work"
    );
    assert_eq!(
        run_isolated_git(&tools, &repo, &["config", "--local", "--get", "user.email"]),
        "alice@corp.example.com"
    );
    let ssh_cmd = run_isolated_git(
        &tools,
        &repo,
        &["config", "--local", "--get", "core.sshCommand"],
    );
    assert!(ssh_cmd.contains("id_ed25519_work"));

    // 4. Clear local overrides (including core.sshCommand)
    let clear1 = clear_local_override_batch(std::slice::from_ref(&repo_str), true, &tools);
    assert_eq!(clear1.succeeded, 1);
    assert!(clear1.items[0].detail.contains("user.name"));
    assert!(clear1.items[0].detail.contains("core.sshCommand"));

    // Clearing again when nothing is set succeeds cleanly
    let clear2 = clear_local_override_batch(std::slice::from_ref(&repo_str), true, &tools);
    assert_eq!(clear2.succeeded, 1);
    assert_eq!(clear2.items[0].detail, "No local override present");

    // 5. Reject option-like remote names and non-repo paths gracefully
    let bad_remote = apply_repo_switch_batch(
        std::slice::from_ref(&repo_str),
        RepoSwitchMode::RewriteRemote,
        "-evil",
        work,
        Some(work_ep),
        None,
        false,
        false,
        &tools,
    );
    assert_eq!(bad_remote.failed, 1);

    let non_repo = tmp.path().join("not-a-repo");
    fs::create_dir_all(&non_repo).unwrap();
    let bad_clear =
        clear_local_override_batch(&[non_repo.to_string_lossy().to_string()], false, &tools);
    assert_eq!(bad_clear.failed, 1);
}

#[test]
fn inspect_local_dir_and_publish_preflight_on_real_git_repo() {
    let tmp = TempDir::new().unwrap();
    let home = tmp.path().join("home");
    let app = tmp.path().join("app");
    fs::create_dir_all(&home).unwrap();
    let Some(tools) = make_isolated_git_tools(tmp.path(), &home) else {
        return;
    };
    let paths = PathContext::from_dirs(home, app);

    let repo = tmp.path().join("demo-app");
    fs::create_dir_all(&repo).unwrap();
    run_isolated_git(&tools, &repo, &["init", "-b", "main"]);
    fs::write(repo.join("index.txt"), "v1\n").unwrap();
    run_isolated_git(&tools, &repo, &["add", "index.txt"]);
    run_isolated_git(
        &tools,
        &repo,
        &[
            "-c",
            "user.name=Dev",
            "-c",
            "user.email=dev@example.com",
            "commit",
            "-m",
            "initial",
        ],
    );
    // Add an uncommitted dirty change
    fs::write(repo.join("dirty.txt"), "untracked\n").unwrap();

    let status = tauri::async_runtime::block_on(inspect_local_dir(
        &paths,
        &tools,
        repo.to_str().unwrap(),
    ));
    assert!(status.exists && status.is_dir && status.is_git_repo);
    assert!(status.has_commits);
    assert_eq!(status.current_branch.as_deref(), Some("main"));
    assert!(status.has_uncommitted_changes);
    assert!(!status.has_origin);
    assert!(status.origin_url.is_none());

    // Check real refs/heads/<branch> existence and feed into publish preflight
    let git_bin = resolve_git_bin(&tools);
    let main_exists = std_cmd(&git_bin)
        .arg("-C")
        .arg(&repo)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/main"])
        .status()
        .unwrap()
        .success();
    let missing_exists = std_cmd(&git_bin)
        .arg("-C")
        .arg(&repo)
        .args(["show-ref", "--verify", "--quiet", "refs/heads/release"])
        .status()
        .unwrap()
        .success();
    assert!(main_exists);
    assert!(!missing_exists);

    assert!(validate_existing_repo_publish_preflight(
        false,
        true,
        "chore: publish",
        "main",
        status.has_commits,
        status.has_uncommitted_changes,
        main_exists,
    )
    .is_ok());

    let missing_err = validate_existing_repo_publish_preflight(
        false,
        true,
        "chore: publish",
        "release",
        status.has_commits,
        status.has_uncommitted_changes,
        missing_exists,
    )
    .unwrap_err();
    assert_eq!(missing_err.code(), "VALIDATION_ERROR");
}
