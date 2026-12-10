use crate::error::{AppError, AppResult};
use crate::models::{ConfigSegment, LineRange, SegmentKind};

pub const MANAGED_START: &str = "# >>> SSHift managed start (do not edit manually) >>>";
pub const MANAGED_END: &str = "# <<< SSHift managed end <<<";

/// Also accept legacy/short markers if a user hand-edited trailing characters.
pub fn is_start_marker(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed == MANAGED_START || trimmed.starts_with("# >>> SSHift managed start")
}

pub fn is_end_marker(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed == MANAGED_END || trimmed.starts_with("# <<< SSHift managed end")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitManaged {
    pub has_block: bool,
    /// Line index (0-based) of the start marker, if present.
    pub start_line: Option<usize>,
    /// Line index (0-based) of the end marker, if present.
    pub end_line: Option<usize>,
    /// Raw lines before start marker (or all lines if no block).
    pub before: String,
    /// Raw inner text between start and end markers (excluding markers themselves).
    pub managed_inner: Option<String>,
    /// Raw text after end marker.
    pub after: String,
    /// Detected line ending (`"\r\n"` or `"\n"`).
    pub line_ending: &'static str,
}

pub fn detect_line_ending(content: &str) -> &'static str {
    if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

pub fn normalize_to_lf(content: &str) -> String {
    content.replace("\r\n", "\n").replace('\r', "\n")
}

/// Detect corrupted SSHift managed-block markers (unclosed start, stray end, nested or duplicate markers).
pub fn validate_managed_block_markers(content: &str) -> AppResult<()> {
    let lf = normalize_to_lf(content);
    let mut in_block = false;
    let mut start_count = 0usize;

    for (idx, line) in lf.split('\n').enumerate() {
        let line_no = idx + 1;
        if is_end_marker(line) {
            if !in_block {
                return Err(AppError::Validation(format!(
                    "Found stray SSHift managed end marker without a matching start marker at line {line_no}. Please repair the config file before applying."
                )));
            }
            in_block = false;
        } else if is_start_marker(line) {
            if in_block {
                return Err(AppError::Validation(format!(
                    "Found nested SSHift managed start marker at line {line_no}. Please repair the config file before applying."
                )));
            }
            if start_count >= 1 {
                return Err(AppError::Validation(format!(
                    "Found duplicate SSHift managed block start marker at line {line_no}. Please keep at most one managed block before applying."
                )));
            }
            in_block = true;
            start_count += 1;
        }
    }

    if in_block {
        return Err(AppError::Validation(
            "Found unclosed SSHift managed start marker (missing end marker). Please repair the config file before applying."
                .to_string(),
        ));
    }
    Ok(())
}

pub fn split_managed_block(content: &str) -> SplitManaged {
    let line_ending = detect_line_ending(content);
    let lf = normalize_to_lf(content);
    if lf.is_empty() {
        return SplitManaged {
            has_block: false,
            start_line: None,
            end_line: None,
            before: String::new(),
            managed_inner: None,
            after: String::new(),
            line_ending,
        };
    }

    let lines: Vec<&str> = lf.split('\n').collect();
    let mut start_idx = None;
    let mut end_idx = None;

    for (idx, line) in lines.iter().enumerate() {
        if start_idx.is_none() && is_start_marker(line) {
            start_idx = Some(idx);
        } else if start_idx.is_some() && is_end_marker(line) {
            end_idx = Some(idx);
            break;
        }
    }

    match (start_idx, end_idx) {
        (Some(s), Some(e)) if s < e => {
            let before = lines[..s].join("\n");
            let inner = lines[s + 1..e].join("\n");
            let after = if e + 1 < lines.len() {
                lines[e + 1..].join("\n")
            } else {
                String::new()
            };
            SplitManaged {
                has_block: true,
                start_line: Some(s),
                end_line: Some(e),
                before,
                managed_inner: Some(inner),
                after,
                line_ending,
            }
        }
        _ => SplitManaged {
            has_block: false,
            start_line: None,
            end_line: None,
            before: lf,
            managed_inner: None,
            after: String::new(),
            line_ending,
        },
    }
}

/// Remove 0-based inclusive line ranges from content (preserving relative order of all other lines).
/// Collapses excessive blank lines only around stripped ranges.
pub fn strip_line_ranges(content: &str, ranges: &[LineRange]) -> String {
    if ranges.is_empty() || content.is_empty() {
        return content.to_string();
    }
    let line_ending = detect_line_ending(content);
    let lf = normalize_to_lf(content);
    let had_trailing_nl = lf.ends_with('\n');
    let lines: Vec<&str> = lf.lines().collect();

    let mut kept: Vec<&str> = Vec::with_capacity(lines.len());
    let mut just_removed = false;

    for (idx, line) in lines.iter().enumerate() {
        let should_remove = ranges.iter().any(|r| idx >= r.start && idx <= r.end);
        if should_remove {
            just_removed = true;
            continue;
        }
        // Avoid piling up multiple consecutive blank lines right where a block was stripped
        if just_removed && line.trim().is_empty() {
            if kept.last().map_or(true, |prev| prev.trim().is_empty()) {
                continue;
            }
        }
        just_removed = false;
        kept.push(*line);
    }

    let mut out = kept.join("\n");
    if had_trailing_nl && !out.is_empty() {
        out.push('\n');
    }
    if line_ending == "\r\n" {
        out.replace('\n', "\r\n")
    } else {
        out
    }
}

/// Replace or append the managed block in `existing` while preserving all lines outside markers.
/// If `new_inner` is empty and no managed block existed, returns `existing` unchanged.
/// If `new_inner` is empty and a managed block existed, removes the managed block cleanly.
pub fn upsert_managed_block(existing: &str, new_inner: &str) -> AppResult<String> {
    validate_managed_block_markers(existing)?;
    let normalized_inner = normalize_to_lf(new_inner);
    if normalized_inner
        .split('\n')
        .any(|line| is_start_marker(line) || is_end_marker(line))
    {
        return Err(AppError::Validation(
            "Generated managed block content cannot contain SSHift boundary markers".to_string(),
        ));
    }

    let split = split_managed_block(existing);
    let inner_trimmed = normalized_inner.trim_matches('\n');

    let combined_lf = if inner_trimmed.is_empty() {
        if !split.has_block {
            return Ok(existing.to_string());
        }
        let before = split.before.trim_end_matches('\n');
        let after = split.after.trim_start_matches('\n');
        match (before.is_empty(), after.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!("{before}\n"),
            (true, false) => format!("{}\n", after.trim_end_matches('\n')),
            (false, false) => format!("{before}\n\n{}\n", after.trim_end_matches('\n')),
        }
    } else {
        let block = format!("{MANAGED_START}\n{inner_trimmed}\n{MANAGED_END}");
        if split.has_block {
            let before = split.before.trim_end_matches('\n');
            let after = split.after.trim_start_matches('\n').trim_end_matches('\n');
            match (before.is_empty(), after.is_empty()) {
                (true, true) => format!("{block}\n"),
                (false, true) => format!("{before}\n\n{block}\n"),
                (true, false) => format!("{block}\n\n{after}\n"),
                (false, false) => format!("{before}\n\n{block}\n\n{after}\n"),
            }
        } else {
            let before = split.before.trim_end_matches('\n');
            if before.is_empty() {
                format!("{block}\n")
            } else {
                format!("{before}\n\n{block}\n")
            }
        }
    };

    Ok(if split.line_ending == "\r\n" {
        combined_lf.replace('\n', "\r\n")
    } else {
        combined_lf
    })
}

/// Build visual segments for the read-only Config Viewer distinguishing External vs Managed blocks.
pub fn build_segments(content: &str) -> Vec<ConfigSegment> {
    if content.is_empty() {
        return Vec::new();
    }
    let split = split_managed_block(content);
    let lf = normalize_to_lf(content);
    if !split.has_block {
        return vec![ConfigSegment {
            kind: SegmentKind::External,
            start_line: 1,
            content: lf,
        }];
    }

    let lines: Vec<&str> = lf.split('\n').collect();
    let s = split.start_line.unwrap_or(0);
    let e = split.end_line.unwrap_or(s);
    let mut segments = Vec::new();

    if s > 0 {
        let before_str = lines[..s].join("\n");
        if !before_str.is_empty() {
            segments.push(ConfigSegment {
                kind: SegmentKind::External,
                start_line: 1,
                content: before_str,
            });
        }
    }

    let managed_str = lines[s..=e].join("\n");
    segments.push(ConfigSegment {
        kind: SegmentKind::Managed,
        start_line: s + 1,
        content: managed_str,
    });

    if e + 1 < lines.len() {
        let after_str = lines[e + 1..].join("\n");
        if !after_str.trim().is_empty() {
            segments.push(ConfigSegment {
                kind: SegmentKind::External,
                start_line: e + 2,
                content: after_str,
            });
        }
    }

    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_external_content_around_managed_block() {
        let original = "Host bastion\n  HostName 1.2.3.4\n  User root\n";
        let updated =
            upsert_managed_block(original, "Host github.com\n    HostName github.com\n    User git")
                .unwrap();
        assert!(updated.contains("Host bastion\n  HostName 1.2.3.4\n  User root"));
        assert!(updated.contains(MANAGED_START));
        assert!(updated.contains("Host github.com"));
        assert!(updated.contains(MANAGED_END));

        // Update again and verify trailing external content survives too
        let with_tail = format!("{updated}\n# Custom tail\nHost prod\n  User ubuntu\n");
        let updated2 =
            upsert_managed_block(&with_tail, "Host gitlab.com\n    HostName gitlab.com").unwrap();
        assert!(updated2.contains("Host bastion"));
        assert!(updated2.contains("Host gitlab.com"));
        assert!(!updated2.contains("Host github.com"));
        assert!(updated2.contains("# Custom tail\nHost prod\n  User ubuntu"));
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let original = "[filter \"lfs\"]\r\n\tclean = git-lfs clean\r\n";
        let updated =
            upsert_managed_block(original, "[user]\r\n\tuseConfigOnly = true\r").unwrap();
        assert!(updated.contains("\r\n"));
        assert!(!updated.replace("\r\n", "").contains(['\n', '\r']));
    }

    #[test]
    fn rejects_orphaned_and_duplicate_markers() {
        let unclosed = format!("Host bastion\n{MANAGED_START}\nHost github.com\n");
        assert!(upsert_managed_block(&unclosed, "Host gitlab.com").is_err());

        let stray_end = format!("Host bastion\n{MANAGED_END}\n");
        assert!(upsert_managed_block(&stray_end, "Host gitlab.com").is_err());

        let nested = format!("{MANAGED_START}\n{MANAGED_START}\n{MANAGED_END}\n{MANAGED_END}\n");
        assert!(upsert_managed_block(&nested, "Host gitlab.com").is_err());

        let duplicate = format!("{MANAGED_START}\na\n{MANAGED_END}\n{MANAGED_START}\nb\n{MANAGED_END}\n");
        assert!(upsert_managed_block(&duplicate, "Host gitlab.com").is_err());
    }

    #[test]
    fn strips_exact_line_ranges() {
        let content = "line0\nline1\nline2\n\nline4\nline5\n";
        let stripped = strip_line_ranges(content, &[LineRange { start: 1, end: 2 }]);
        assert_eq!(stripped, "line0\n\nline4\nline5\n");
    }
}
