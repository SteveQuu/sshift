use chrono::Utc;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};
use uuid::Uuid;

use crate::core::diff::{build_file_diff, sha256_str};
use crate::core::generator::{contains_private_key_header, read_optional_utf8, PathContext};
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::atomic_write;
use crate::infra::perm_fixer::fix_ssh_dir_permission;
use crate::models::{
    FileDiff, ManagedConfig, SnapshotFileEntry, SnapshotMeta, SnapshotStorageInfo,
};

const MAX_SNAPSHOTS: usize = 50;

fn normalize_lexical(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::ParentDir => return None,
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn dir_matches_strict(candidate_dir: &Path, allowed_dir: &Path) -> bool {
    let Some(norm_cand) = normalize_lexical(candidate_dir) else {
        return false;
    };
    let Some(norm_allowed) = normalize_lexical(allowed_dir) else {
        return false;
    };
    if let Ok(meta) = fs::symlink_metadata(&norm_cand) {
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return false;
        }
    }
    if let Ok(meta) = fs::symlink_metadata(&norm_allowed) {
        if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
            return false;
        }
    }
    match (fs::canonicalize(&norm_cand), fs::canonicalize(&norm_allowed)) {
        (Ok(c1), Ok(c2)) => c1 == c2,
        _ => norm_cand == norm_allowed,
    }
}

fn exact_file_matches_strict(norm_target: &Path, allowed_file: &Path) -> bool {
    let Some(norm_allowed) = normalize_lexical(allowed_file) else {
        return false;
    };
    let (Some(tp), Some(tf), Some(ap), Some(af)) = (
        norm_target.parent(),
        norm_target.file_name(),
        norm_allowed.parent(),
        norm_allowed.file_name(),
    ) else {
        return false;
    };
    let name_eq = if cfg!(any(target_os = "macos", target_os = "windows")) {
        tf.to_string_lossy().eq_ignore_ascii_case(&af.to_string_lossy())
    } else {
        tf == af
    };
    name_eq && dir_matches_strict(tp, ap)
}

/// Safety guardrail: ONLY allow snapshotting/restoring `~/.ssh/config`, `~/.gitconfig`, or direct
/// non-symlink child files inside `~/.gitconfig.d/`. Never follows symlinks or permits `..`.
pub(crate) fn is_allowed_snapshot_path(paths: &PathContext, target: &Path) -> bool {
    let Some(norm_target) = normalize_lexical(target) else {
        return false;
    };
    if let Ok(meta) = fs::symlink_metadata(&norm_target) {
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return false;
        }
    }
    if exact_file_matches_strict(&norm_target, &paths.ssh_config_path)
        || exact_file_matches_strict(&norm_target, &paths.gitconfig_path)
    {
        return true;
    }
    if let (Some(parent), Some(fname)) = (norm_target.parent(), norm_target.file_name()) {
        let mut comps = Path::new(fname).components();
        let single_normal = matches!(
            (comps.next(), comps.next()),
            (Some(Component::Normal(_)), None)
        );
        return single_normal && dir_matches_strict(parent, &paths.gitconfig_d_dir);
    }
    false
}

pub(crate) fn is_valid_snapshot_relative_name(name: &str) -> bool {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
        || name == "manifest.json"
        || name == "store_config.json"
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    )
}

fn validate_snapshot_entry(paths: &PathContext, entry: &SnapshotFileEntry) -> AppResult<PathBuf> {
    if !is_valid_snapshot_relative_name(&entry.relative_name) {
        return Err(AppError::Validation(format!(
            "Snapshot contains invalid entry filename: {}",
            entry.relative_name
        )));
    }
    let target = PathBuf::from(&entry.original_path);
    if !is_allowed_snapshot_path(paths, &target) {
        return Err(AppError::Validation(format!(
            "Snapshot contains disallowed path: {}",
            target.display()
        )));
    }
    Ok(target)
}

pub(crate) fn read_snapshot_blob(snap_dir: &Path, relative_name: &str) -> AppResult<String> {
    let blob_path = snap_dir.join(relative_name);
    let meta = fs::symlink_metadata(&blob_path)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(AppError::Validation(format!(
            "Snapshot artifact is not a regular file: {relative_name}"
        )));
    }
    let content = fs::read_to_string(&blob_path)?;
    if contains_private_key_header(&content) {
        return Err(AppError::Validation(format!(
            "Refusing to read snapshot entry containing a private key header: {relative_name}"
        )));
    }
    Ok(content)
}

