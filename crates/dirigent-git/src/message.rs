//! Commit-message prompt assembly and cleanup of the model's answer.
//!
//! [`build_message_prompt`] and [`clean_message`] are pure. [`crate::repo::Repo::message_input`] (in
//! the `read` submodule) reads the staged changes, or the changes of some paths, and the recent
//! subjects; it never writes the real index.

mod read;

use std::fmt::Write as _;

use dirigent_types::diff::FileStatus;

/// Total bytes of patch text quoted in one prompt.
pub const PATCH_BUDGET_CHARS: usize = 48_000;
/// Files with more changed lines (additions plus deletions) than this are listed without a patch.
pub const MAX_PATCH_LINES: u32 = 4_000;
/// Longest instructions text quoted in a prompt, in characters.
const MAX_INSTRUCTIONS: usize = 2_000;
/// Most recent subjects quoted as style examples.
const MAX_SUBJECTS: usize = 20;
/// Longest cleaned commit message, in characters.
const MAX_MESSAGE_CHARS: usize = 20_000;
/// Lock files and other generated files whose patch is never quoted.
const GENERATED_NAMES: [&str; 10] = [
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "poetry.lock",
    "uv.lock",
    "go.sum",
    "flake.lock",
    "Gemfile.lock",
    "composer.lock",
];
/// The task statement at the top of every prompt.
const TASK: &str = "Write one git commit message for the staged changes: an imperative subject of at most 72 characters, a blank line, an optional short body. Answer with the message only.";

/// One changed file as the prompt sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageFile {
    /// Path on the new side.
    pub path: String,
    /// How the file changed.
    pub status: FileStatus,
    /// Number of added lines.
    pub additions: u32,
    /// Number of removed lines.
    pub deletions: u32,
    /// The file's patch (headers and hunks), `None` for binary files and files without text hunks.
    pub patch: Option<String>,
}

/// Borrowed input of [`build_message_prompt`].
#[derive(Debug, Clone, Copy)]
pub struct MessageInput<'a> {
    /// Current branch name, `None` when detached.
    pub branch: Option<&'a str>,
    /// Changed files in git's order.
    pub files: &'a [MessageFile],
    /// Recent commit subjects, newest first; only the first 20 are quoted.
    pub recent_subjects: &'a [String],
    /// Optional user instructions; only the first 2,000 characters are quoted.
    pub instructions: &'a str,
}

/// The assembled prompt and the files whose patch was cut to fit the budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePrompt {
    /// The full prompt text.
    pub text: String,
    /// Paths whose patch was cut, in file order. Files left out for size or type are not listed.
    pub truncated_files: Vec<String>,
}

/// Owned input read from git by [`Repo::message_input`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageInputOwned {
    /// Current branch name, `None` when detached or unborn without a name.
    pub branch: Option<String>,
    /// Changed files in git's order.
    pub files: Vec<MessageFile>,
    /// The last up to 20 commit subjects, newest first; empty on an unborn branch.
    pub recent_subjects: Vec<String>,
}

/// Builds the commit-message prompt: task, instructions, branch, style examples, a file table and
/// the patches that fit [`PATCH_BUDGET_CHARS`].
#[must_use]
pub fn build_message_prompt(input: &MessageInput<'_>) -> MessagePrompt {
    let mut text = String::new();
    text.push_str(TASK);
    text.push_str("\n\n");
    if !input.instructions.trim().is_empty() {
        text.push_str("Instructions from the user:\n");
        text.push_str(&sanitize_instructions(input.instructions));
        text.push_str("\n\n");
    }
    match input.branch {
        Some(branch) => {
            let _ = writeln!(text, "Branch: {branch}\n");
        }
        None => text.push_str("Branch: none (detached HEAD)\n\n"),
    }
    if !input.recent_subjects.is_empty() {
        text.push_str("Recent commit subjects, newest first (style examples):\n");
        for subject in input.recent_subjects.iter().take(MAX_SUBJECTS) {
            let _ = writeln!(text, "- {subject}");
        }
        text.push('\n');
    }
    text.push_str("Changed files (path | status | additions | deletions):\n");
    for file in input.files {
        let _ = writeln!(
            text,
            "{} | {} | +{} | -{}",
            file.path,
            status_word(file.status),
            file.additions,
            file.deletions
        );
    }
    let (quoted, truncated_files) = allocate(input.files);
    for (file, patch) in input.files.iter().zip(&quoted) {
        if let Some(patch) = patch {
            let _ = write!(text, "\n--- patch: {}\n{patch}", file.path);
            if !patch.ends_with('\n') {
                text.push('\n');
            }
        }
    }
    MessagePrompt { text, truncated_files }
}

