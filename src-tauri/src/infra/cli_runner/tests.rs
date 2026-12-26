#[cfg(unix)]
use super::keys::has_distinct_unix_target;
#[cfg(unix)]
use super::keys::probe_key_has_passphrase;
use super::ssh_probe::{classify_ssh_test_output, format_known_host_target};
use super::terminals::format_windows_cmd_k_raw_arg;
use super::*;
use std::process::Stdio;
#[cfg(unix)]
use crate::infra::perm_fixer::fix_key_permission;
use crate::models::{GenerateKeyRequest, ImportKeyRequest, KeyAlgorithm, KeyPurpose, ManagedConfig};

#[test]
fn parses_git_versions() {
    assert_eq!(
        parse_git_version("git version 2.39.5 (Apple Git-154)"),
        Some(("2.39.5".to_string(), true))
    );
    assert_eq!(
        parse_git_version("git version 2.35.1"),
        Some(("2.35.1".to_string(), false))
    );
    assert_eq!(
        parse_git_version("git version 2.47.0.windows.1"),
        Some(("2.47.0".to_string(), true))
    );
}

#[test]
fn classifies_ssh_banners() {
    let (ok, user, _) = classify_ssh_test_output(
        "Hi alice! You've successfully authenticated, but GitHub does not provide shell access.",
        Some(1),
    );
    assert!(ok);
    assert_eq!(user.as_deref(), Some("alice"));

    let (ok2, user2, _) = classify_ssh_test_output("Welcome to GitLab, @bob!", Some(0));
    assert!(ok2);
    assert_eq!(user2.as_deref(), Some("bob"));

    let (ok3, _, _) =
        classify_ssh_test_output("git@github.com: Permission denied (publickey).", Some(255));
    assert!(!ok3);

    // Verbose -Tv GitLab output with `@openssh.com` cipher lines must still extract `@bob`
    let verbose_gitlab = "\
OpenSSH_9.7p1, LibreSSL 3.3.6
debug1: kex: algorithm: sntrup761x25519-sha512@openssh.com
debug1: kex: host key algorithm: ssh-ed25519
debug1: kex: server->client cipher: chacha20-poly1305@openssh.com MAC: <implicit>
Welcome to GitLab, @bob!
debug1: Exit status 0";
    let (ok_gl, user_gl, _) = classify_ssh_test_output(verbose_gitlab, Some(0));
    assert!(ok_gl);
    assert_eq!(user_gl.as_deref(), Some("bob"));

    // Bad permissions must take precedence over subsequent Permission denied (publickey)
    let bad_perm_out = "\
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
@         WARNING: UNPROTECTED PRIVATE KEY FILE!          @
@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@@
Permissions 0644 for '/Users/alice/.ssh/id_ed25519' are too open.
Load key \"/Users/alice/.ssh/id_ed25519\": bad permissions
git@github.com: Permission denied (publickey).";
    let (ok_bp, _, msg_bp) = classify_ssh_test_output(bad_perm_out, Some(255));
    assert!(!ok_bp);
    assert!(
        msg_bp.to_lowercase().contains("permissions"),
        "expected bad permissions classification, got: {msg_bp}"
    );

    // Verbose -Tv GitHub output with "hi " in debug lines must still extract the greeting line
    let verbose_gh = "\
debug1: identity file /tmp/hi test!/.ssh/id_ed25519 type 3
Hi octocat! You've successfully authenticated, but GitHub does not provide shell access.";
    let (ok_gh, user_gh, _) = classify_ssh_test_output(verbose_gh, Some(1));
    assert!(ok_gh);
    assert_eq!(user_gh.as_deref(), Some("octocat"));

    // Bitbucket username with dot must not be truncated at first '.'
    let bb_out = "authenticated via ssh key.\n\nlogged in as alice.smith.\n";
    let (ok_bb, user_bb, _) = classify_ssh_test_output(bb_out, Some(0));
    assert!(ok_bb);
    assert_eq!(user_bb.as_deref(), Some("alice.smith"));
}

#[test]
fn locate_executable_resolves_pure_rust_path_and_rejects_options() {
    assert!(locate_executable("").is_none());
    assert!(locate_executable("-v").is_none());
    assert!(locate_executable("git\nevil").is_none());
    if std_cmd("git").arg("--version").output().is_ok() {
        assert!(locate_executable("git").is_some());
    }
}

