//! File-header lines and hunk headers of git's unified diff output.

use dirigent_types::diff::{FileDiff, FileStatus, Hunk};

use super::PatchError;
use super::paths::{plain_or_quoted, side_path};

/// The error for a line that cannot be read, at 1-based `number`.
pub(super) fn malformed(number: usize) -> PatchError {
    PatchError::Malformed { line: number }
}

/// Applies one file-header line to `file`. Returns true when the rest of the file's body must be skipped
/// (binary files have no text hunks).
pub(super) fn apply_header(file: &mut FileDiff, line: &str, number: usize) -> Result<bool, PatchError> {
    if let Some(value) = line.strip_prefix("old mode ") {
        file.old_mode = Some(value.to_owned());
    } else if let Some(value) = line.strip_prefix("new mode ") {
        file.new_mode = Some(value.to_owned());
    } else if let Some(value) = line.strip_prefix("new file mode ") {
        file.status = FileStatus::Added;
        file.new_mode = Some(value.to_owned());
    } else if let Some(value) = line.strip_prefix("deleted file mode ") {
        file.status = FileStatus::Deleted;
        file.old_mode = Some(value.to_owned());
    } else if let Some(value) = line.strip_prefix("similarity index ") {
        file.similarity = value.trim_end_matches('%').parse().ok();
    } else if let Some(value) = line.strip_prefix("rename from ") {
        file.status = FileStatus::Renamed;
        file.old_path = Some(plain_or_quoted(value).ok_or(malformed(number))?);
    } else if let Some(value) = line.strip_prefix("rename to ") {
        file.path = plain_or_quoted(value).ok_or(malformed(number))?;
    } else if let Some(value) = line.strip_prefix("copy from ") {
        file.status = FileStatus::Copied;
        file.old_path = Some(plain_or_quoted(value).ok_or(malformed(number))?);
    } else if let Some(value) = line.strip_prefix("copy to ") {
        file.path = plain_or_quoted(value).ok_or(malformed(number))?;
    } else if let Some(value) = line.strip_prefix("+++ ") {
        // Git appends a TAB to `---`/`+++` lines when the path contains a space; it is not part of the name.
        let value = value.strip_suffix('\t').unwrap_or(value);
        if value != "/dev/null" {
            file.path = side_path(value, "b/").ok_or(malformed(number))?;
        }
    } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
        file.binary = true;
        return Ok(true);
    }
    Ok(false)
}

/// Reads a hunk range `start[,count]`; a missing count means 1.
fn parse_range(text: &str) -> Option<(u32, u32)> {
    match text.split_once(',') {
        Some((start, count)) => Some((start.parse().ok()?, count.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// Parses the text after `@@` of a hunk header (` -a[,b] +c[,d] @@ heading`). The returned hunk has id 0 and no lines.
pub(super) fn parse_hunk_header(spec: &str) -> Option<Hunk> {
    let body = spec.strip_prefix(" -")?;
    let (old, rest) = body.split_once(" +")?;
    let (new, tail) = rest.split_once(" @@")?;
    let (old_start, old_lines) = parse_range(old)?;
    let (new_start, new_lines) = parse_range(new)?;
    let heading = tail.strip_prefix(' ').unwrap_or(tail);
    Some(Hunk {
        id: 0,
        old_start,
        old_lines,
        new_start,
        new_lines,
        heading: heading.to_owned(),
        lines: Vec::new(),
    })
}
