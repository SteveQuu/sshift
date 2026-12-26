use super::config::{
    apply_changes_core, validate_rule_pack_read_path, validate_rule_pack_save_path,
};
use super::keys::{delete_key_core, rename_key_core};
use super::snapshots::apply_snapshot_rollback_core;
use super::ssh::{guard_detect_ssh_owner, merge_endpoint_test_results};
use super::*;
use crate::core::diff::{compute_hashes_for_planned, verify_hashes};
use crate::core::generator::{build_apply_plan, build_rule_pack, prepare_rule_pack_import};
use crate::infra::atomic_fs::atomic_write;
use crate::infra::snapshot::{create_snapshot, rollback_snapshot_with_extra_removals};
use crate::models::{
    CustomRule, FileHashes, GenerateKeyRequest, ProtectionMode, RulePackImportMode, SshHost,
    ToolPaths,
};
use crate::models::{MatchScope, PlatformKind, Profile, RouteStrategy, ScopeKind, SshEndpoint};
use tempfile::TempDir;

#[test]
fn full_non_destructive_apply_and_hash_conflict_flow() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));

    // Seed existing non-Git SSH host + git LFS config
    atomic_write(
        &ctx.ssh_config_path,
        "Host prod-bastion\n    HostName 10.9.8.7\n    User root\n",
        true,
    )
    .unwrap();
    atomic_write(
        &ctx.gitconfig_path,
        "[filter \"lfs\"]\n\tclean = git-lfs clean -- %f\n[user]\n\tname = Old Global\n\temail = old@example.com\n",
        false,
    )
    .unwrap();

    let cfg = ManagedConfig {
        protection_mode: ProtectionMode::Strict,
        default_profile_id: None,
        profiles: vec![Profile {
            id: "work".to_string(),
            name: "Company GitLab".to_string(),
            color: "#10b981".to_string(),
            git_user_name: "Bob".to_string(),
            git_user_email: "bob@corp.com".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![SshEndpoint {
                id: "ep-work".to_string(),
                key_id: "id_ed25519_work".to_string(),
                key_path: "~/.ssh/id_ed25519_work".to_string(),
                platform: PlatformKind::Gitlab,
                hostname: "git.corp.com".to_string(),
                port: 2000,
                user: "git".to_string(),
                aliases: vec!["gitlab-corp".to_string()],
                is_default_host: true,
                identities_only: true,
                use_keychain: false,
                add_keys_to_agent: true,
                proxy_jump: None,
                proxy_command: None,
                custom_key_settings_url: None,
            }],
            scopes: vec![MatchScope {
                id: "sc-1".to_string(),
                endpoint_id: Some("ep-work".to_string()),
                kind: ScopeKind::AllHost,
                values: vec![],
                protocols: vec![Protocol::Ssh, Protocol::Scp, Protocol::Https],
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

    let (planned, _rules) = build_apply_plan(&ctx, &cfg, &[], None).unwrap();
    let hashes = compute_hashes_for_planned(&planned);
    assert!(verify_hashes(&hashes, &planned).is_ok());

    // Reject arbitrary unallowlisted path and reject empty hashes when files are changing
    let mut evil_hashes = hashes.clone();
    evil_hashes
        .files
        .insert(ctx.ssh_dir.join("id_ed25519").to_string_lossy().to_string(), String::new());
    assert!(verify_hashes(&evil_hashes, &planned).is_err());
    assert!(verify_hashes(&FileHashes::default(), &planned).is_err());

    // Snapshot and write
    let targets: Vec<_> = planned.iter().map(|p| p.path.clone()).collect();
    let snap = create_snapshot(&ctx, &targets, "initial apply").unwrap();
    for pf in &planned {
        if let Some(ref content) = pf.proposed {
            atomic_write(&pf.path, content, pf.strict_perm).unwrap();
        }
    }

    // Verify original external entries preserved and old global user stripped in strict mode
    let ssh_after = fs::read_to_string(&ctx.ssh_config_path).unwrap();
    assert!(ssh_after.contains("Host prod-bastion"));
    assert!(ssh_after.contains("Host git.corp.com gitlab-corp"));
    assert!(ssh_after.contains("Port 2000"));

    let git_after = fs::read_to_string(&ctx.gitconfig_path).unwrap();
    assert!(git_after.contains("[filter \"lfs\"]"));
    assert!(!git_after.contains("Old Global"));
    assert!(git_after.contains("useConfigOnly = true"));
    assert!(git_after.contains("ssh://git@git.corp.com:2000/**"));

    let work_sub = fs::read_to_string(ctx.gitconfig_d_dir.join("work")).unwrap();
    assert!(work_sub.contains("email = bob@corp.com"));

    // Verify stale hashes are rejected!
    let (planned_after, _) = build_apply_plan(&ctx, &cfg, &[], None).unwrap();
    assert!(verify_hashes(&hashes, &planned_after).is_err());

    // Rollback restores exact original state and removes created sub-file
    rollback_snapshot_with_extra_removals(&ctx, &snap.id, &[]).unwrap();
    assert!(fs::read_to_string(&ctx.gitconfig_path)
        .unwrap()
        .contains("Old Global"));
    assert!(!ctx.gitconfig_d_dir.join("work").exists());
}

#[test]
fn guards_rule_pack_save_and_read_paths() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    fs::create_dir_all(&ctx.gitconfig_d_dir).unwrap();
    fs::create_dir_all(&ctx.app_data_dir).unwrap();
    let exports_dir = tmp.path().join("exports");
    fs::create_dir_all(&exports_dir).unwrap();

    let ok_path = exports_dir.join("rules.json");
    assert!(validate_rule_pack_save_path(&ctx, ok_path.to_str().unwrap()).is_ok());

    // Reject non-json extension and sensitive locations
    assert!(validate_rule_pack_save_path(&ctx, exports_dir.join("rules.txt").to_str().unwrap()).is_err());
    assert!(validate_rule_pack_save_path(&ctx, ctx.gitconfig_path.to_str().unwrap()).is_err());
    assert!(validate_rule_pack_save_path(&ctx, ctx.ssh_dir.join("pack.json").to_str().unwrap()).is_err());
    assert!(validate_rule_pack_save_path(&ctx, ctx.gitconfig_d_dir.join("pack.json").to_str().unwrap()).is_err());
    assert!(validate_rule_pack_save_path(&ctx, ctx.app_data_dir.join("pack.json").to_str().unwrap()).is_err());

    // Reject symlink parent escaping into ~/.ssh
    #[cfg(unix)]
    {
        let link_dir = tmp.path().join("link-ssh");
        std::os::unix::fs::symlink(&ctx.ssh_dir, &link_dir).unwrap();
        assert!(validate_rule_pack_save_path(&ctx, link_dir.join("pack.json").to_str().unwrap()).is_err());
    }

    // Read guard refuses ~/.ssh and app_data_dir
    let ssh_json = ctx.ssh_dir.join("pack.json");
    fs::write(&ssh_json, "{}").unwrap();
    assert!(validate_rule_pack_read_path(&ctx, ssh_json.to_str().unwrap()).is_err());
    let app_json = ctx.app_data_dir.join("state.json");
    fs::write(&app_json, "{}").unwrap();
    assert!(validate_rule_pack_read_path(&ctx, app_json.to_str().unwrap()).is_err());
    fs::write(&ok_path, "{}").unwrap();
    assert!(validate_rule_pack_read_path(&ctx, ok_path.to_str().unwrap()).is_ok());
}

#[test]
fn backs_up_corrupt_store_json_on_startup() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.app_data_dir).unwrap();
    fs::write(ctx.store_path(), "{corrupt json").unwrap();

    let state = AppState::new(ctx.clone());
    let backup = state.corrupt_store_backup.expect("expected corrupt backup path");
    assert!(Path::new(&backup).is_file());
    assert_eq!(fs::read_to_string(&backup).unwrap(), "{corrupt json");
}

#[test]
fn redacts_passphrase_in_generate_key_request_debug() {
    let req = GenerateKeyRequest {
        filename: "id_ed25519_test".to_string(),
        algorithm: crate::models::KeyAlgorithm::Ed25519,
        bits: None,
        comment: "alice@example.com".to_string(),
        passphrase: "super-secret-passphrase".to_string(),
        add_to_agent: false,
        use_apple_keychain: false,
        purpose: None,
    };
    let dbg = format!("{req:?}");
    assert!(!dbg.contains("super-secret-passphrase"));
    assert!(dbg.contains("[REDACTED]"));
}

#[test]
fn collects_full_deduplicated_snapshot_target_set() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));

    let prev_cfg = ManagedConfig {
        managed_profile_ids: vec!["legacy-id".to_string()],
        profiles: vec![Profile {
            id: "work".to_string(),
            name: "Work".to_string(),
            color: "#10b981".to_string(),
            git_user_name: "Alice".to_string(),
            git_user_email: "alice@corp.com".to_string(),
            route_strategy: RouteStrategy::SshAlias,
            enabled: true,
            endpoints: vec![],
            scopes: vec![],
            sign_commits: false,
            signing_key_path: None,
            notes: None,
        }],
        ..Default::default()
    };

    let mut next_cfg = prev_cfg.clone();
    next_cfg.profiles.push(Profile {
        id: "personal".to_string(),
        name: "Personal".to_string(),
        color: "#3b82f6".to_string(),
        git_user_name: "Alice".to_string(),
        git_user_email: "alice@example.com".to_string(),
        route_strategy: RouteStrategy::SshAlias,
        enabled: true,
        endpoints: vec![],
        scopes: vec![],
        sign_commits: false,
        signing_key_path: None,
        notes: None,
    });

    let planned = vec![PlannedFile {
        path: ctx.ssh_config_path.clone(),
        display_path: "~/.ssh/config".to_string(),
        original: None,
        proposed: Some("Host x\n".to_string()),
        strict_perm: true,
    }];

    let targets = collect_full_snapshot_targets(&ctx, &planned, &prev_cfg, &next_cfg);
    assert!(targets.contains(&ctx.ssh_config_path));
    assert!(targets.contains(&ctx.gitconfig_path));
    assert!(targets.contains(&ctx.gitconfig_d_dir.join("legacy-id")));
    assert!(targets.contains(&ctx.gitconfig_d_dir.join("work")));
    assert!(targets.contains(&ctx.gitconfig_d_dir.join("personal")));
    let unique: HashSet<_> = targets.iter().collect();
    assert_eq!(unique.len(), targets.len());
}