#[test]
fn delete_key_blocks_unmanaged_ssh_config_host_and_ignores_external_dir_basename() {
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    fs::write(ctx.ssh_dir.join("id_ed25519_prod"), "fake").unwrap();
    fs::write(ctx.ssh_dir.join("id_ed25519_prod.pub"), "ssh-ed25519 AAAA").unwrap();
    fs::write(
        &ctx.ssh_config_path,
        "Host prod-bastion\n    HostName 10.0.0.5\n    User root\n    IdentityFile ~/.ssh/id_ed25519_prod\n",
    )
    .unwrap();

    let cfg = ManagedConfig::default();
    let err = delete_ssh_key_to_trash(&ctx, &cfg, "id_ed25519_prod", "id_ed25519_prod")
        .unwrap_err();
    assert_eq!(err.code(), "KEY_IN_USE");
    assert!(err.to_string().contains("prod-bastion"));

    // Key referenced outside ~/.ssh/ with same basename must NOT falsely block ~/.ssh/id_ed25519_other
    fs::write(
        &ctx.ssh_config_path,
        "Host ext-other\n    HostName 10.0.0.6\n    IdentityFile /opt/corp/keys/id_ed25519_other\n",
    )
    .unwrap();
    let ext_refs = build_external_key_references(&ctx.ssh_config_path, &ctx.home_dir, &ctx.ssh_dir);
    assert!(!ext_refs.contains_key("id_ed25519_other"));
}

#[test]
fn generate_key_uses_askpass_and_rejects_newline_comment_and_dangling_symlink() {
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    fs::create_dir_all(&ctx.app_data_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    // Reject newline in comment
    let bad_comment = generate_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &GenerateKeyRequest {
            filename: "id_ed25519_badc".to_string(),
            algorithm: KeyAlgorithm::Ed25519,
            bits: None,
            comment: "alice@example.com\nevil".to_string(),
            passphrase: String::new(),
            add_to_agent: false,
            use_apple_keychain: false,
            purpose: None,
        },
    );
    assert!(bad_comment.is_err());

    // Reject newline in passphrase
    let bad_pass = generate_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &GenerateKeyRequest {
            filename: "id_ed25519_badp".to_string(),
            algorithm: KeyAlgorithm::Ed25519,
            bits: None,
            comment: "alice@example.com".to_string(),
            passphrase: "line1\nline2".to_string(),
            add_to_agent: false,
            use_apple_keychain: false,
            purpose: None,
        },
    );
    assert!(bad_pass.is_err());

    // Reject dangling symlink target
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            tmp.path().join("nonexistent_target"),
            ctx.ssh_dir.join("id_ed25519_dangling"),
        )
        .unwrap();
        let sym_res = generate_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &GenerateKeyRequest {
                filename: "id_ed25519_dangling".to_string(),
                algorithm: KeyAlgorithm::Ed25519,
                bits: None,
                comment: "a@b.c".to_string(),
                passphrase: String::new(),
                add_to_agent: false,
                use_apple_keychain: false,
                purpose: None,
            },
        );
        assert!(sym_res.is_err());
    }

    // Generate passphrase-protected key via SSH_ASKPASS (no -N on argv) and verify unlock works
    let pass = "p@ss!#'\"$word42";
    let meta = generate_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &GenerateKeyRequest {
            filename: "id_ed25519_askpass".to_string(),
            algorithm: KeyAlgorithm::Ed25519,
            bits: None,
            comment: "askpass@example.com".to_string(),
            passphrase: pass.to_string(),
            add_to_agent: false,
            use_apple_keychain: false,
            purpose: None,
        },
    )
    .unwrap();
    assert_eq!(meta.has_passphrase, Some(true));
    fs::remove_file(ctx.ssh_dir.join("id_ed25519_askpass.pub")).unwrap();
    let regen = regenerate_ssh_public_key(
        &ctx,
        &cfg,
        &tools,
        "id_ed25519_askpass",
        Some(pass),
        None,
    )
    .unwrap();
    assert!(regen.public_key_text.starts_with("ssh-ed25519 "));
}