fn safe_relative_name(paths: &PathContext, target: &Path) -> String {
    if target == paths.ssh_config_path {
        "ssh_config".to_string()
    } else if target == paths.gitconfig_path {
        "gitconfig".to_string()
    } else if let Ok(rel) = target.strip_prefix(&paths.gitconfig_d_dir) {
        let name = rel.to_string_lossy().replace(['/', '\\'], "_");
        format!("gitconfig_d__{name}")
    } else {
        target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }
}

pub fn create_snapshot(
    paths: &PathContext,
    target_files: &[PathBuf],
    reason: &str,
) -> AppResult<SnapshotMeta> {
    create_snapshot_inner(paths, target_files, None, reason, true)
}

/// Create a snapshot while verifying that every path in `verified_contents` still matches
/// its previously checked on-disk contents (closing the `verify_hashes` -> `create_snapshot` TOCTOU window).
pub fn create_snapshot_with_verified_contents(
    paths: &PathContext,
    target_files: &[PathBuf],
    verified_contents: &HashMap<PathBuf, Option<String>>,
    reason: &str,
) -> AppResult<SnapshotMeta> {
    create_snapshot_inner(paths, target_files, Some(verified_contents), reason, true)
}

fn create_snapshot_inner(
    paths: &PathContext,
    target_files: &[PathBuf],
    verified_contents: Option<&HashMap<PathBuf, Option<String>>>,
    reason: &str,
    should_prune: bool,
) -> AppResult<SnapshotMeta> {
    let snaps_dir = paths.snapshots_dir();
    fix_ssh_dir_permission(&snaps_dir)?;

    let now = Utc::now();
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let id = format!("{}-{short_id}", now.format("%Y%m%dT%H%M%SZ"));
    let snap_dir = snaps_dir.join(&id);
    fs::create_dir_all(&snap_dir)?;

    let build_res = (|| -> AppResult<SnapshotMeta> {
        let mut entries = Vec::new();
        for target in target_files {
            if !is_allowed_snapshot_path(paths, target) {
                return Err(AppError::Validation(format!(
                    "Refusing to snapshot disallowed path (private keys are never backed up): {}",
                    target.display()
                )));
            }
            let rel = safe_relative_name(paths, target);
            let expected_opt = verified_contents.and_then(|m| m.get(target));
            match fs::symlink_metadata(target) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                        return Err(AppError::Validation(format!(
                            "Refusing to snapshot symlink or non-regular file: {}",
                            target.display()
                        )));
                    }
                    let content = fs::read_to_string(target)?;
                    if let Some(expected) = expected_opt {
                        if expected.as_deref() != Some(content.as_str()) {
                            return Err(AppError::ExternalModification(
                                target.to_string_lossy().to_string(),
                            ));
                        }
                    }
                    if contains_private_key_header(&content) {
                        return Err(AppError::Validation(format!(
                            "Refusing to snapshot file containing a private key header: {}",
                            target.display()
                        )));
                    }
                    let hash = sha256_str(&content);
                    atomic_write(&snap_dir.join(&rel), &content, true)?;
                    entries.push(SnapshotFileEntry {
                        relative_name: rel,
                        original_path: target.to_string_lossy().to_string(),
                        display_path: paths.display_path(target),
                        existed: true,
                        sha256: hash,
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    if let Some(expected) = expected_opt {
                        if expected.is_some() {
                            return Err(AppError::ExternalModification(
                                target.to_string_lossy().to_string(),
                            ));
                        }
                    }
                    entries.push(SnapshotFileEntry {
                        relative_name: rel,
                        original_path: target.to_string_lossy().to_string(),
                        display_path: paths.display_path(target),
                        existed: false,
                        sha256: String::new(),
                    });
                }
                Err(e) => return Err(e.into()),
            }
        }

        let meta = SnapshotMeta {
            id: id.clone(),
            created_at: now.to_rfc3339(),
            reason: reason.to_string(),
            files: entries,
        };
        let manifest_json = serde_json::to_string_pretty(&meta)?;
        atomic_write(&snap_dir.join("manifest.json"), &manifest_json, true)?;
        Ok(meta)
    })();

    let meta = match build_res {
        Ok(m) => m,
        Err(e) => {
            let _ = fs::remove_dir_all(&snap_dir);
            return Err(e);
        }
    };

    if should_prune {
        prune_old_snapshots_excluding(paths, MAX_SNAPSHOTS, &[meta.id.as_str()]);
    }
    Ok(meta)
}