#[test]
fn prunes_stale_last_tests_and_compares_tested_at_timestamps() {
    use crate::models::SshHost;

    let make_res = |id: &str, ts: &str| SshTestResult {
        endpoint_id: id.to_string(),
        profile_id: "p1".to_string(),
        target_host: "github.com".to_string(),
        success: true,
        authenticated_user: None,
        exit_code: Some(0),
        latency_ms: 10,
        summary: "ok".to_string(),
        raw_output: String::new(),
        tested_at: ts.to_string(),
        command: "ssh -T github.com".to_string(),
        verbose: false,
    };

    assert!(is_newer_tested_at(
        "2026-12-17T06:15:00.500+00:00",
        "2026-12-17T06:15:00.100Z"
    ));
    assert!(!is_newer_tested_at(
        "2026-12-17T06:14:59Z",
        "2026-12-17T06:15:00Z"
    ));

    let mut cfg = ManagedConfig::default();
    cfg.profiles.push(Profile {
        id: "p1".to_string(),
        name: "P1".to_string(),
        color: "#3b82f6".to_string(),
        git_user_name: "A".to_string(),
        git_user_email: "a@b.c".to_string(),
        route_strategy: RouteStrategy::SshAlias,
        enabled: true,
        endpoints: vec![SshEndpoint {
            id: "ep-live".to_string(),
            key_id: String::new(),
            key_path: String::new(),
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
        scopes: vec![],
        sign_commits: false,
        signing_key_path: None,
        notes: None,
    });
    cfg.ssh_hosts.push(SshHost {
        id: "h-live".to_string(),
        name: "Live".to_string(),
        alias: "live".to_string(),
        hostname: "1.2.3.4".to_string(),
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
    });

    let mut last_tests = BTreeMap::new();
    last_tests.insert("ep-live".to_string(), make_res("ep-live", "2026-12-17T06:00:00Z"));
    last_tests.insert("ep-deleted".to_string(), make_res("ep-deleted", "2026-12-17T06:00:00Z"));
    last_tests.insert(
        "ssh_host:h-live".to_string(),
        make_res("h-live", "2026-12-17T06:00:00Z"),
    );
    last_tests.insert(
        "ssh_host:h-deleted".to_string(),
        make_res("h-deleted", "2026-12-17T06:00:00Z"),
    );

    prune_stale_last_tests(&mut last_tests, &cfg);
    assert!(last_tests.contains_key("ep-live"));
    assert!(!last_tests.contains_key("ep-deleted"));
    assert!(last_tests.contains_key("ssh_host:h-live"));
    assert!(!last_tests.contains_key("ssh_host:h-deleted"));
}

#[test]
fn key_purposes_and_parent_dir_respect_platform_case_sensitivity() {
    let mut map = BTreeMap::new();
    map.insert("id_ed25519_Work".to_string(), KeyPurpose::Git);
    set_key_purpose_in_map(&mut map, "id_ed25519_work", Some(KeyPurpose::SshHost));

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        assert_eq!(map.len(), 1);
        assert_eq!(map.get("id_ed25519_work"), Some(&KeyPurpose::SshHost));
        assert!(same_path_dir(
            Path::new("/Users/Alice/.ssh"),
            Path::new("/users/alice/.SSH")
        ));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        assert_eq!(map.len(), 2);
        assert_eq!(map.get("id_ed25519_Work"), Some(&KeyPurpose::Git));
        assert_eq!(map.get("id_ed25519_work"), Some(&KeyPurpose::SshHost));
        assert!(!same_path_dir(
            Path::new("/home/Alice/.ssh"),
            Path::new("/home/alice/.ssh")
        ));
    }
}

#[test]
fn read_external_context_skips_onbranch_and_populates_resolved_identity() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.home_dir).unwrap();
    fs::write(
        ctx.home_dir.join(".gitconfig-ext"),
        "[user]\n\tname = Ext Name\n\temail = ext@example.com\n",
    )
    .unwrap();
    fs::write(
        &ctx.gitconfig_path,
        "[includeIf \"onbranch:main\"]\n\tpath = ~/.gitconfig-ext\n[includeIf \"gitdir/i:~/ext/\"]\n\tpath = ~/.gitconfig-ext\n",
    )
    .unwrap();

    let (_, ext_rules) = read_external_context(&ctx);
    assert_eq!(ext_rules.len(), 1);
    assert_eq!(ext_rules[0].kind, RuleKind::Gitdir);
    assert_eq!(ext_rules[0].resolved_name.as_deref(), Some("Ext Name"));
    assert_eq!(ext_rules[0].resolved_email.as_deref(), Some("ext@example.com"));
}