#[cfg(unix)]
#[test]
fn scans_0644_legacy_encrypted_pem_key_without_hiding_it() {
    use std::os::unix::fs::PermissionsExt;
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    let pem = ctx.ssh_dir.join("aws_legacy.pem");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "rsa", "-b", "2048", "-m", "PEM", "-N", "s3cr3t!", "-f"])
        .arg(&pem)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    fs::remove_file(ctx.ssh_dir.join("aws_legacy.pem.pub")).unwrap();
    fs::set_permissions(&pem, fs::Permissions::from_mode(0o644)).unwrap();
    invalidate_passphrase_cache(&pem);

    let scanned = scan_ssh_keys(&ctx, &cfg, &tools).unwrap();
    let hit = scanned
        .iter()
        .find(|k| k.filename == "aws_legacy.pem")
        .expect("0644 encrypted legacy PEM key must remain visible in scan_ssh_keys");
    assert!(!hit.permission_ok);
}

#[test]
fn validates_safe_key_filenames_across_platforms() {
    assert_eq!(validate_safe_key_filename("id_ed25519_work").unwrap(), "id_ed25519_work");
    assert_eq!(validate_safe_key_filename("cloud-vps.pem").unwrap(), "cloud-vps.pem");
    for bad in [
        "",
        "has space",
        "a/b",
        "a\\b",
        "a..b",
        ".hidden",
        "trailing.",
        "key.pub",
        "key.PUB",
        "key\nname",
        "key\x07bell",
        "bad\"quote",
        "bad:colon",
        "bad*star",
        "bad?mark",
        "bad<lt",
        "bad>gt",
        "bad|pipe",
        "CON",
        "con.pem",
        "PRN",
        "aux.key",
        "NUL",
        "nul.pem",
        "COM1",
        "com9.key",
        "LPT1",
        "lpt9.pem",
        "config",
        "known_hosts",
    ] {
        assert!(
            validate_safe_key_filename(bad).is_err(),
            "expected filename {bad:?} to be rejected"
        );
    }
}

