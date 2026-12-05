//! Pure rules of the Log tab: paging, labels, relative times, ref chips and the request builders. No signals or
//! browser calls, so every rule is tested natively.

use dirigent_protocol::api::{GitDiffFilesRequest, GitLogRequest, GitResetRequest, RepoRef, ResetMode};
use dirigent_types::{CommitInfo, DiffScope};

/// Commits per page.
pub const PAGE: u32 = 100;

/// Height of one commit row in pixels.
pub const ROW_PX: f64 = 28.0;

/// Rows rendered above and below the visible part of the list.
pub const OVERSCAN: usize = 5;

/// Offset of the next page: the number of commits loaded so far.
#[must_use]
pub fn next_offset(loaded: usize) -> u32 {
    u32::try_from(loaded).unwrap_or(u32::MAX)
}

/// The first eight characters of an object id; a shorter string is returned unchanged.
#[must_use]
pub fn short(oid: &str) -> &str {
    oid.char_indices().nth(8).map_or(oid, |(end, _)| &oid[..end])
}

/// Time since the commit as text: `just now`, `N min ago`, `N h ago`, `N d ago` (under a week), else `YYYY-MM-DD`.
#[must_use]
pub fn relative(time_s: i64, now_s: i64) -> String {
    let age = now_s - time_s;
    if age < 60 {
        "just now".to_owned()
    } else if age < 3_600 {
        format!("{} min ago", age / 60)
    } else if age < 86_400 {
        format!("{} h ago", age / 3_600)
    } else if age < 7 * 86_400 {
        format!("{} d ago", age / 86_400)
    } else {
        let (y, m, d) = civil_from_days(time_s.div_euclid(86_400));
        format!("{y:04}-{m:02}-{d:02}")
    }
}

/// Civil date (year, month, day) of a count of days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Kind of a ref chip; drives its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    /// A local or remote-tracking branch.
    Branch,
    /// A tag; the text has no `tag: ` prefix.
    Tag,
    /// `HEAD`, alone or with the branch it points to.
    Head,
}

/// One ref chip of a commit row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefChip {
    /// The text shown in the chip.
    pub text: String,
    /// The kind of the ref.
    pub kind: RefKind,
}

/// Chips of the refs of a commit, in the order given.
#[must_use]
pub fn refs_label(refs: &[String]) -> Vec<RefChip> {
    refs.iter()
        .map(|r| {
            if let Some(tag) = r.strip_prefix("tag: ") {
                RefChip { text: tag.to_owned(), kind: RefKind::Tag }
            } else if r == "HEAD" || r.starts_with("HEAD -> ") {
                RefChip { text: r.clone(), kind: RefKind::Head }
            } else {
                RefChip { text: r.clone(), kind: RefKind::Branch }
            }
        })
        .collect()
}

/// Text that marks a commit as a merge or an ordinary commit.
#[must_use]
pub fn graph_hint(c: &CommitInfo) -> &'static str {
    if c.parents.len() >= 2 { "merge" } else { "commit" }
}

/// Rows of the list to render for a scroll position: the first row index and the end (exclusive).
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // floor/ceil of a bounded pixel count
pub fn window(total: usize, scroll_top: f64, viewport: f64) -> (usize, usize) {
    let top = (scroll_top.max(0.0) / ROW_PX).floor() as usize;
    let first = top.saturating_sub(OVERSCAN).min(total);
    let shown = (viewport.max(0.0) / ROW_PX).ceil() as usize + 2 * OVERSCAN;
    (first, (first + shown).min(total))
}

/// Body of `git/log` for one page.
#[must_use]
pub fn build_log(repo: RepoRef, path: Option<String>, author: Option<String>, offset: u32) -> GitLogRequest {
    GitLogRequest { repo, rev: None, path, author, offset, limit: PAGE }
}

/// Body of `git/diff/files` for the files of one commit.
#[must_use]
pub fn build_files(repo: RepoRef, rev: String) -> GitDiffFilesRequest {
    GitDiffFilesRequest { repo, scope: DiffScope::Commit { rev }, ignore_whitespace: None }
}

/// Body of `git/reset`. Only a hard reset sends `confirm: true`, from the dialog's confirm button.
#[must_use]
pub fn build_reset(repo: RepoRef, rev: String, mode: ResetMode, confirm: bool) -> GitResetRequest {
    GitResetRequest { repo, rev, mode, confirm }
}

/// Every reset opens the confirmation dialog, so the user sees the commits that would leave the branch.
#[must_use]
pub fn needs_dialog(mode: ResetMode) -> bool {
    matches!(mode, ResetMode::Soft | ResetMode::Mixed | ResetMode::Hard)
}