fn sample_work_profile(id: &str, email: &str, key_name: &str, alias: &str) -> Profile {
    Profile {
        id: id.to_string(),
        name: format!("Profile {id}"),
        color: "#10b981".to_string(),
        git_user_name: format!("User {id}"),
        git_user_email: email.to_string(),
        route_strategy: RouteStrategy::SshAlias,
        enabled: true,
        endpoints: vec![SshEndpoint {
            id: format!("ep-{id}"),
            key_id: key_name.to_string(),
            key_path: format!("~/.ssh/{key_name}"),
            platform: PlatformKind::Github,
            hostname: "github.com".to_string(),
            port: 22,
            user: "git".to_string(),
            aliases: vec![alias.to_string()],
            is_default_host: false,
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            proxy_jump: None,
            proxy_command: None,
            custom_key_settings_url: None,
        }],
        scopes: vec![MatchScope {
            id: format!("sc-{id}"),
            endpoint_id: Some(format!("ep-{id}")),
            kind: ScopeKind::OwnerGroup,
            values: vec![format!("org-{id}")],
            protocols: vec![Protocol::Scp],
            case_insensitive_variants: false,
            auto_rewrite_url: false,
            enabled: true,
        }],
        sign_commits: false,
        signing_key_path: None,
        notes: None,
    }
}