pub fn prune_old_snapshots_excluding(paths: &PathContext, keep: usize, exclude_ids: &[&str]) {
    if let Ok(list) = list_snapshots(paths) {
        if list.len() <= keep {
            return;
        }
        let mut to_remove = list.len() - keep;
        for old in list.iter().rev() {
            if to_remove == 0 {
                break;
            }
            if exclude_ids.contains(&old.id.as_str()) {
                continue;
            }
            if let Ok(valid_id) = validate_snapshot_id(&old.id) {
                if fs::remove_dir_all(paths.snapshots_dir().join(valid_id)).is_ok() {
                    to_remove -= 1;
                }
            }
        }
    }
}

pub fn list_snapshots(paths: &PathContext) -> AppResult<Vec<SnapshotMeta>> {
    let dir = paths.snapshots_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let manifest_path = entry.path().join("manifest.json");
        if manifest_path.exists() {
            if let Ok(raw) = fs::read_to_string(&manifest_path) {
                if let Ok(meta) = serde_json::from_str::<SnapshotMeta>(&raw) {
                    items.push(meta);
                }
            }
        }
    }
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
    Ok(items)
}

pub fn load_snapshot_meta(paths: &PathContext, snapshot_id: &str) -> AppResult<SnapshotMeta> {
    let id = validate_snapshot_id(snapshot_id)?;
    let manifest_path = paths.snapshots_dir().join(id).join("manifest.json");
    let meta = match fs::symlink_metadata(&manifest_path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(AppError::NotFound(format!("Snapshot {id}")));
        }
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(AppError::Validation(format!(
            "Snapshot manifest is not a regular file: {id}"
        )));
    }
    let raw = fs::read_to_string(&manifest_path)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Preview Unified Diff for rolling back current disk files to a given snapshot,
/// including any orphaned managed snippets that will also be removed.
pub fn diff_snapshot_rollback_with_extra_removals(
    paths: &PathContext,
    snapshot_id: &str,
    extra_removals: &[PathBuf],
) -> AppResult<Vec<FileDiff>> {
    let id = validate_snapshot_id(snapshot_id)?;
    let meta = load_snapshot_meta(paths, id)?;
    let snap_dir = paths.snapshots_dir().join(id);
    let mut diffs = Vec::new();
    let mut seen_targets: HashSet<PathBuf> = HashSet::new();

    for entry in &meta.files {
        let target = validate_snapshot_entry(paths, entry)?;
        seen_targets.insert(target.clone());
        let current = read_optional_utf8(&target)?;
        let restored = if entry.existed {
            Some(read_snapshot_blob(&snap_dir, &entry.relative_name)?)
        } else {
            None
        };
        diffs.push(build_file_diff(
            &target,
            &entry.display_path,
            current.as_deref(),
            restored.as_deref(),
        ));
    }

    for extra in extra_removals {
        if seen_targets.contains(extra) || !is_allowed_snapshot_path(paths, extra) {
            continue;
        }
        if let Some(current) = read_optional_utf8(extra)? {
            diffs.push(build_file_diff(
                extra,
                &paths.display_path(extra),
                Some(&current),
                None,
            ));
        }
    }

    Ok(diffs)
}

/// Restore a snapshot directly without taking a new pre-rollback backup (used for best-effort
/// recovery when an in-progress apply fails midway).
pub fn restore_snapshot_without_backup(paths: &PathContext, snapshot_id: &str) -> AppResult<()> {
    let id = validate_snapshot_id(snapshot_id)?;
    let meta = load_snapshot_meta(paths, id)?;
    let snap_dir = paths.snapshots_dir().join(id);

    for entry in &meta.files {
        let _ = validate_snapshot_entry(paths, entry)?;
    }

    for entry in &meta.files {
        let target = PathBuf::from(&entry.original_path);
        let strict = normalize_lexical(&target)
            .is_some_and(|nt| exact_file_matches_strict(&nt, &paths.ssh_config_path));
        if entry.existed {
            let content = read_snapshot_blob(&snap_dir, &entry.relative_name)?;
            atomic_write(&target, &content, strict)?;
        } else if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target)?;
        }
    }
    Ok(())
}

/// Atomically restore a snapshot after first creating a safety backup of the current files.
#[cfg(test)]
pub fn rollback_snapshot(paths: &PathContext, snapshot_id: &str) -> AppResult<SnapshotMeta> {
    rollback_snapshot_with_extra_removals(paths, snapshot_id, &[])
}