#[test]
fn formats_windows_cmd_k_raw_arg_with_outer_quotes() {
    let raw = format_windows_cmd_k_raw_arg(
        r"C:\Program Files (x86)\Git\usr\bin\ssh.exe",
        "vps-tokyo",
    )
    .unwrap();
    assert_eq!(
        raw,
        "\"\"C:\\Program Files (x86)\\Git\\usr\\bin\\ssh.exe\" -- vps-tokyo\""
    );
    assert!(format_windows_cmd_k_raw_arg(r#"ssh.exe"&calc"#, "vps-tokyo").is_err());
}

#[test]
fn validates_safe_ssh_aliases() {
    assert_eq!(validate_safe_ssh_alias("vps-tokyo").unwrap(), "vps-tokyo");
    assert_eq!(validate_safe_ssh_alias("203.0.113.10").unwrap(), "203.0.113.10");
    assert!(validate_safe_ssh_alias("").is_err());
    assert!(validate_safe_ssh_alias("-oProxyCommand=id").is_err());
    assert!(validate_safe_ssh_alias("host;id").is_err());
    assert!(validate_safe_ssh_alias("host name").is_err());
}

#[test]
fn renames_ssh_key_pair_safely_and_rejects_collisions_and_symlinks() {
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    fs::write(ctx.ssh_dir.join("id_ed25519_amit"), "fake-priv").unwrap();
    fs::write(ctx.ssh_dir.join("id_ed25519_amit.pub"), "ssh-ed25519 AAAA").unwrap();

    // Standard rename moves both private and .pub
    rename_ssh_key_files(&ctx, "id_ed25519_amit", "id_ed25519_dmit").unwrap();
    assert!(!ctx.ssh_dir.join("id_ed25519_amit").exists());
    assert!(!ctx.ssh_dir.join("id_ed25519_amit.pub").exists());
    assert!(ctx.ssh_dir.join("id_ed25519_dmit").is_file());
    assert!(ctx.ssh_dir.join("id_ed25519_dmit.pub").is_file());

    // Case-only rename works on case-insensitive macOS/Windows too
    rename_ssh_key_files(&ctx, "id_ed25519_dmit", "id_ed25519_DMIT").unwrap();
    assert!(ctx.ssh_dir.join("id_ed25519_DMIT").is_file());
    assert!(ctx.ssh_dir.join("id_ed25519_DMIT.pub").is_file());

    // Collision rejected
    fs::write(ctx.ssh_dir.join("id_ed25519_other"), "other").unwrap();
    assert!(rename_ssh_key_files(&ctx, "id_ed25519_DMIT", "id_ed25519_other").is_err());

    // Symlink rejected
    #[cfg(unix)]
    {
        let target = tmp.path().join("outside");
        fs::write(&target, "outside").unwrap();
        std::os::unix::fs::symlink(&target, ctx.ssh_dir.join("id_ed25519_link")).unwrap();
        assert!(rename_ssh_key_files(&ctx, "id_ed25519_link", "id_ed25519_new").is_err());
    }

    // Case-only distinct-file collision guard
    #[cfg(unix)]
    {
        let file_a = ctx.ssh_dir.join("guard_a");
        let file_b = ctx.ssh_dir.join("guard_b");
        fs::write(&file_a, "alpha").unwrap();
        fs::write(&file_b, "beta").unwrap();
        let meta_a = fs::symlink_metadata(&file_a).unwrap();
        // Same inode -> not a distinct collision
        assert!(!has_distinct_unix_target(Some(&meta_a), &file_a));
        // Distinct inode -> collision!
        assert!(has_distinct_unix_target(Some(&meta_a), &file_b));
        // Missing source but existing target -> collision!
        assert!(has_distinct_unix_target(None, &file_b));
        // Missing target -> no collision
        assert!(!has_distinct_unix_target(
            Some(&meta_a),
            &ctx.ssh_dir.join("guard_missing")
        ));

        // On case-sensitive filesystems, also verify end-to-end rename rejects distinct case peer
        let lower_p = ctx.ssh_dir.join("id_ed25519_cs_test");
        let upper_p = ctx.ssh_dir.join("id_ed25519_CS_TEST");
        fs::write(&lower_p, "lower-key").unwrap();
        if fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&upper_p)
            .is_ok()
        {
            fs::write(&upper_p, "upper-key").unwrap();
            assert!(
                rename_ssh_key_files(&ctx, "id_ed25519_cs_test", "id_ed25519_CS_TEST").is_err()
            );
            assert_eq!(fs::read_to_string(&lower_p).unwrap(), "lower-key");
            assert_eq!(fs::read_to_string(&upper_p).unwrap(), "upper-key");
        }
    }
}

#[cfg(unix)]
#[test]
fn open_644_unencrypted_key_is_not_misclassified_as_passphrase_and_recovers_after_fix() {
    use std::os::unix::fs::PermissionsExt;

    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    let key_path = ctx.ssh_dir.join("id_ed25519_open644");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", "perm@example.com", "-f"])
        .arg(&key_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    fs::remove_file(ctx.ssh_dir.join("id_ed25519_open644.pub")).unwrap();
    fs::set_permissions(&key_path, fs::Permissions::from_mode(0o644)).unwrap();
    invalidate_passphrase_cache(&key_path);

    // Must NOT misclassify 0644 unencrypted key as passphrase-protected
    assert_eq!(probe_key_has_passphrase("ssh-keygen", &key_path), None);
    let scanned_before = scan_ssh_keys(&ctx, &cfg, &tools).unwrap();
    let meta_before = scanned_before
        .iter()
        .find(|k| k.filename == "id_ed25519_open644")
        .expect("expected 0644 key to be scanned");
    assert!(!meta_before.permission_ok);
    assert_eq!(meta_before.has_passphrase, None);

    // regenerate_ssh_public_key must return COMMAND_FAILED (bad permissions), NOT PASSPHRASE_REQUIRED
    let err = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_open644", None, None)
        .unwrap_err();
    assert_eq!(err.code(), "COMMAND_FAILED");

    // After fixing permissions, passphrase probe returns Some(false) and regeneration succeeds
    fix_key_permission(&ctx.ssh_dir, &key_path).unwrap();
    invalidate_passphrase_cache(&key_path);
    assert_eq!(probe_key_has_passphrase("ssh-keygen", &key_path), Some(false));
    let regenerated =
        regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_open644", None, None)
            .unwrap();
    assert!(!regenerated.already_existed);
    let meta_after = regenerated
        .keys
        .iter()
        .find(|k| k.filename == "id_ed25519_open644")
        .expect("expected fixed key in scan");
    assert!(meta_after.permission_ok);
    assert_eq!(meta_after.has_passphrase, Some(false));
}

#[test]
fn scans_uppercase_pub_suffix_and_coalesces_case_variants() {
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    let key_path = ctx.ssh_dir.join("id_ed25519_casepub");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", "pub@example.com", "-f"])
        .arg(&key_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    let pub_orig = ctx.ssh_dir.join("id_ed25519_casepub.pub");
    let pub_upper = ctx.ssh_dir.join("id_ed25519_casepub.PUB");
    let tmp_pub = ctx.ssh_dir.join(".tmp_upper_pub");
    fs::rename(&pub_orig, &tmp_pub).unwrap();
    fs::rename(&tmp_pub, &pub_upper).unwrap();

    let scanned = scan_ssh_keys(&ctx, &cfg, &tools).unwrap();
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].filename, "id_ed25519_casepub");
    assert!(scanned[0].has_private_key);
    assert!(scanned[0].public_key_text.is_some());
}

#[test]
fn regenerates_missing_pub_key_without_overwriting_existing_and_handles_passphrase() {
    // Skip only if ssh-keygen binary is absent in the test environment
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    // 1. Unencrypted key: delete .pub, verify read returns None, then regenerate and verify comment + key match
    let plain_path = ctx.ssh_dir.join("id_ed25519_plain");
    let status = std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", "alice@example.com", "-f"])
        .arg(&plain_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
    let orig_plain_pub = fs::read_to_string(ctx.ssh_dir.join("id_ed25519_plain.pub"))
        .unwrap()
        .trim()
        .to_string();

    fs::remove_file(ctx.ssh_dir.join("id_ed25519_plain.pub")).unwrap();
    assert_eq!(read_ssh_public_key(&ctx, "id_ed25519_plain").unwrap(), None);

    let restored = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_plain", None, None)
        .unwrap();
    assert!(!restored.already_existed);
    assert_eq!(restored.public_key_text, orig_plain_pub);
    assert_eq!(
        read_ssh_public_key(&ctx, "id_ed25519_plain").unwrap().as_deref(),
        Some(orig_plain_pub.as_str())
    );

    // 2. Existing .pub must NOT be overwritten even if custom comment was manually edited
    let custom_existing = format!(
        "{} custom-manual-note",
        orig_plain_pub.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
    );
    fs::write(
        ctx.ssh_dir.join("id_ed25519_plain.pub"),
        format!("{custom_existing}\n"),
    )
    .unwrap();
    let skipped = regenerate_ssh_public_key(
        &ctx,
        &cfg,
        &tools,
        "id_ed25519_plain",
        None,
        Some("should-not-overwrite"),
    )
    .unwrap();
    assert!(skipped.already_existed);
    assert_eq!(skipped.public_key_text, custom_existing);

    // 3. Encrypted key with passphrase: empty pass -> PassphraseRequired, wrong pass -> Err, right pass -> exact match
    let enc_path = ctx.ssh_dir.join("id_ed25519_enc");
    let enc_pass = "t3st-p@ss!#'\"$word";
    let status_enc = std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", enc_pass, "-C", "vault@example.com", "-f"])
        .arg(&enc_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(status_enc.success());
    let orig_enc_pub = fs::read_to_string(ctx.ssh_dir.join("id_ed25519_enc.pub"))
        .unwrap()
        .trim()
        .to_string();
    fs::remove_file(ctx.ssh_dir.join("id_ed25519_enc.pub")).unwrap();

    let err_missing = regenerate_ssh_public_key(&ctx, &cfg, &tools, "id_ed25519_enc", None, None)
        .unwrap_err();
    assert_eq!(err_missing.code(), "PASSPHRASE_REQUIRED");

    let err_wrong = regenerate_ssh_public_key(
        &ctx,
        &cfg,
        &tools,
        "id_ed25519_enc",
        Some("wrong-passphrase"),
        None,
    )
    .unwrap_err();
    assert_eq!(err_wrong.code(), "VALIDATION_ERROR");

    let restored_enc = regenerate_ssh_public_key(
        &ctx,
        &cfg,
        &tools,
        "id_ed25519_enc",
        Some(enc_pass),
        None,
    )
    .unwrap();
    assert!(!restored_enc.already_existed);
    let orig_enc_key_only = orig_enc_pub
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        restored_enc.public_key_text == orig_enc_pub
            || restored_enc.public_key_text == orig_enc_key_only
    );

    // Passing an explicit comment appends it to the restored .pub cleanly
    fs::remove_file(ctx.ssh_dir.join("id_ed25519_enc.pub")).unwrap();
    let restored_enc_comment = regenerate_ssh_public_key(
        &ctx,
        &cfg,
        &tools,
        "id_ed25519_enc",
        Some(enc_pass),
        Some("vault@example.com"),
    )
    .unwrap();
    assert!(!restored_enc_comment.already_existed);
    assert_eq!(restored_enc_comment.public_key_text, orig_enc_pub);
}

#[test]
fn imports_external_private_key_and_rejects_invalid_formats() {
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    let ext_dir = tmp.path().join("downloads");
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    fs::create_dir_all(&ext_dir).unwrap();
    let cfg = ManagedConfig::default();
    let tools = ToolPaths::default();

    // 1. External .pem key with real-world 0644 download permissions & no sibling .pub
    //    -> copies to 0600 temp file BEFORE validation, imports cleanly, and auto-generates .pub
    let pem_src = ext_dir.join("cloud-vps.pem");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", "vps@example.com", "-f"])
        .arg(&pem_src)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    let orig_pem_pub = fs::read_to_string(ext_dir.join("cloud-vps.pem.pub"))
        .unwrap()
        .trim()
        .to_string();
    fs::remove_file(ext_dir.join("cloud-vps.pem.pub")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pem_src, fs::Permissions::from_mode(0o644)).unwrap();
    }

    let imported = import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: pem_src.to_string_lossy().to_string(),
            filename: "id_ed25519_vps".to_string(),
            purpose: Some(KeyPurpose::SshHost),
            passphrase: None,
            draft_config: None,
        },
    )
    .unwrap();
    assert!(!imported.copied_sibling_pub);
    assert!(imported.generated_pub);
    assert!(!imported.needs_passphrase_for_pub);
    assert!(imported.key.has_private_key);
    assert!(imported.key.permission_ok);
    assert_eq!(imported.key.public_key_text.as_deref(), Some(orig_pem_pub.as_str()));
    assert!(pem_src.is_file(), "source file must remain untouched");

    // 2. Collision rejected
    assert!(import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: pem_src.to_string_lossy().to_string(),
            filename: "id_ed25519_vps".to_string(),
            purpose: None,
            passphrase: None,
            draft_config: None,
        },
    )
    .is_err());

    // 3. External key pair WITH sibling .pub -> copies sibling .pub verbatim
    let pair_src = ext_dir.join("id_ed25519_pair");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "", "-C", "pair@example.com", "-f"])
        .arg(&pair_src)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    let imported_pair = import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: pair_src.to_string_lossy().to_string(),
            filename: "id_ed25519_imported_pair".to_string(),
            purpose: Some(KeyPurpose::Git),
            passphrase: None,
            draft_config: None,
        },
    )
    .unwrap();
    assert!(imported_pair.copied_sibling_pub);
    assert!(!imported_pair.generated_pub);

    // 4. Encrypted key without sibling .pub: wrong supplied passphrase fails & cleans up target_priv,
    //    while empty passphrase imports cleanly and flags needs_passphrase_for_pub
    let enc_src = ext_dir.join("vault.key");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "ed25519", "-N", "s3cr3t!", "-C", "", "-f"])
        .arg(&enc_src)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    fs::remove_file(ext_dir.join("vault.key.pub")).unwrap();
    let wrong_pass_err = import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: enc_src.to_string_lossy().to_string(),
            filename: "id_ed25519_wrongpass".to_string(),
            purpose: None,
            passphrase: Some("incorrect-pass".to_string()),
            draft_config: None,
        },
    )
    .unwrap_err();
    assert_eq!(wrong_pass_err.code(), "VALIDATION_ERROR");
    assert!(
        !ctx.ssh_dir.join("id_ed25519_wrongpass").exists(),
        "wrong passphrase import must clean up target private key"
    );

    let imported_enc = import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: enc_src.to_string_lossy().to_string(),
            filename: "id_ed25519_vault".to_string(),
            purpose: None,
            passphrase: None,
            draft_config: None,
        },
    )
    .unwrap();
    assert!(imported_enc.needs_passphrase_for_pub);
    assert!(imported_enc.key.has_private_key);
    assert!(imported_enc.key.public_key_text.is_none());

    // 4b. Encrypted legacy PEM key with 0644 permissions, custom filename, and no purpose
    //     must import cleanly and remain visible in scan_ssh_keys
    let enc_pem_src = ext_dir.join("legacy-rsa.pem");
    assert!(std_cmd("ssh-keygen")
        .args(["-t", "rsa", "-b", "2048", "-m", "PEM", "-N", "p3m-s3cr3t!", "-f"])
        .arg(&enc_pem_src)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .success());
    fs::remove_file(ext_dir.join("legacy-rsa.pem.pub")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&enc_pem_src, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let imported_enc_pem = import_ssh_key(
        &ctx,
        &cfg,
        &tools,
        &ImportKeyRequest {
            source_path: enc_pem_src.to_string_lossy().to_string(),
            filename: "prod_bastion".to_string(),
            purpose: None,
            passphrase: None,
            draft_config: None,
        },
    )
    .unwrap();
    assert!(imported_enc_pem.needs_passphrase_for_pub);
    assert_eq!(imported_enc_pem.key.filename, "prod_bastion");
    assert_eq!(imported_enc_pem.key.has_passphrase, Some(true));

    // 5. Reject .ppk, .pub, .zip, and non-key text files
    let fake_ppk = ext_dir.join("legacy.ppk");
    let fake_txt = ext_dir.join("notes.pem");
    let fake_pub = ext_dir.join("id_ed25519_pair.pub");
    fs::write(&fake_ppk, "PuTTY-User-Key-File-3: ssh-ed25519\n").unwrap();
    fs::write(&fake_txt, "not a key file at all").unwrap();
    for bad in [&fake_ppk, &fake_txt, &fake_pub] {
        assert!(import_ssh_key(
            &ctx,
            &cfg,
            &tools,
            &ImportKeyRequest {
                source_path: bad.to_string_lossy().to_string(),
                filename: "id_ed25519_bad".to_string(),
                purpose: None,
                passphrase: None,
                draft_config: None,
            },
        )
        .is_err());
    }
}