fn seed_dummy_keypair(ctx: &PathContext, filename: &str) {
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let priv_path = ctx.ssh_dir.join(filename);
    let pub_path = ctx.ssh_dir.join(format!("{filename}.pub"));
    // Non-secret dummy placeholder (passes file existence & 0600 checks cleanly)
    atomic_write(&priv_path, "dummy-private-key-placeholder\n", true).unwrap();
    atomic_write(
        &pub_path,
        &format!("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKeyData0000000000000000000000000000000 {filename}@test\n"),
        false,
    )
    .unwrap();
}

#[test]
fn read_only_mode_blocks_mutating_command_cores_and_proxy_command_probes() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    seed_dummy_keypair(&ctx, "id_ed25519_ro");

    let initial_store = default_persisted_store();
    let mut ro_cfg = initial_store.config.clone();
    ro_cfg.protection_mode = ProtectionMode::ReadOnly;

    // 1. Transitioning into ReadOnly succeeds without touching native files
    let (ro_store, apply_res) = apply_changes_core(
        &ctx,
        initial_store,
        ro_cfg.clone(),
        FileHashes::default(),
        "enter read-only",
        None,
        Some(true),
    )
    .unwrap();
    assert_eq!(ro_store.config.protection_mode, ProtectionMode::ReadOnly);
    assert!(ro_store.settings.onboarding_completed);
    assert!(apply_res.applied_files.is_empty());
    assert!(!ctx.ssh_config_path.exists());
    assert!(!ctx.gitconfig_path.exists());

    // 2. Subsequent apply_changes in ReadOnly (without onboarding completion) is rejected
    let err_apply = apply_changes_core(
        &ctx,
        ro_store.clone(),
        ro_cfg,
        FileHashes::default(),
        "blocked",
        None,
        None,
    )
    .unwrap_err();
    assert_eq!(err_apply.code(), "READ_ONLY_MODE");

    // 3. Snapshot rollback is rejected in ReadOnly
    let err_rb = apply_snapshot_rollback_core(&ctx, ro_store.clone(), "snap-any").unwrap_err();
    assert_eq!(err_rb.code(), "READ_ONLY_MODE");

    // 4. Key deletion and rename are rejected in ReadOnly
    let err_del = delete_key_core(
        &ctx,
        &ro_store.config,
        &ToolPaths::default(),
        "id_ed25519_ro",
        "id_ed25519_ro",
        None,
    )
    .unwrap_err();
    assert_eq!(err_del.code(), "READ_ONLY_MODE");

    let err_ren = rename_key_core(
        &ctx,
        ro_store.clone(),
        "id_ed25519_ro",
        "id_ed25519_ro_new",
    )
    .unwrap_err();
    assert_eq!(err_ren.code(), "READ_ONLY_MODE");

    // 5. detect_ssh_owner rejects arbitrary proxy_command in ReadOnly, allows safe probes
    assert_eq!(
        guard_detect_ssh_owner(true, Some("nc -X connect 127.0.0.1:8080 %h %p"))
            .unwrap_err()
            .code(),
        "READ_ONLY_MODE"
    );
    assert!(guard_detect_ssh_owner(true, None).is_ok());
    assert!(guard_detect_ssh_owner(true, Some("   ")).is_ok());
    assert!(guard_detect_ssh_owner(false, Some("nc %h %p")).is_ok());
}

