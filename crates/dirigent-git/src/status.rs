//! Repository status: parsing of `git status --porcelain=v2` output.

use dirigent_types::git::{HeadInfo, RepoStatus, StatusEntry};
use dirigent_types::{ConflictKind, FileStatus};

use crate::error::GitError;
use crate::repo::{Repo, read_spec};

/// Most entries one status reports. A longer list is cut and marked `truncated`.
pub const MAX_STATUS_ENTRIES: usize = 20_000;

/// How untracked files are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UntrackedMode {
    /// An untracked directory is listed once, with a trailing slash (`-unormal`).
    #[default]
    Normal,
    /// Every untracked file is listed (`-uall`).
    All,
}

impl Repo {
    /// Status of the work tree and the index, read with `git status --porcelain=v2 --branch -z`.
    ///
    /// The result has no operation (the server fills it from `operation_state`) and revision 0
    /// (the server sets it).
    ///
    /// # Errors
    /// Process errors of the runner, [`GitError::TooLarge`] when the output exceeds the output cap,
    /// or the malformed-output error of [`parse_status_v2`].
    pub async fn status(&self, untracked: UntrackedMode) -> Result<RepoStatus, GitError> {
        let flag = match untracked {
            UntrackedMode::Normal => "-unormal",
            UntrackedMode::All => "-uall",
        };
        let raw =
            self.out(&["status", "--porcelain=v2", "--branch", "-z", flag], read_spec(&self.runner)).await?;
        if raw.truncated {
            return Err(GitError::TooLarge);
        }
        let mut status = parse_status_v2(&raw.stdout)?;
        status.root = self.root().to_string_lossy().into_owned();
        Ok(status)
    }
}

/// Parses the NUL-separated output of `git status --porcelain=v2 --branch -z`.
///
/// `root` is left empty and `revision` 0 for the caller to fill. Entries are sorted by path (bytewise)
/// and cut to [`MAX_STATUS_ENTRIES`]. Paths that are not UTF-8 are converted with
/// `String::from_utf8_lossy`. Ignored entries (`!`) are skipped.
///
/// # Errors
/// [`GitError::Failed`] when a record is malformed, a branch header is missing, or the output does
/// not end with a NUL byte. It never panics, whatever the bytes.
pub fn parse_status_v2(bytes: &[u8]) -> Result<RepoStatus, GitError> {
    let records: Vec<&[u8]> = bytes.split(|&b| b == 0).collect();
    let (last, body) = records.split_last().ok_or_else(malformed)?;
    if !last.is_empty() {
        return Err(malformed());
    }
    let mut header = Header::default();
    let mut entries = Vec::new();
    let mut i = 0;
    while let Some(rec) = body.get(i) {
        i += 1;
        match rec.first().copied() {
            Some(b'#') => header.line(rec)?,
            Some(b'1') => entries.push(ordinary(rec)?),
            Some(b'2') => {
                let orig = body.get(i).ok_or_else(malformed)?;
                i += 1;
                entries.push(renamed(rec, orig)?);
            }
            Some(b'u') => entries.push(unmerged(rec)?),
            Some(b'?') => entries.push(untracked(rec)?),
            Some(b'!') => {}
            _ => return Err(malformed()),
        }
    }
    let head = header.finish()?;
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    let truncated = entries.len() > MAX_STATUS_ENTRIES;
    entries.truncate(MAX_STATUS_ENTRIES);
    Ok(RepoStatus { root: String::new(), head, entries, operation: None, truncated, revision: 0 })
}

/// The `#` header lines: `branch.oid`, `branch.head`, `branch.upstream`, `branch.ab`.
#[derive(Default)]
struct Header {
    /// Set by `branch.oid`.
    oid: Option<OidState>,
    /// `None` until `branch.head` is seen.
    head: Option<HeadName>,
    upstream: Option<String>,
    ab: Option<(u32, u32)>,
}

/// The value of `branch.oid`: an object id, or `(initial)` on an unborn branch.
enum OidState {
    /// A commit id.
    Known(String),
    /// No commit yet.
    Initial,
}

/// The value of `branch.head`.
enum HeadName {
    /// A named branch.
    Branch(String),
    /// `(detached)`.
    Detached,
    /// `(unknown)`: no branch name is reported.
    Unknown,
}

impl Header {
    /// Reads one `# key value` line. Unknown keys are ignored.
    fn line(&mut self, rec: &[u8]) -> Result<(), GitError> {
        let text = String::from_utf8_lossy(rec);
        let mut it = text.splitn(3, ' ');
        if it.next() != Some("#") {
            return Err(malformed());
        }
        let key = it.next().ok_or_else(malformed)?;
        let value = it.next().ok_or_else(malformed)?;
        match key {
            "branch.oid" => {
                self.oid = Some(match value {
                    "(initial)" => OidState::Initial,
                    id => OidState::Known(id.to_string()),
                });
            }
            "branch.head" => {
                self.head = Some(match value {
                    "(detached)" => HeadName::Detached,
                    "(unknown)" => HeadName::Unknown,
                    name => HeadName::Branch(name.to_string()),
                });
            }
            "branch.upstream" => self.upstream = Some(value.to_string()),
            "branch.ab" => self.ab = Some(parse_ab(value)?),
            _ => {}
        }
        Ok(())
    }

