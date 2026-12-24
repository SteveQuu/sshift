use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

use crate::core::generator::PathContext;
#[cfg(unix)]
use crate::error::AppError;
use crate::error::AppResult;
use crate::infra::perm_fixer::{fix_ssh_dir_permission, set_file_mode};
use crate::models::PersistedStore;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

pub fn ensure_parent_dir(path: &Path, strict_dir: bool) -> AppResult<()> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
        }
        if strict_dir {
            fix_ssh_dir_permission(parent)?;
        }
    }
    Ok(())
}

fn temp_sibling_path(target: &Path) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".to_string());
    let nonce = Uuid::new_v4().simple();
    let tmp_name = format!(".{name}.sshift.tmp.{pid}.{nanos}.{nonce}");
    match target.parent() {
        Some(p) => p.join(tmp_name),
        None => PathBuf::from(tmp_name),
    }
}

/// Atomic file write: write sibling temp file -> apply & verify permissions -> fsync -> atomic rename.
pub fn atomic_write(path: &Path, content: &str, strict_600: bool) -> AppResult<()> {
    atomic_write_with_dir_mode(path, content, strict_600, strict_600)
}

/// Atomic file write with independent control over whether the parent directory is tightened.
pub fn atomic_write_with_dir_mode(
    path: &Path,
    content: &str,
    strict_600: bool,
    strict_parent_dir: bool,
) -> AppResult<()> {
    ensure_parent_dir(path, strict_parent_dir)?;
    let tmp_path = temp_sibling_path(path);

    let write_res = (|| -> AppResult<()> {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(if strict_600 { 0o600 } else { 0o644 });
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(content.as_bytes())?;
        file.flush()?;
        file.sync_all()?;
        drop(file);

        // Enforce and verify file permissions before replacing target
        set_file_mode(&tmp_path, strict_600)?;
        #[cfg(unix)]
        if strict_600 {
            let mode = fs::metadata(&tmp_path)?.permissions().mode() & 0o777;
            if (mode & 0o077) != 0 {
                return Err(AppError::Other(format!(
                    "Permission verification failed on temp file: got {mode:04o}"
                )));
            }
        }

        // Replace target atomically
        #[cfg(target_os = "windows")]
        {
            atomic_replace_windows(&tmp_path, path)?;
        }
        #[cfg(not(target_os = "windows"))]
        {
            fs::rename(&tmp_path, path)?;
        }

        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res
}

#[cfg(target_os = "windows")]
fn atomic_replace_windows(tmp_path: &Path, target_path: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }

    let mut src: Vec<u16> = tmp_path.as_os_str().encode_wide().collect();
    src.push(0);
    let mut dst: Vec<u16> = target_path.as_os_str().encode_wide().collect();
    dst.push(0);

    let ok = unsafe {
        MoveFileExW(
            src.as_ptr(),
            dst.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn load_store(paths: &PathContext) -> AppResult<Option<PersistedStore>> {
    let store_path = paths.store_path();
    let raw = match fs::read_to_string(&store_path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let parsed: PersistedStore = serde_json::from_str(&raw)?;
    Ok(Some(parsed))
}

pub fn save_store(paths: &PathContext, store: &PersistedStore) -> AppResult<()> {
    let store_path = paths.store_path();
    let json = serde_json::to_string_pretty(store)?;
    // Restrict only state.json itself; never re-ACL app_data_dir.
    atomic_write_with_dir_mode(&store_path, &json, true, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn atomic_write_sets_strict_permissions_and_cleans_temp() {
        let dir = TempDir::new().unwrap();
        let ssh_dir = dir.path().join(".ssh");
        let cfg = ssh_dir.join("config");
        atomic_write(&cfg, "Host test\n    HostName example.com\n", true).unwrap();
        assert_eq!(
            fs::read_to_string(&cfg).unwrap(),
            "Host test\n    HostName example.com\n"
        );
        #[cfg(unix)]
        {
            let mode = fs::metadata(&cfg).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let dir_mode = fs::metadata(&ssh_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o700);
        }
        let entries: Vec<_> = fs::read_dir(&ssh_dir).unwrap().collect();
        assert_eq!(entries.len(), 1);
    }
}