/// Cleans the model's answer: strips a code fence, a `Commit message:` label and wrapping quotes,
/// collapses runs of blank lines and limits the length to 20,000 characters.
#[must_use]
pub fn clean_message(raw: &str) -> String {
    let fenced = strip_fence(raw.trim());
    let labelled = strip_label(fenced.trim());
    let unquoted = unquote(labelled.trim());
    let mut out = unquoted.to_string();
    while out.contains("\n\n\n") {
        out = out.replace("\n\n\n", "\n\n");
    }
    out.trim().chars().take(MAX_MESSAGE_CHARS).collect()
}

/// Replaces control characters of the instructions by spaces and keeps the first 2,000 characters.
fn sanitize_instructions(text: &str) -> String {
    text.chars().take(MAX_INSTRUCTIONS).map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// The word that names a status in the file table.
fn status_word(status: FileStatus) -> &'static str {
    match status {
        FileStatus::Added => "added",
        FileStatus::Modified => "modified",
        FileStatus::Deleted => "deleted",
        FileStatus::Renamed => "renamed",
        FileStatus::Copied => "copied",
        FileStatus::TypeChanged => "type changed",
    }
}

/// True for lock files, minified assets and other generated files.
fn is_generated(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    GENERATED_NAMES.contains(&name) || name.ends_with(".min.js") || name.ends_with(".min.css")
}

/// True when the file's patch may be quoted at all.
fn eligible(file: &MessageFile) -> bool {
    file.patch.is_some()
        && !is_generated(&file.path)
        && file.additions.saturating_add(file.deletions) <= MAX_PATCH_LINES
}

/// Chooses the patch text quoted for each file (by input index) and the cut files in file order.
///
/// Small patches are quoted whole first. Each patch that does not fit its equal share of what is
/// left is cut at a hunk boundary to that share.
fn allocate(files: &[MessageFile]) -> (Vec<Option<String>>, Vec<String>) {
    let mut quoted: Vec<Option<String>> = vec![None; files.len()];
    let mut cut: Vec<usize> = Vec::new();
    let mut order: Vec<usize> = (0..files.len()).filter(|&i| eligible(&files[i])).collect();
    order.sort_by_key(|&i| files[i].patch.as_ref().map_or(0, String::len));
    let mut remaining = PATCH_BUDGET_CHARS;
    let count = order.len();
    for (pos, &i) in order.iter().enumerate() {
        let patch = files[i].patch.as_deref().unwrap_or_default();
        let share = remaining / (count - pos);
        if patch.len() <= share {
            quoted[i] = Some(patch.to_string());
            remaining -= patch.len();
            continue;
        }
        cut.push(i);
        if let Some(text) = cut_at_hunk(patch, share) {
            remaining -= text.len();
            quoted[i] = Some(text);
        }
    }
    cut.sort_unstable();
    let names = cut.into_iter().map(|i| files[i].path.clone()).collect();
    (quoted, names)
}

/// The longest prefix of `patch` made of whole hunks that is at most `limit` bytes, or `None` when
/// the header alone or the first hunk does not fit.
fn cut_at_hunk(patch: &str, limit: usize) -> Option<String> {
    let starts = hunk_starts(patch);
    let header_end = starts.first().copied().unwrap_or(patch.len());
    if header_end > limit {
        return None;
    }
    let mut end = header_end;
    for (k, &start) in starts.iter().enumerate() {
        let stop = starts.get(k + 1).copied().unwrap_or(patch.len());
        if stop > limit {
            break;
        }
        debug_assert!(start < stop);
        end = stop;
    }
    if end == header_end {
        return None;
    }
    Some(patch[..end].to_string())
}

/// Byte offsets of the lines that start a hunk (`@@ `).
fn hunk_starts(patch: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in patch.split_inclusive('\n') {
        if line.starts_with("@@ ") {
            starts.push(offset);
        }
        offset += line.len();
    }
    starts
}

/// Removes one wrapping Markdown code fence (with an optional language tag).
fn strip_fence(text: &str) -> &str {
    if !text.starts_with("```") {
        return text;
    }
    let Some((_, rest)) = text.split_once('\n') else {
        return text.trim_matches('`').trim();
    };
    let body = rest.trim_end();
    body.strip_suffix("```").unwrap_or(body).trim()
}

/// Removes a leading `Commit message:` label (case-insensitive) and keeps the rest of that line.
fn strip_label(text: &str) -> String {
    const LABEL: &str = "commit message:";
    let first_end = text.find('\n').unwrap_or(text.len());
    let first = text[..first_end].trim_start();
    let is_label = first.get(..LABEL.len()).is_some_and(|p| p.eq_ignore_ascii_case(LABEL));
    if !is_label {
        return text.to_string();
    }
    format!("{}{}", first[LABEL.len()..].trim(), &text[first_end..])
}

/// Removes one pair of matching surrounding quotes.
fn unquote(text: &str) -> &str {
    for quote in ['"', '\'', '`'] {
        if let Some(inner) = text.strip_prefix(quote).and_then(|s| s.strip_suffix(quote)) {
            return inner.trim();
        }
    }
    text
}