/// Atomically restore a snapshot and remove `extra_removals` (orphaned managed snippets),
/// creating a pre-rollback safety backup *before* restoring and pruning only *after* restoration
/// succeeds (excluding both `snapshot_id` and the new backup ID so rolling back the oldest
/// retained snapshot never deletes it prematurely).
pub fn rollback_snapshot_with_extra_removals(
    paths: &PathContext,
    snapshot_id: &str,
    extra_removals: &[PathBuf],
) -> AppResult<SnapshotMeta> {
    let id = validate_snapshot_id(snapshot_id)?;
    let meta = load_snapshot_meta(paths, id)?;
    let snap_dir = paths.snapshots_dir().join(id);

    let mut targets = Vec::new();
    let mut seen_targets: HashSet<PathBuf> = HashSet::new();
    for entry in &meta.files {
        let target = validate_snapshot_entry(paths, entry)?;
        if seen_targets.insert(target.clone()) {
            targets.push(target);
        }
    }

    let mut validated_extras = Vec::new();
    for extra in extra_removals {
        if !is_allowed_snapshot_path(paths, extra) {
            return Err(AppError::Validation(format!(
                "Refusing to remove disallowed snippet path during rollback: {}",
                extra.display()
            )));
        }
        if seen_targets.insert(extra.clone()) {
            targets.push(extra.clone());
            validated_extras.push(extra.clone());
        }
    }

    // Read all blobs before mutating any target file.
    let mut staged_blobs = Vec::with_capacity(meta.files.len());
    for entry in &meta.files {
        let target = PathBuf::from(&entry.original_path);
        let content = if entry.existed {
            Some(read_snapshot_blob(&snap_dir, &entry.relative_name)?)
        } else {
            None
        };
        staged_blobs.push((target, content));
    }

    let backup = create_snapshot_inner(
        paths,
        &targets,
        None,
        &format!("Pre-rollback backup before restoring {id}"),
        false,
    )?;

    let apply_res = (|| -> AppResult<()> {
        for (target, content_opt) in staged_blobs {
            let strict = normalize_lexical(&target)
                .is_some_and(|nt| exact_file_matches_strict(&nt, &paths.ssh_config_path));
            if let Some(content) = content_opt {
                atomic_write(&target, &content, strict)?;
            } else if fs::symlink_metadata(&target).is_ok() {
                fs::remove_file(&target)?;
            }
        }

        for extra in validated_extras {
            if fs::symlink_metadata(&extra).is_ok() {
                fs::remove_file(&extra)?;
            }
        }
        Ok(())
    })();

    if let Err(err) = apply_res {
        let revert_note = match restore_snapshot_without_backup(paths, &backup.id) {
            Ok(()) => format!(
                "partial rollback was automatically reverted from pre-rollback backup {}",
                backup.id
            ),
            Err(rb_err) => format!(
                "automatic revert from pre-rollback backup {} also failed ({rb_err})",
                backup.id
            ),
        };
        return Err(AppError::Other(format!("{err}; {revert_note}")));
    }

    prune_old_snapshots_excluding(paths, MAX_SNAPSHOTS, &[id, backup.id.as_str()]);
    Ok(backup)
}

fn validate_snapshot_id(snapshot_id: &str) -> AppResult<&str> {
    let id = snapshot_id.trim();
    let mut comps = Path::new(id).components();
    let single_normal = matches!(
        (comps.next(), comps.next()),
        (Some(Component::Normal(_)), None)
    );
    if id.is_empty()
        || !single_normal
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id.contains('\0')
        || id.starts_with('.')
    {
        return Err(AppError::Validation(format!(
            "Invalid snapshot id: {snapshot_id}"
        )));
    }
    Ok(id)
}

fn dir_size_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            total = total.saturating_add(meta.len());
        } else if meta.is_dir() {
            total = total.saturating_add(dir_size_bytes(&entry.path()));
        }
    }
    total
}

pub fn save_snapshot_config(
    paths: &PathContext,
    snapshot_id: &str,
    config: &ManagedConfig,
) -> AppResult<()> {
    let id = validate_snapshot_id(snapshot_id)?;
    let snap_dir = paths.snapshots_dir().join(id);
    if !snap_dir.exists() {
        return Err(AppError::NotFound(format!("Snapshot {id}")));
    }
    let json = serde_json::to_string_pretty(config)?;
    atomic_write(&snap_dir.join("store_config.json"), &json, true)?;
    Ok(())
}