#[test]
fn apply_changes_and_snapshot_rollback_full_round_trip_and_mid_rollback_recovery() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    seed_dummy_keypair(&ctx, "id_ed25519_work");
    seed_dummy_keypair(&ctx, "id_ed25519_personal");

    // Apply v1 (1 profile: work)
    let store0 = default_persisted_store();
    let cfg_v1 = ManagedConfig {
        protection_mode: ProtectionMode::Strict,
        profiles: vec![sample_work_profile(
            "work",
            "alice@corp.com",
            "id_ed25519_work",
            "github-work",
        )],
        ..Default::default()
    };
    let (plan1, _) = build_apply_plan(&ctx, &cfg_v1, &[], None).unwrap();
    let hashes1 = compute_hashes_for_planned(&plan1);

    let (store1, res1) =
        apply_changes_core(&ctx, store0, cfg_v1.clone(), hashes1, "apply v1", None, None).unwrap();
    assert!(res1.snapshot_id.is_some());
    assert!(ctx.gitconfig_d_dir.join("work").is_file());
    assert_eq!(store1.config.managed_profile_ids, vec!["work"]);

    // Apply v2 (2 profiles: work + personal)
    let mut cfg_v2 = store1.config.clone();
    cfg_v2.profiles.push(sample_work_profile(
        "personal",
        "alice@home.me",
        "id_ed25519_personal",
        "github-home",
    ));
    let (plan2, _) =
        build_apply_plan(&ctx, &cfg_v2, &store1.config.managed_profile_ids, None).unwrap();
    let hashes2 = compute_hashes_for_planned(&plan2);

    let (store2, res2) =
        apply_changes_core(&ctx, store1, cfg_v2.clone(), hashes2, "apply v2", None, None).unwrap();
    let snap_before_v2 = res2.snapshot_id.expect("v2 apply must create pre-v2 snapshot");
    assert!(ctx.gitconfig_d_dir.join("personal").is_file());
    assert_eq!(store2.config.profiles.len(), 2);

    // Rollback to snap_before_v2: restores v1 AND removes orphan ~/.gitconfig.d/personal!
    let (store_after_rb, backup_meta) =
        apply_snapshot_rollback_core(&ctx, store2, &snap_before_v2).unwrap();
    assert_eq!(store_after_rb.config.profiles.len(), 1);
    assert_eq!(store_after_rb.config.profiles[0].id, "work");
    assert!(ctx.gitconfig_d_dir.join("work").is_file());
    assert!(
        !ctx.gitconfig_d_dir.join("personal").exists(),
        "orphan managed snippet for v2 profile must be removed on rollback"
    );
    assert!(backup_meta.id.len() > 4);

    // Now test mid-rollback recovery when `save_store` fails after native files were rewritten!
    // Re-apply v2 cleanly first
    let (plan_v2b, _) = build_apply_plan(
        &ctx,
        &cfg_v2,
        &store_after_rb.config.managed_profile_ids,
        None,
    )
    .unwrap();
    let hashes_v2b = compute_hashes_for_planned(&plan_v2b);
    let (store_v2b, res_v2b) = apply_changes_core(
        &ctx,
        store_after_rb,
        cfg_v2,
        hashes_v2b,
        "re-apply v2",
        None,
        None,
    )
    .unwrap();
    let snap_before_v2b = res_v2b.snapshot_id.unwrap();
    assert!(ctx.gitconfig_d_dir.join("personal").is_file());

    // Sabotage `state.json` by replacing it with a non-empty directory so `save_store` fails!
    let store_path = ctx.store_path();
    fs::remove_file(&store_path).unwrap();
    fs::create_dir_all(store_path.join("blocker")).unwrap();

    let rb_err = apply_snapshot_rollback_core(&ctx, store_v2b, &snap_before_v2b).unwrap_err();
    assert_eq!(rb_err.code(), "INTERNAL_ERROR");
    assert!(
        rb_err
            .to_string()
            .contains("automatically reverted from pre-rollback backup"),
        "expected auto-revert notice, got: {rb_err}"
    );
    // Native files MUST have been automatically reverted back to v2!
    assert!(
        ctx.gitconfig_d_dir.join("personal").is_file(),
        "mid-rollback save_store failure must revert native files back to pre-rollback state"
    );
    assert!(fs::read_to_string(&ctx.ssh_config_path)
        .unwrap()
        .contains("github-home"));
}