#[test]
fn resolves_ssh_host_from_isolated_config_with_ssh_minus_g() {
    if std_cmd("ssh").arg("-V").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let cfg_path = tmp.path().join("ssh_config");
    let key_path = tmp.path().join("id_ed25519_demo");
    fs::write(&key_path, "placeholder").unwrap();
    fs::write(
        &cfg_path,
        format!(
            "Host gh-isolated\n    HostName github.com\n    Port 2222\n    User git\n    IdentityFile \"{}\"\n    IdentitiesOnly yes\n",
            key_path.to_string_lossy()
        ),
    )
    .unwrap();

    let resolved = resolve_ssh_host(&ToolPaths::default(), "gh-isolated", Some(&cfg_path))
        .expect("ssh -G should resolve synthetic host");
    assert_eq!(resolved.input_host, "gh-isolated");
    assert_eq!(resolved.hostname.as_deref(), Some("github.com"));
    assert_eq!(resolved.port, Some(2222));
    assert_eq!(resolved.user.as_deref(), Some("git"));
    assert!(resolved.identities_only);
    assert!(resolved
        .identity_files
        .iter()
        .any(|f| f.ends_with("id_ed25519_demo")));

    // Option-like alias must be rejected before running ssh
    assert!(
        resolve_ssh_host(&ToolPaths::default(), "-oProxyCommand=evil", Some(&cfg_path)).is_none()
    );
}

