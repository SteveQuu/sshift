use chrono::Utc;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::core::diff::{build_file_diff, sha256_str};
use crate::core::generator::PathContext;
use crate::error::{AppError, AppResult};
use crate::infra::atomic_fs::atomic_write;
use crate::models::{
    FileDiff, ManagedConfig, SnapshotFileEntry, SnapshotMeta, SnapshotStorageInfo,
};

const MAX_SNAPSHOTS: usize = 50;

/// Safety guardrail: ONLY allow snapshotting native config files, NEVER SSH private keys.
fn is_allowed_snapshot_path(paths: &PathContext, target: &Path) -> bool {
    if target == paths.ssh_config_path || target == paths.gitconfig_path {
        return true;
    }
    target.starts_with(&paths.gitconfig_d_dir)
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
    let now = Utc::now();
    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let id = format!("{}-{short_id}", now.format("%Y%m%dT%H%M%SZ"));
    let snap_dir = paths.snapshots_dir().join(&id);
    fs::create_dir_all(&snap_dir)?;

    let mut entries = Vec::new();
    for target in target_files {
        if !is_allowed_snapshot_path(paths, target) {
            return Err(AppError::Validation(format!(
                "Refusing to snapshot disallowed path (private keys are never backed up): {}",
                target.display()
            )));
        }
        let rel = safe_relative_name(paths, target);
        if target.exists() {
            let content = fs::read_to_string(target)?;
            let hash = sha256_str(&content);
            atomic_write(&snap_dir.join(&rel), &content, true)?;
            entries.push(SnapshotFileEntry {
                relative_name: rel,
                original_path: target.to_string_lossy().to_string(),
                display_path: paths.display_path(target),
                existed: true,
                sha256: hash,
            });
        } else {
            entries.push(SnapshotFileEntry {
                relative_name: rel,
                original_path: target.to_string_lossy().to_string(),
                display_path: paths.display_path(target),
                existed: false,
                sha256: String::new(),
            });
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

    prune_old_snapshots(paths);
    Ok(meta)
}

fn prune_old_snapshots(paths: &PathContext) {
    if let Ok(mut list) = list_snapshots(paths) {
        if list.len() > MAX_SNAPSHOTS {
            for old in list.drain(MAX_SNAPSHOTS..) {
                let _ = fs::remove_dir_all(paths.snapshots_dir().join(&old.id));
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
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(items)
}

pub fn load_snapshot_meta(paths: &PathContext, snapshot_id: &str) -> AppResult<SnapshotMeta> {
    if snapshot_id.contains('/') || snapshot_id.contains('\\') || snapshot_id.contains("..") {
        return Err(AppError::Validation("Invalid snapshot ID".to_string()));
    }
    let manifest_path = paths.snapshots_dir().join(snapshot_id).join("manifest.json");
    if !manifest_path.exists() {
        return Err(AppError::NotFound(format!("Snapshot {snapshot_id}")));
    }
    let raw = fs::read_to_string(&manifest_path)?;
    Ok(serde_json::from_str(&raw)?)
}

/// Preview Unified Diff for rolling back current disk files to a given snapshot.
pub fn diff_snapshot_rollback(paths: &PathContext, snapshot_id: &str) -> AppResult<Vec<FileDiff>> {
    let meta = load_snapshot_meta(paths, snapshot_id)?;
    let snap_dir = paths.snapshots_dir().join(snapshot_id);
    let mut diffs = Vec::new();

    for entry in &meta.files {
        let target = PathBuf::from(&entry.original_path);
        let current = fs::read_to_string(&target).ok();
        let restored = if entry.existed {
            Some(fs::read_to_string(snap_dir.join(&entry.relative_name))?)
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

    Ok(diffs)
}

/// Atomically restore a snapshot after first creating a safety backup of the current files.
pub fn rollback_snapshot(paths: &PathContext, snapshot_id: &str) -> AppResult<SnapshotMeta> {
    let meta = load_snapshot_meta(paths, snapshot_id)?;
    let snap_dir = paths.snapshots_dir().join(snapshot_id);

    let targets: Vec<PathBuf> = meta
        .files
        .iter()
        .map(|f| PathBuf::from(&f.original_path))
        .collect();
    for target in &targets {
        if !is_allowed_snapshot_path(paths, target) {
            return Err(AppError::Validation(format!(
                "Snapshot contains disallowed path: {}",
                target.display()
            )));
        }
    }

    let backup = create_snapshot(
        paths,
        &targets,
        &format!("Pre-rollback backup before restoring {snapshot_id}"),
    )?;

    for entry in &meta.files {
        let target = PathBuf::from(&entry.original_path);
        let strict = target == paths.ssh_config_path;
        if entry.existed {
            let content = fs::read_to_string(snap_dir.join(&entry.relative_name))?;
            atomic_write(&target, &content, strict)?;
        } else if target.exists() {
            fs::remove_file(&target)?;
        }
    }

    Ok(backup)
}

fn validate_snapshot_id(snapshot_id: &str) -> AppResult<&str> {
    let id = snapshot_id.trim();
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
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

        let s1 = create_snapshot(&ctx, &[ctx.gitconfig_path.clone()], "s1").unwrap();
        let _s2 = create_snapshot(&ctx, &[ctx.gitconfig_path.clone()], "s2").unwrap();
        let _s3 = create_snapshot(&ctx, &[ctx.gitconfig_path.clone()], "s3").unwrap();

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
}