    /// The `HeadInfo`; both `branch.oid` and `branch.head` must have been seen.
    fn finish(self) -> Result<HeadInfo, GitError> {
        let (Some(oid), Some(head)) = (self.oid, self.head) else {
            return Err(malformed());
        };
        let (oid, unborn) = match oid {
            OidState::Known(id) => (Some(id), false),
            OidState::Initial => (None, true),
        };
        let (branch, detached) = match head {
            HeadName::Branch(name) => (Some(name), false),
            HeadName::Detached => (None, true),
            HeadName::Unknown => (None, false),
        };
        Ok(HeadInfo {
            branch,
            oid,
            detached,
            unborn,
            upstream: self.upstream,
            ahead: self.ab.map(|(ahead, _)| ahead),
            behind: self.ab.map(|(_, behind)| behind),
        })
    }
}

/// Parses `+<ahead> -<behind>`.
fn parse_ab(value: &str) -> Result<(u32, u32), GitError> {
    let mut it = value.split(' ');
    let ahead = it.next().and_then(|s| s.strip_prefix('+')).and_then(|s| s.parse().ok());
    let behind = it.next().and_then(|s| s.strip_prefix('-')).and_then(|s| s.parse().ok());
    match (ahead, behind) {
        (Some(a), Some(b)) => Ok((a, b)),
        _ => Err(malformed()),
    }
}

/// Splits a record into its `n` space-separated fields; the last field keeps any spaces.
fn fields(rec: &[u8], n: usize) -> Result<Vec<&[u8]>, GitError> {
    if rec.get(1) != Some(&b' ') {
        return Err(malformed());
    }
    let parts: Vec<&[u8]> = rec.splitn(n, |&b| b == b' ').collect();
    if parts.len() != n {
        return Err(malformed());
    }
    Ok(parts)
}

/// `1 XY sub mH mI mW hH hI path`.
fn ordinary(rec: &[u8]) -> Result<StatusEntry, GitError> {
    let parts = fields(rec, 9)?;
    let (xy, path) = (parts[1], parts[8]);
    let (index, worktree) = xy_status(xy)?;
    Ok(entry(path_of(path)?, None, index, worktree, None, false))
}

/// `2 XY sub mH mI mW hH hI Rscore path`, followed by a record holding the original path.
fn renamed(rec: &[u8], orig: &[u8]) -> Result<StatusEntry, GitError> {
    let parts = fields(rec, 10)?;
    let (xy, path) = (parts[1], parts[9]);
    let (index, worktree) = xy_status(xy)?;
    Ok(entry(path_of(path)?, Some(path_of(orig)?), index, worktree, None, false))
}

/// `u XY sub m1 m2 m3 mW h1 h2 h3 path`, an unmerged path.
fn unmerged(rec: &[u8]) -> Result<StatusEntry, GitError> {
    let parts = fields(rec, 11)?;
    let (xy, path) = (parts[1], parts[10]);
    let kind = conflict_kind(xy)?;
    Ok(entry(path_of(path)?, None, None, None, Some(kind), false))
}

/// `? path`, an untracked path.
fn untracked(rec: &[u8]) -> Result<StatusEntry, GitError> {
    let path = rec.strip_prefix(b"? ").ok_or_else(malformed)?;
    Ok(entry(path_of(path)?, None, None, None, None, true))
}

/// Index and worktree change of a two-letter `XY` code; `.` means no change.
fn xy_status(xy: &[u8]) -> Result<(Option<FileStatus>, Option<FileStatus>), GitError> {
    match xy {
        [x, y] => Ok((change(*x)?, change(*y)?)),
        _ => Err(malformed()),
    }
}

/// One status letter. `M`, `A`, `D`, `R`, `C`, `T` map to their kinds; `.` means no change.
fn change(c: u8) -> Result<Option<FileStatus>, GitError> {
    Ok(match c {
        b'.' => None,
        b'M' => Some(FileStatus::Modified),
        b'A' => Some(FileStatus::Added),
        b'D' => Some(FileStatus::Deleted),
        b'R' => Some(FileStatus::Renamed),
        b'C' => Some(FileStatus::Copied),
        b'T' => Some(FileStatus::TypeChanged),
        _ => return Err(malformed()),
    })
}

/// Conflict kind of an unmerged `XY` code. `DU` is deleted by us, `UD` deleted by them.
fn conflict_kind(xy: &[u8]) -> Result<ConflictKind, GitError> {
    Ok(match xy {
        b"UU" => ConflictKind::BothModified,
        b"AA" => ConflictKind::BothAdded,
        b"DD" => ConflictKind::BothDeleted,
        b"AU" => ConflictKind::AddedByUs,
        b"UA" => ConflictKind::AddedByThem,
        b"DU" => ConflictKind::DeletedByUs,
        b"UD" => ConflictKind::DeletedByThem,
        _ => return Err(malformed()),
    })
}

/// A path as text; an empty path is malformed.
fn path_of(bytes: &[u8]) -> Result<String, GitError> {
    if bytes.is_empty() {
        return Err(malformed());
    }
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

fn entry(
    path: String,
    orig_path: Option<String>,
    index: Option<FileStatus>,
    worktree: Option<FileStatus>,
    conflict: Option<ConflictKind>,
    untracked: bool,
) -> StatusEntry {
    StatusEntry { path, orig_path, index, worktree, conflict, untracked }
}

fn malformed() -> GitError {
    GitError::Failed {
        command: "status --porcelain=v2".into(),
        code: None,
        stderr: "malformed status output".into(),
    }
}