#[test]
fn rejects_invalid_inputs_in_ssh_connectivity_and_probe() {
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let key = ctx.ssh_dir.join("id_ed25519_p");
    fs::write(&key, "placeholder").unwrap();

    let bad_conn = tauri::async_runtime::block_on(test_ssh_host_connectivity(
        &ToolPaths::default(),
        "h1".to_string(),
        "-oProxyCommand=evil".to_string(),
        None,
        false,
        false,
    ));
    assert!(!bad_conn.success);
    assert!(bad_conn.summary.contains("Invalid SSH host alias"));

    let bad_host = tauri::async_runtime::block_on(probe_ssh_identity(
        &ctx,
        &ToolPaths::default(),
        "-badhost",
        22,
        "git",
        "~/.ssh/id_ed25519_p",
        None,
        None,
        true,
        false,
    ));
    assert!(bad_host.is_err());

    let bad_pj = tauri::async_runtime::block_on(probe_ssh_identity(
        &ctx,
        &ToolPaths::default(),
        "github.com",
        22,
        "git",
        "~/.ssh/id_ed25519_p",
        Some("bastion\nevil"),
        None,
        true,
        false,
    ));
    assert!(bad_pj.is_err());

    let missing_key = tauri::async_runtime::block_on(probe_ssh_identity(
        &ctx,
        &ToolPaths::default(),
        "github.com",
        22,
        "git",
        "~/.ssh/does_not_exist",
        None,
        None,
        true,
        false,
    ));
    assert_eq!(missing_key.unwrap_err().code(), "NOT_FOUND");
}