pub fn load_snapshot_config(
    paths: &PathContext,
    snapshot_id: &str,
) -> AppResult<Option<ManagedConfig>> {
    let id = validate_snapshot_id(snapshot_id)?;
    let cfg_path = paths.snapshots_dir().join(id).join("store_config.json");
    if !cfg_path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&cfg_path)?;
    let parsed = serde_json::from_str::<ManagedConfig>(&raw)?;
    Ok(Some(parsed))
}

pub fn get_snapshot_storage_info(paths: &PathContext) -> AppResult<SnapshotStorageInfo> {
    let dir = paths.snapshots_dir();
    let list = list_snapshots(paths)?;
    let total_bytes = if dir.exists() { dir_size_bytes(&dir) } else { 0 };
    Ok(SnapshotStorageInfo {
        dir_path: dir.to_string_lossy().to_string(),
        display_path: paths.display_path(&dir),
        count: list.len(),
        max_count: MAX_SNAPSHOTS,
        total_bytes,
    })
}

pub fn delete_snapshot(paths: &PathContext, snapshot_id: &str) -> AppResult<()> {
    let id = validate_snapshot_id(snapshot_id)?;
    let target = paths.snapshots_dir().join(id);
    if !target.exists() {
        return Err(AppError::NotFound(format!("Snapshot {id}")));
    }
    fs::remove_dir_all(&target)?;
    Ok(())
}

