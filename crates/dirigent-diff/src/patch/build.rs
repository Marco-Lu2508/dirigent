//! Builds a patch for a chosen subset of one file's hunks, in the form `git apply --cached --recount` accepts.

use std::fmt::Write as _;

use dirigent_types::diff::{FileDiff, FileStatus, Hunk, LineKind};

use super::PatchError;
use super::paths::quote_token;

/// Builds the patch for `file` restricted to the hunks in `hunk_ids`; see [`hunk_patch`](super::hunk_patch).
pub(super) fn hunk_patch(file: &FileDiff, hunk_ids: &[u32]) -> Result<String, PatchError> {
    if hunk_ids.is_empty() {
        return Err(PatchError::UnknownHunk(u32::MAX));
    }
    if file.binary || file.submodule {
        return Err(PatchError::NotText);
    }
    let mut ids = hunk_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut chosen = Vec::with_capacity(ids.len());
    for id in ids {
        let hunk = file.hunks.iter().find(|hunk| hunk.id == id).ok_or(PatchError::UnknownHunk(id))?;
        chosen.push(hunk);
    }
    let mut out = String::new();
    write_header(&mut out, file);
    for hunk in chosen {
        write_hunk(&mut out, hunk);
    }
    Ok(out)
}

/// Writes the `diff --git` line, the mode and rename lines (only for non-Modified status) and the `---`/`+++` pair.
fn write_header(out: &mut String, file: &FileDiff) {
    let old_path = file.old_path.as_deref().unwrap_or(&file.path);
    let _ = writeln!(
        out,
        "diff --git {} {}",
        quote_token(&format!("a/{old_path}")),
        quote_token(&format!("b/{}", file.path))
    );
    if file.status != FileStatus::Modified {
        write_status_lines(out, file, old_path);
    }
    let old_side = if file.status == FileStatus::Added {
        "/dev/null".to_owned()
    } else {
        quote_token(&format!("a/{old_path}"))
    };
    let new_side = if file.status == FileStatus::Deleted {
        "/dev/null".to_owned()
    } else {
        quote_token(&format!("b/{}", file.path))
    };
    let _ = writeln!(out, "--- {old_side}");
    let _ = writeln!(out, "+++ {new_side}");
}

/// Writes the mode and similarity lines for Added, Deleted, Renamed, Copied and `TypeChanged` files.
fn write_status_lines(out: &mut String, file: &FileDiff, old_path: &str) {
    let old_mode = file.old_mode.as_deref().unwrap_or("100644");
    let new_mode = file.new_mode.as_deref().unwrap_or("100644");
    match file.status {
        FileStatus::Added => {
            let _ = writeln!(out, "new file mode {new_mode}");
        }
        FileStatus::Deleted => {
            let _ = writeln!(out, "deleted file mode {old_mode}");
        }
        FileStatus::Renamed | FileStatus::Copied => {
            let _ = writeln!(out, "similarity index {}%", file.similarity.unwrap_or(100));
            let verb = if file.status == FileStatus::Renamed { "rename" } else { "copy" };
            let _ = writeln!(out, "{verb} from {}", quote_token(old_path));
            let _ = writeln!(out, "{verb} to {}", quote_token(&file.path));
        }
        FileStatus::TypeChanged | FileStatus::Modified => {
            let _ = writeln!(out, "old mode {old_mode}");
            let _ = writeln!(out, "new mode {new_mode}");
        }
    }
}

/// Writes one hunk with its `@@` counts recomputed from its lines; starts are kept as they were.
fn write_hunk(out: &mut String, hunk: &Hunk) {
    let old_count = hunk.lines.iter().filter(|line| line.kind != LineKind::Added).count();
    let new_count = hunk.lines.iter().filter(|line| line.kind != LineKind::Removed).count();
    let _ = write!(out, "@@ -{},{old_count} +{},{new_count} @@", hunk.old_start, hunk.new_start);
    if !hunk.heading.is_empty() {
        let _ = write!(out, " {}", hunk.heading);
    }
    out.push('\n');
    for line in &hunk.lines {
        let marker = match line.kind {
            LineKind::Context => ' ',
            LineKind::Added => '+',
            LineKind::Removed => '-',
        };
        out.push(marker);
        out.push_str(&line.text);
        out.push('\n');
        if line.no_newline {
            out.push_str("\\ No newline at end of file\n");
        }
    }
}