#[test]
fn detects_installed_terminals_safely() {
    let tmp = tempfile::TempDir::new().unwrap();
    let list = detect_installed_terminals(tmp.path());
    for term in list {
        assert!(!term.id.trim().is_empty());
        assert!(!term.name.trim().is_empty());
    }
}

#[test]
fn formats_and_validates_known_host_targets() {
    assert_eq!(
        format_known_host_target("69.63.222.0", Some(22)).unwrap(),
        "69.63.222.0"
    );
    assert_eq!(
        format_known_host_target("69.63.222.0", None).unwrap(),
        "69.63.222.0"
    );
    assert_eq!(
        format_known_host_target("69.63.222.0", Some(2222)).unwrap(),
        "[69.63.222.0]:2222"
    );
    assert_eq!(
        format_known_host_target("[69.63.222.0]:2222", Some(2222)).unwrap(),
        "[69.63.222.0]:2222"
    );
    assert_eq!(
        format_known_host_target("2001:db8::1", Some(2222)).unwrap(),
        "[2001:db8::1]:2222"
    );
    assert_eq!(
        format_known_host_target("[2001:db8::1]", Some(22)).unwrap(),
        "2001:db8::1"
    );

    for bad in [
        "",
        "-oProxyCommand=id",
        "host name",
        "host;id",
        "*.example.com",
        "a,b",
        "[69.63.222.0]:0",
        "[69.63.222.0]:abc",
        "[unclosed",
    ] {
        assert!(
            format_known_host_target(bad, Some(22)).is_err(),
            "expected {bad:?} to be rejected"
        );
    }
}