#[test]
fn rename_key_and_delete_key_protect_external_hosts_and_update_managed_refs() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    seed_dummy_keypair(&ctx, "id_ed25519_ext");
    seed_dummy_keypair(&ctx, "id_ed25519_work");
    seed_dummy_keypair(&ctx, "id_ed25519_unused");

    // Seed unmanaged SSH host referencing id_ed25519_ext
    atomic_write(
        &ctx.ssh_config_path,
        "Host legacy-box\n    HostName 10.1.2.3\n    User ubuntu\n    IdentityFile ~/.ssh/id_ed25519_ext\n",
        true,
    )
    .unwrap();

    let mut work_profile =
        sample_work_profile("work", "alice@corp.com", "id_ed25519_work", "github-work");
    work_profile.sign_commits = true;
    work_profile.signing_key_path = Some("~/.ssh/id_ed25519_work.pub".to_string());

    let mut cfg = ManagedConfig {
        protection_mode: ProtectionMode::Strict,
        profiles: vec![work_profile],
        ..Default::default()
    };
    cfg.key_purposes
        .insert("id_ed25519_work".to_string(), KeyPurpose::Git);

    let (plan, _) = build_apply_plan(&ctx, &cfg, &[], None).unwrap();
    let hashes = compute_hashes_for_planned(&plan);
    let (store, _) =
        apply_changes_core(&ctx, default_persisted_store(), cfg, hashes, "seed", None, None)
            .unwrap();

    // 1. External unmanaged host blocks BOTH delete_key and rename_key
    let del_ext = delete_key_core(
        &ctx,
        &store.config,
        &ToolPaths::default(),
        "id_ed25519_ext",
        "id_ed25519_ext",
        None,
    )
    .unwrap_err();
    assert_eq!(del_ext.code(), "KEY_IN_USE");
    assert!(del_ext.to_string().contains("legacy-box"));

    let ren_ext = rename_key_core(
        &ctx,
        store.clone(),
        "id_ed25519_ext",
        "id_ed25519_ext_new",
    )
    .unwrap_err();
    assert_eq!(ren_ext.code(), "KEY_IN_USE");
    assert!(ren_ext.to_string().contains("legacy-box"));

    // 2. Managed profile blocks delete_key (and draft_config reference blocks delete_key too)
    let del_work = delete_key_core(
        &ctx,
        &store.config,
        &ToolPaths::default(),
        "id_ed25519_work",
        "id_ed25519_work",
        None,
    )
    .unwrap_err();
    assert_eq!(del_work.code(), "KEY_IN_USE");

    let mut draft_using_unused = store.config.clone();
    draft_using_unused.profiles.push(sample_work_profile(
        "draft-p",
        "d@example.com",
        "id_ed25519_unused",
        "github-draft",
    ));
    let del_draft_ref = delete_key_core(
        &ctx,
        &store.config,
        &ToolPaths::default(),
        "id_ed25519_unused",
        "id_ed25519_unused",
        Some(&draft_using_unused),
    )
    .unwrap_err();
    assert_eq!(del_draft_ref.code(), "KEY_IN_USE");

    // 3. rename_key_core renames keypair, updates profile endpoint + signing key + purpose + native files
    let (store_renamed, ren_res) = rename_key_core(
        &ctx,
        store,
        "id_ed25519_work",
        "id_ed25519_work_v2",
    )
    .unwrap();
    assert_eq!(ren_res.updated_endpoints, 1);
    assert_eq!(ren_res.updated_signing, 1);
    assert!(ren_res.snapshot_id.is_some());
    assert!(!ctx.ssh_dir.join("id_ed25519_work").exists());
    assert!(ctx.ssh_dir.join("id_ed25519_work_v2").is_file());
    assert!(ctx.ssh_dir.join("id_ed25519_work_v2.pub").is_file());
    assert_eq!(
        store_renamed.config.profiles[0].endpoints[0].key_path,
        "~/.ssh/id_ed25519_work_v2"
    );
    assert_eq!(
        store_renamed.config.profiles[0].signing_key_path.as_deref(),
        Some("~/.ssh/id_ed25519_work_v2.pub")
    );
    assert_eq!(
        store_renamed.config.key_purposes.get("id_ed25519_work_v2"),
        Some(&KeyPurpose::Git)
    );
    assert!(fs::read_to_string(&ctx.ssh_config_path)
        .unwrap()
        .contains("id_ed25519_work_v2"));
    assert!(fs::read_to_string(ctx.gitconfig_d_dir.join("work"))
        .unwrap()
        .contains("id_ed25519_work_v2.pub"));

    // 4. Mismatched confirmation filename fails validation; unreferenced key passes all ref guards
    let mismatch = delete_key_core(
        &ctx,
        &store_renamed.config,
        &ToolPaths::default(),
        "id_ed25519_unused",
        "wrong_name",
        None,
    )
    .unwrap_err();
    assert_eq!(mismatch.code(), "VALIDATION_ERROR");

    match delete_key_core(
        &ctx,
        &store_renamed.config,
        &ToolPaths::default(),
        "id_ed25519_unused",
        "id_ed25519_unused",
        None,
    ) {
        Ok(remaining_keys) => {
            assert!(!ctx.ssh_dir.join("id_ed25519_unused").exists());
            assert!(!remaining_keys.iter().any(|k| k.filename == "id_ed25519_unused"));
        }
        // Headless / sandboxed macOS/Linux environments may not have OS Trash service (Finder/GVFS);
        // verify it cleared all SSHift validation & KeyInUse guards and only failed at Trash IPC.
        Err(err) => {
            assert_eq!(err.code(), "INTERNAL_ERROR", "unexpected error: {err}");
            assert!(
                err.to_string().contains("Trash"),
                "expected Trash IPC error in headless env, got: {err}"
            );
        }
    }
}