pub fn clear_snapshots(paths: &PathContext, keep_latest: usize) -> AppResult<usize> {
    let list = list_snapshots(paths)?;
    if list.len() <= keep_latest {
        return Ok(0);
    }
    let mut removed = 0usize;
    for old in list.iter().skip(keep_latest) {
        if let Ok(id) = validate_snapshot_id(&old.id) {
            let target = paths.snapshots_dir().join(id);
            if target.exists() && fs::remove_dir_all(&target).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn refuses_to_snapshot_private_key() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        let key = ctx.ssh_dir.join("id_ed25519");
        let res = create_snapshot(&ctx, &[key], "test");
        assert!(res.is_err());
    }

    #[test]
    fn creates_and_rolls_back_snapshot() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        atomic_write(&ctx.gitconfig_path, "original\n", false).unwrap();

        let new_sub = ctx.gitconfig_d_dir.join("work");
        let snap = create_snapshot(
            &ctx,
            &[ctx.gitconfig_path.clone(), new_sub.clone()],
            "before change",
        )
        .unwrap();

        atomic_write(&ctx.gitconfig_path, "modified\n", false).unwrap();
        atomic_write(&new_sub, "[user]\n\tname = Bob\n", false).unwrap();

        rollback_snapshot(&ctx, &snap.id).unwrap();
        assert_eq!(fs::read_to_string(&ctx.gitconfig_path).unwrap(), "original\n");
        assert!(!new_sub.exists());
    }

    #[test]
    fn deletes_and_clears_snapshots_safely() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        atomic_write(&ctx.gitconfig_path, "v1\n", false).unwrap();

        let s1 = create_snapshot(&ctx, std::slice::from_ref(&ctx.gitconfig_path), "s1").unwrap();
        let _s2 = create_snapshot(&ctx, std::slice::from_ref(&ctx.gitconfig_path), "s2").unwrap();
        let _s3 = create_snapshot(&ctx, std::slice::from_ref(&ctx.gitconfig_path), "s3").unwrap();

        // Reject path traversal
        assert!(delete_snapshot(&ctx, "../evil").is_err());

        let info = get_snapshot_storage_info(&ctx).unwrap();
        assert_eq!(info.count, 3);
        assert!(info.total_bytes > 0);

        delete_snapshot(&ctx, &s1.id).unwrap();
        assert_eq!(list_snapshots(&ctx).unwrap().len(), 2);

        let removed = clear_snapshots(&ctx, 1).unwrap();
        assert_eq!(removed, 1);
        assert_eq!(list_snapshots(&ctx).unwrap().len(), 1);

        let removed_all = clear_snapshots(&ctx, 0).unwrap();
        assert_eq!(removed_all, 1);
        assert_eq!(list_snapshots(&ctx).unwrap().len(), 0);
    }

    #[test]
    fn rejects_parent_dir_nested_child_and_invalid_relative_names() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        assert!(is_allowed_snapshot_path(&ctx, &ctx.ssh_config_path));
        assert!(is_allowed_snapshot_path(&ctx, &ctx.gitconfig_path));
        assert!(is_allowed_snapshot_path(&ctx, &ctx.gitconfig_d_dir.join("work")));
        assert!(!is_allowed_snapshot_path(
            &ctx,
            &ctx.gitconfig_d_dir.join("..").join(".ssh").join("id_ed25519")
        ));
        assert!(!is_allowed_snapshot_path(
            &ctx,
            &ctx.gitconfig_d_dir.join("nested").join("work")
        ));
        assert!(!is_valid_snapshot_relative_name("../escape"));
        assert!(!is_valid_snapshot_relative_name("a/b"));
        assert!(!is_valid_snapshot_relative_name("a\\b"));
        assert!(!is_valid_snapshot_relative_name("manifest.json"));
        assert!(is_valid_snapshot_relative_name("gitconfig_d__work"));
    }

    #[test]
    fn rolls_back_oldest_50th_snapshot_without_pruning_it_first() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        atomic_write(&ctx.gitconfig_path, "version-0\n", false).unwrap();
        let oldest = create_snapshot(&ctx, std::slice::from_ref(&ctx.gitconfig_path), "snap-0").unwrap();
        // Seed explicit earliest timestamp to guarantee deterministic ordering as the 50th snapshot
        let oldest_manifest_path = ctx.snapshots_dir().join(&oldest.id).join("manifest.json");
        let mut oldest_meta = load_snapshot_meta(&ctx, &oldest.id).unwrap();
        oldest_meta.created_at = "2020-01-01T00:00:00+00:00".to_string();
        atomic_write(
            &oldest_manifest_path,
            &serde_json::to_string_pretty(&oldest_meta).unwrap(),
            true,
        )
        .unwrap();

        for i in 1..MAX_SNAPSHOTS {
            let id = format!("20250101T0000{i:02}Z-000000{i:02}");
            let dir = ctx.snapshots_dir().join(&id);
            fs::create_dir_all(&dir).unwrap();
            let content = format!("version-{i}\n");
            fs::write(dir.join("gitconfig"), &content).unwrap();
            let meta = SnapshotMeta {
                id: id.clone(),
                created_at: format!("2025-01-01T00:00:{i:02}+00:00"),
                reason: format!("snap-{i}"),
                files: vec![SnapshotFileEntry {
                    relative_name: "gitconfig".to_string(),
                    original_path: ctx.gitconfig_path.to_string_lossy().to_string(),
                    display_path: "~/.gitconfig".to_string(),
                    existed: true,
                    sha256: sha256_str(&content),
                }],
            };
            fs::write(
                dir.join("manifest.json"),
                serde_json::to_string_pretty(&meta).unwrap(),
            )
            .unwrap();
        }
        atomic_write(&ctx.gitconfig_path, "latest-version\n", false).unwrap();
        assert_eq!(list_snapshots(&ctx).unwrap().len(), MAX_SNAPSHOTS);

        let backup = rollback_snapshot(&ctx, &oldest.id).unwrap();
        assert_eq!(fs::read_to_string(&ctx.gitconfig_path).unwrap(), "version-0\n");
        let after = list_snapshots(&ctx).unwrap();
        assert_eq!(after.len(), MAX_SNAPSHOTS);
        assert!(after.iter().any(|s| s.id == oldest.id));
        assert!(after.iter().any(|s| s.id == backup.id));
    }

    #[test]
    fn verified_snapshot_rejects_toctou_external_modification() {
        let tmp = TempDir::new().unwrap();
        let ctx = PathContext::from_dirs(tmp.path().join("home"), tmp.path().join("app"));
        atomic_write(&ctx.gitconfig_path, "v1\n", false).unwrap();

        let mut verified = HashMap::new();
        verified.insert(ctx.gitconfig_path.clone(), Some("v1\n".to_string()));

        // External process mutates ~/.gitconfig between verify_hashes and create_snapshot
        atomic_write(&ctx.gitconfig_path, "external-edit\n", false).unwrap();

        let err = create_snapshot_with_verified_contents(
            &ctx,
            std::slice::from_ref(&ctx.gitconfig_path),
            &verified,
            "apply",
        )
        .unwrap_err();
        assert_eq!(err.code(), "EXTERNAL_MODIFICATION");
        assert!(list_snapshots(&ctx).unwrap().is_empty());
    }
}
