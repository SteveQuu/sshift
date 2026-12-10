use sha2::{Digest, Sha256};
use similar::{ChangeTag, TextDiff};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use crate::core::generator::PlannedFile;
use crate::models::{DiffLine, DiffLineKind, FileChangeKind, FileDiff, FileHashes};

pub fn sha256_str(content: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn hash_file_if_exists(path: &Path) -> String {
    match std::fs::read_to_string(path) {
        Ok(text) => sha256_str(&text),
        Err(_) => String::new(),
    }
}

pub fn compute_hashes_for_planned(planned: &[PlannedFile]) -> FileHashes {
    let mut files = BTreeMap::new();
    for item in planned {
        let key = item.path.to_string_lossy().to_string();
        let hash = match &item.original {
            Some(text) => sha256_str(text),
            None => String::new(),
        };
        files.insert(key, hash);
    }
    FileHashes { files }
}

pub fn compute_live_hashes(paths: &[std::path::PathBuf]) -> FileHashes {
    let mut files = BTreeMap::new();
    for path in paths {
        let key = path.to_string_lossy().to_string();
        files.insert(key, hash_file_if_exists(path));
    }
    FileHashes { files }
}

/// Verify caller-supplied base hashes strictly against the planned files allowlist.
/// - Rejects any path outside `planned` (never hashes arbitrary paths).
/// - Compares every supplied entry against the freshly loaded `pf.original` contents.
/// - Requires every changed file (`pf.original != pf.proposed`) to be present in `expected.files`.
pub fn verify_hashes(expected: &FileHashes, planned: &[PlannedFile]) -> Result<(), String> {
    let mut planned_map: HashMap<String, Option<&str>> = HashMap::with_capacity(planned.len());
    for pf in planned {
        planned_map.insert(pf.path.to_string_lossy().to_string(), pf.original.as_deref());
    }

    for (path_str, expected_hash) in &expected.files {
        let Some(orig_opt) = planned_map.get(path_str) else {
            return Err(path_str.clone());
        };
        let current_hash = orig_opt.map(sha256_str).unwrap_or_default();
        if &current_hash != expected_hash {
            return Err(path_str.clone());
        }
    }

    for pf in planned {
        if pf.original != pf.proposed {
            let key = pf.path.to_string_lossy().to_string();
            if !expected.files.contains_key(&key) {
                return Err(key);
            }
        }
    }

    Ok(())
}

pub fn build_file_diff(
    path: &Path,
    display_path: &str,
    original: Option<&str>,
    proposed: Option<&str>,
) -> FileDiff {
    let orig_str = original.unwrap_or("");
    let prop_str = proposed.unwrap_or("");

    let change_kind = match (original, proposed) {
        (None, Some(_)) => FileChangeKind::Create,
        (Some(_), None) => FileChangeKind::Delete,
        (Some(a), Some(b)) if a == b => FileChangeKind::Unchanged,
        (None, None) => FileChangeKind::Unchanged,
        (Some(_), Some(_)) => FileChangeKind::Modify,
    };

    let text_diff = TextDiff::from_lines(orig_str, prop_str);
    let unified = if change_kind == FileChangeKind::Unchanged {
        String::new()
    } else {
        text_diff
            .unified_diff()
            .context_radius(3)
            .header(&format!("a/{display_path}"), &format!("b/{display_path}"))
            .to_string()
    };

    let mut additions = 0usize;
    let mut deletions = 0usize;
    let mut lines = Vec::new();

    if change_kind != FileChangeKind::Unchanged {
        for group in text_diff.grouped_ops(3) {
            if let (Some(first), Some(last)) = (group.first(), group.last()) {
                let old_start = first.old_range().start + 1;
                let old_len = last.old_range().end - first.old_range().start;
                let new_start = first.new_range().start + 1;
                let new_len = last.new_range().end - first.new_range().start;
                lines.push(DiffLine {
                    kind: DiffLineKind::Hunk,
                    old_line: None,
                    new_line: None,
                    content: format!("@@ -{old_start},{old_len} +{new_start},{new_len} @@"),
                });
            }
            for op in group {
                for change in text_diff.iter_changes(&op) {
                    let text = change
                        .value()
                        .trim_end_matches('\n')
                        .trim_end_matches('\r')
                        .to_string();
                    match change.tag() {
                        ChangeTag::Equal => lines.push(DiffLine {
                            kind: DiffLineKind::Context,
                            old_line: change.old_index().map(|i| i + 1),
                            new_line: change.new_index().map(|i| i + 1),
                            content: text,
                        }),
                        ChangeTag::Insert => {
                            additions += 1;
                            lines.push(DiffLine {
                                kind: DiffLineKind::Add,
                                old_line: None,
                                new_line: change.new_index().map(|i| i + 1),
                                content: text,
                            });
                        }
                        ChangeTag::Delete => {
                            deletions += 1;
                            lines.push(DiffLine {
                                kind: DiffLineKind::Remove,
                                old_line: change.old_index().map(|i| i + 1),
                                new_line: None,
                                content: text,
                            });
                        }
                    }
                }
            }
        }
    }

    FileDiff {
        path: path.to_string_lossy().to_string(),
        display_path: display_path.to_string(),
        change_kind,
        additions,
        deletions,
        unified,
        lines,
        original_content: orig_str.to_string(),
        proposed_content: prop_str.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn generates_unified_diff_and_counts() {
        let diff = build_file_diff(
            &PathBuf::from("/tmp/.gitconfig"),
            "~/.gitconfig",
            Some("a\nb\nc\n"),
            Some("a\nB\nc\nd\n"),
        );
        assert_eq!(diff.change_kind, FileChangeKind::Modify);
        assert_eq!(diff.additions, 2);
        assert_eq!(diff.deletions, 1);
        assert!(diff.unified.contains("-b"));
        assert!(diff.unified.contains("+B"));
        assert!(diff.unified.contains("+d"));
    }
}