#[test]
fn rule_pack_export_and_import_merge_deduplication_end_to_end() {
    let tmp = TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    let export_dir = tmp.path().join("exports");
    fs::create_dir_all(&export_dir).unwrap();
    let pack_path = export_dir.join("team-pack.json");

    let mut base_cfg = ManagedConfig {
        protection_mode: ProtectionMode::Strict,
        profiles: vec![sample_work_profile(
            "work",
            "alice@corp.com",
            "id_ed25519_work",
            "github-work",
        )],
        custom_rules: vec![CustomRule {
            id: "cr-1".to_string(),
            profile_id: "work".to_string(),
            kind: RuleKind::Gitdir,
            pattern: "~/work/".to_string(),
            enabled: true,
        }],
        ssh_hosts: vec![SshHost {
            id: "host-1".to_string(),
            name: "Bastion".to_string(),
            alias: "bastion-a".to_string(),
            hostname: "10.0.0.1".to_string(),
            port: 22,
            user: "ubuntu".to_string(),
            key_id: "id_ed25519_b".to_string(),
            key_path: "~/.ssh/id_ed25519_b".to_string(),
            identities_only: true,
            use_keychain: false,
            add_keys_to_agent: false,
            server_alive_interval: Some(60),
            proxy_jump: Some("jump-a".to_string()),
            proxy_command: Some("nc -X connect %h %p".to_string()),
            notes: None,
            enabled: true,
        }],
        rule_order: vec!["gitdir/i:~/work/".to_string()],
        ..Default::default()
    };
    base_cfg.profiles[0].endpoints[0].proxy_jump = Some("corp-jump".to_string());
    base_cfg.profiles[0].endpoints[0].proxy_command = Some("evil-proxy".to_string());

    // Export rule pack from a different teammate's config that reuses the EXACT same IDs
    // (`work`, `ep-work`, `sc-work`, `cr-1`, `host-1`) but different email & rule_order
    let mut incoming_cfg = base_cfg.clone();
    incoming_cfg.profiles[0].git_user_email = "bob@other-team.com".to_string();
    incoming_cfg.profiles[0].endpoints[0].proxy_jump = Some("corp-jump".to_string());
    incoming_cfg.profiles[0].endpoints[0].proxy_command = Some("evil-proxy".to_string());
    incoming_cfg.ssh_hosts[0].alias = "bastion-b".to_string();
    incoming_cfg.rule_order = vec![
        "gitdir/i:~/work/".to_string(),
        "hasconfig:remote.*.url:git@github.com:org-work/**".to_string(),
    ];

    let pack = build_rule_pack(&incoming_cfg, &ctx.home_dir, "0.1.14");
    let json = serde_json::to_string_pretty(&pack).unwrap();
    assert!(!json.contains("PRIVATE KEY"));
    let safe_save = validate_rule_pack_save_path(&ctx, pack_path.to_str().unwrap()).unwrap();
    atomic_write(&safe_save, &json, false).unwrap();

    // Read back via guarded read path & merge into `base_cfg` (colliding IDs across every entity!)
    let safe_read = validate_rule_pack_read_path(&ctx, pack_path.to_str().unwrap()).unwrap();
    let loaded = fs::read_to_string(&safe_read).unwrap();
    let plan = prepare_rule_pack_import(&base_cfg, &loaded, RulePackImportMode::Merge).unwrap();

    // Exact-duplicate self-merge skips cleanly
    let self_pack = build_rule_pack(&base_cfg, &ctx.home_dir, "0.1.14");
    let self_json = serde_json::to_string(&self_pack).unwrap();
    let self_plan =
        prepare_rule_pack_import(&base_cfg, &self_json, RulePackImportMode::Merge).unwrap();
    assert_eq!(self_plan.next_config.profiles.len(), 1);
    assert_eq!(self_plan.skipped_profiles, vec!["Profile work"]);

    // All colliding IDs must be deduplicated cleanly!
    assert_eq!(plan.next_config.profiles.len(), 2);
    assert_eq!(plan.renamed_profiles.len(), 1);
    let ep_ids: HashSet<_> = plan
        .next_config
        .profiles
        .iter()
        .flat_map(|p| p.endpoints.iter().map(|e| e.id.as_str()))
        .collect();
    assert_eq!(ep_ids.len(), 2);
    // Remapped scope must still point to the remapped endpoint ID!
    let imported_prof = &plan.next_config.profiles[1];
    assert_eq!(
        imported_prof.scopes[0].endpoint_id.as_deref(),
        Some(imported_prof.endpoints[0].id.as_str())
    );
    // ProxyJump and ProxyCommand MUST be stripped on import!
    assert!(imported_prof.endpoints[0].proxy_command.is_none());
    assert!(imported_prof.endpoints[0].proxy_jump.is_none());
    assert_eq!(plan.next_config.custom_rules.len(), 2);
    assert_ne!(
        plan.next_config.custom_rules[0].id,
        plan.next_config.custom_rules[1].id
    );
    assert_eq!(plan.next_config.ssh_hosts.len(), 2);
    assert_ne!(
        plan.next_config.ssh_hosts[0].id,
        plan.next_config.ssh_hosts[1].id
    );
    assert!(plan.next_config.ssh_hosts[1].proxy_command.is_none());
    assert!(plan.next_config.ssh_hosts[1].proxy_jump.is_none());
    // Merged rule_order preserves existing order and appends new rules without duplicates
    assert_eq!(plan.next_config.rule_order.len(), 2);
}