#[test]
fn removes_stale_known_host_entries_safely_and_rejects_symlinks() {
    if std_cmd("ssh-keygen").arg("-?").output().is_err() {
        return;
    }
    let tmp = tempfile::TempDir::new().unwrap();
    let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
    fs::create_dir_all(&ctx.ssh_dir).unwrap();
    let tools = ToolPaths::default();

    // Missing known_hosts returns empty Ok cleanly
    let empty =
        remove_known_host_entries(&ctx, &tools, "69.63.222.0", Some(22), Some("Dmit"), None)
            .unwrap();
    assert!(empty.is_empty());

    let kh = ctx.ssh_dir.join("known_hosts");
    let fake_key = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockKeyDataForKnownHostsTest12345678901234";
    fs::write(
        &kh,
        format!(
            "69.63.222.0 {fake_key}\n\
             [69.63.222.0]:2222 {fake_key}\n\
             keep.example.com {fake_key}\n"
        ),
    )
    .unwrap();

    // Reset port-22 entry: removes 69.63.222.0 ONLY, keeps [69.63.222.0]:2222 and keep.example.com
    let removed_22 =
        remove_known_host_entries(&ctx, &tools, "69.63.222.0", Some(22), Some("Dmit"), None)
            .unwrap();
    assert_eq!(removed_22, vec!["69.63.222.0".to_string()]);
    let after_22 = fs::read_to_string(&kh).unwrap();
    assert!(!after_22.lines().any(|l| l.starts_with("69.63.222.0 ")));
    assert!(after_22.contains("[69.63.222.0]:2222 "));
    assert!(after_22.contains("keep.example.com "));

    // Reset custom port 2222 entry: removes [69.63.222.0]:2222, keeps keep.example.com
    let removed_2222 = remove_known_host_entries(
        &ctx,
        &tools,
        "69.63.222.0",
        Some(2222),
        None,
        Some("[69.63.222.0]:2222"),
    )
    .unwrap();
    assert_eq!(removed_2222, vec!["[69.63.222.0]:2222".to_string()]);
    let after_2222 = fs::read_to_string(&kh).unwrap();
    assert!(!after_2222.contains("[69.63.222.0]:2222 "));
    assert!(after_2222.contains("keep.example.com "));

    // Reject symlinked known_hosts on Unix
    #[cfg(unix)]
    {
        let target = tmp.path().join("outside_known_hosts");
        fs::write(&target, format!("1.2.3.4 {fake_key}\n")).unwrap();
        fs::remove_file(&kh).unwrap();
        std::os::unix::fs::symlink(&target, &kh).unwrap();
        let err = remove_known_host_entries(&ctx, &tools, "1.2.3.4", Some(22), None, None)
            .unwrap_err();
        assert_eq!(err.code(), "VALIDATION_ERROR");
        assert!(fs::read_to_string(&target).unwrap().contains("1.2.3.4"));
    }
}