#[test]
fn merge_endpoint_test_results_guards_against_out_of_order_and_deleted_endpoints() {
    let mut store = default_persisted_store();
    store.config.profiles.push(sample_work_profile(
        "work",
        "alice@corp.com",
        "id_ed25519_work",
        "github-work",
    ));

    let mk = |ep_id: &str, ts: &str, ok: bool| SshTestResult {
        endpoint_id: ep_id.to_string(),
        profile_id: "work".to_string(),
        target_host: "github-work".to_string(),
        success: ok,
        authenticated_user: ok.then(|| "alice".to_string()),
        exit_code: Some(if ok { 0 } else { 255 }),
        latency_ms: 42,
        summary: if ok { "ok" } else { "fail" }.to_string(),
        raw_output: String::new(),
        tested_at: ts.to_string(),
        command: "ssh -T github-work".to_string(),
        verbose: false,
    };

    // 1. Initial test recorded
    let s1 = merge_endpoint_test_results(&store, &[mk("ep-work", "2026-12-24T10:00:05Z", true)])
        .expect("initial result should be stored");
    assert!(s1.last_tests.get("ep-work").unwrap().success);

    // 2. Older out-of-order test must NOT clobber newer result
    assert!(merge_endpoint_test_results(&s1, &[mk("ep-work", "2026-12-24T10:00:01Z", false)]).is_none());

    // 3. Deleted/unknown endpoint must NOT be inserted
    assert!(
        merge_endpoint_test_results(&s1, &[mk("ep-deleted", "2026-12-24T10:00:10Z", true)])
            .is_none()
    );

    // 4. Newer valid result replaces previous result while ignoring deleted endpoint in same batch
    let s2 = merge_endpoint_test_results(
        &s1,
        &[
            mk("ep-deleted", "2026-12-24T10:00:15Z", true),
            mk("ep-work", "2026-12-24T10:00:10Z", false),
        ],
    )
    .expect("newer valid result should update store");
    assert!(!s2.last_tests.get("ep-work").unwrap().success);
    assert!(!s2.last_tests.contains_key("ep-deleted"));
}

#[test]
fn guard_reset_known_host_blocks_read_only_mode() {
    assert!(guard_reset_known_host(false).is_ok());
    let err = guard_reset_known_host(true).unwrap_err();
    assert_eq!(err.code(), "READ_ONLY_MODE");
}
