//! Conflicted files: listing, the three-way model of one file and resolution.
//!
//! Stages come from `git ls-files -u -z`; the content of each stage is read with `git cat-file`. Resolution
//! writes the chosen text through a temporary file, renames it over the target and stages it with `git add`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_diff::merge3::{MergeError, MergeOptions, merge3};
use dirigent_types::git::OperationKind;
use dirigent_types::merge::{
    ConflictFile, ConflictKind, ConflictList, ConflictModel, ConflictSide, WholeFileReason,
};
use sha2::{Digest, Sha256};

use crate::error::GitError;
use crate::paths::{check_rel_path, check_rev};
use crate::repo::{Repo, args, confined_regular_file, read_spec, write_spec};

/// Largest stage or resolved text, in bytes.
const MAX_BLOB_BYTES: usize = 20 * 1024 * 1024;
/// Bytes inspected for a NUL byte when deciding whether a file is binary.
const BINARY_PROBE_BYTES: usize = 8 * 1024;
/// Most conflicted paths listed.
const MAX_CONFLICT_FILES: usize = 20_000;
/// Object id stood in for a missing stage in the token.
const ZERO_OID: &str = "0000000000000000000000000000000000000000";
/// Label of the common ancestor in conflict models.
const BASE_LABEL: &str = "base";

/// Counter that makes each temporary file name of this process unique.
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Object ids of the stages of one path: index 0 is stage 1 (base), 1 is stage 2 (ours), 2 is stage 3 (theirs).
#[derive(Debug, Default, Clone)]
struct Stages {
    oids: [Option<String>; 3],
}

impl Stages {
    /// The conflict kind implied by which stages are present.
    fn kind(&self) -> Result<ConflictKind, GitError> {
        let [s1, s2, s3] = self.oids.each_ref().map(Option::is_some);
        Ok(match (s1, s2, s3) {
            (true, true, true) => ConflictKind::BothModified,
            (false, true, true) => ConflictKind::BothAdded,
            (true, true, false) => ConflictKind::DeletedByThem,
            (true, false, true) => ConflictKind::DeletedByUs,
            (false, true, false) => ConflictKind::AddedByUs,
            (false, false, true) => ConflictKind::AddedByThem,
            (true, false, false) => ConflictKind::BothDeleted,
            (false, false, false) => return Err(GitError::Unsupported("path has no conflict stage".into())),
        })
    }

    /// Object id of stage index `index` (0-based), when present.
    fn oid(&self, index: usize) -> Option<&str> {
        self.oids[index].as_deref()
    }
}

/// Hex SHA-256 over the three stage object ids joined with `:`; a missing stage counts as 40 zeros.
fn token_of(stages: &Stages) -> String {
    let joined = (0..3).map(|i| stages.oid(i).unwrap_or(ZERO_OID)).collect::<Vec<_>>().join(":");
    Sha256::digest(joined.as_bytes()).iter().fold(String::with_capacity(64), |mut hex, b| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{b:02x}");
        hex
    })
}

/// Seven-character short form of an object id.
fn short(oid: &str) -> String {
    oid.chars().take(7).collect()
}

/// `InvalidInput` with `msg`.
fn invalid(msg: &str) -> GitError {
    GitError::InvalidInput(msg.to_string())
}

/// True when a NUL byte appears in the first 8 KiB of `bytes`.
fn is_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(BINARY_PROBE_BYTES)].contains(&0)
}

/// Reads a small text file of the git directory, trimmed; `None` when it is missing.
fn read_trimmed(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// Writes `bytes` to `target` through a temporary file in the same directory and renames it over the target.
/// `root` is the canonical work tree. A final symlink or a non-regular file at the target is refused; a symlink
/// is never followed.
fn write_text(root: &Path, target: &Path, bytes: &[u8]) -> Result<(), GitError> {
    let name = target.file_name().ok_or_else(|| invalid("path has no file name"))?;
    let parent = target.parent().ok_or_else(|| invalid("path has no parent"))?;
    let parent_real = std::fs::canonicalize(parent).map_err(|_| invalid("parent directory is missing"))?;
    if !parent_real.starts_with(root) {
        return Err(invalid("parent directory is outside the repository"));
    }
    match std::fs::symlink_metadata(target) {
        Ok(meta) if !meta.file_type().is_file() => return Err(invalid("target is not a regular file")),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(GitError::Io(e)),
    }
    let tmp = parent_real.join(format!(
        ".{}.dirigent-{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        TMP_COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut file| file.write_all(bytes));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(GitError::Io(e));
    }
    std::fs::rename(&tmp, parent_real.join(name)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

/// Content of one stage or of the work-tree file, as read for a model.
enum Loaded {
    /// The bytes, at most 20 MiB.
    Bytes(Vec<u8>),
    /// No such file or stage.
    Missing,
    /// Larger than the model limit.
    TooLarge,
}

/// Conflicted paths of the index with their stages, sorted by path.
async fn unmerged_stages(repo: &Repo) -> Result<BTreeMap<String, Stages>, GitError> {
    let raw = repo.out(&["ls-files", "-u", "-z"], read_spec(repo.runner())).await?;
    if raw.truncated {
        return Err(GitError::TooLarge);
    }
    let mut map: BTreeMap<String, Stages> = BTreeMap::new();
    for record in raw.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
        let text = String::from_utf8_lossy(record);
        let (meta, path) =
            text.split_once('\t').ok_or_else(|| GitError::Unsupported("bad ls-files record".into()))?;
        let mut fields = meta.split_whitespace();
        let (_mode, oid, stage) = (fields.next(), fields.next(), fields.next());
        let (Some(oid), Some(stage)) = (oid, stage) else {
            return Err(GitError::Unsupported("bad ls-files record".into()));
        };
        let index = match stage {
            "1" => 0,
            "2" => 1,
            "3" => 2,
            _ => return Err(GitError::Unsupported("unknown stage number".into())),
        };
        map.entry(path.to_string()).or_default().oids[index] = Some(oid.to_string());
    }
    Ok(map)
}

/// Trimmed stdout of a read-only command, or `None` when it exits non-zero.
async fn stdout_or_none(repo: &Repo, items: &[&str]) -> Option<String> {
    let raw = repo.runner().run(repo.root(), &args(items), read_spec(repo.runner())).await.ok()?;
    (raw.code == Some(0)).then(|| String::from_utf8_lossy(&raw.stdout).trim_end().to_string())
}

/// Reads one blob by object id, refusing anything over the limit before reading it.
async fn load_blob(repo: &Repo, oid: &str) -> Result<Loaded, GitError> {
    let size = repo.out(&["cat-file", "-s", oid], read_spec(repo.runner())).await?;
    let size: usize = String::from_utf8_lossy(&size.stdout)
        .trim()
        .parse()
        .map_err(|_| GitError::Unsupported("unreadable blob size".into()))?;
    if size > MAX_BLOB_BYTES {
        return Ok(Loaded::TooLarge);
    }
    let mut spec = read_spec(repo.runner());
    spec.max_stdout = MAX_BLOB_BYTES + 1;
    let raw = repo.runner().run(repo.root(), &args(&["cat-file", "blob", oid]), spec).await?;
    if raw.code != Some(0) {
        return Err(GitError::from_stderr("cat-file", raw.code, &raw.stderr));
    }
    if raw.truncated || raw.stdout.len() > MAX_BLOB_BYTES {
        return Ok(Loaded::TooLarge);
    }
    Ok(Loaded::Bytes(raw.stdout))
}

/// Reads the work-tree file `path`. A symlink or other non-regular file is `InvalidInput`; a missing file is
/// `Missing`. A path whose canonical target leaves the root (an intermediate symlink planted in the
/// repository) is refused by [`confined_regular_file`] instead of being read through.
fn load_work_tree(root: &Path, path: &str) -> Result<Loaded, GitError> {
    let full = match confined_regular_file(root, path) {
        Ok(full) => full,
        Err(GitError::Io(io)) if io.kind() == std::io::ErrorKind::NotFound => return Ok(Loaded::Missing),
        Err(err) => return Err(err),
    };
    let meta = std::fs::metadata(&full)?;
    if meta.len() > MAX_BLOB_BYTES as u64 {
        return Ok(Loaded::TooLarge);
    }
    Ok(Loaded::Bytes(std::fs::read(&full)?))
}

/// Loads the stage at `index`, or `Missing` when the stage is absent.
async fn load_stage(repo: &Repo, stages: &Stages, index: usize) -> Result<Loaded, GitError> {
    match stages.oid(index) {
        Some(oid) => load_blob(repo, oid).await,
        None => Ok(Loaded::Missing),
    }
}

/// Git directory of the repository, from `git rev-parse --absolute-git-dir`.
async fn git_dir(repo: &Repo) -> Result<std::path::PathBuf, GitError> {
    stdout_or_none(repo, &["rev-parse", "--absolute-git-dir"])
        .await
        .map(std::path::PathBuf::from)
        .ok_or_else(|| GitError::Unsupported("git directory unknown".into()))
}

/// Name git gives `rev` (`name-rev`), or the short object id of `rev`; `None` when `rev` does not resolve.
async fn label_of(repo: &Repo, rev: &str) -> Option<String> {
    check_rev(rev).ok()?;
    match stdout_or_none(repo, &["name-rev", "--name-only", "--no-undefined", rev]).await {
        Some(name) if !name.is_empty() => Some(name),
        _ => stdout_or_none(repo, &["rev-parse", "--verify", "-q", rev]).await.map(|oid| short(&oid)),
    }
}

/// Ours and theirs labels of the conflict markers. A merge names ours by the current branch and theirs by
/// `MERGE_HEAD`. A rebase swaps them as git does: ours is `onto`, theirs is the branch being applied.
async fn labels(repo: &Repo) -> Result<(String, String), GitError> {
    match repo.operation_state().await? {
        Some(OperationKind::Merge) => {
            let head = repo.head().await?;
            let ours =
                head.branch.or_else(|| head.oid.as_deref().map(short)).unwrap_or_else(|| "HEAD".into());
            let theirs = label_of(repo, "MERGE_HEAD").await.unwrap_or_else(|| "theirs".into());
            Ok((ours, theirs))
        }
        Some(OperationKind::Rebase) => {
            let dir = git_dir(repo).await?.join("rebase-merge");
            let ours = match read_trimmed(&dir.join("onto")).filter(|s| !s.is_empty()) {
                Some(onto) => label_of(repo, &onto).await.unwrap_or_else(|| "onto".into()),
                None => "onto".into(),
            };
            let theirs = read_trimmed(&dir.join("head-name"))
                .map(|name| name.strip_prefix("refs/heads/").unwrap_or(&name).to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "theirs".into());
            Ok((ours, theirs))
        }
        None => {
            let head = repo.head().await?;
            let ours =
                head.branch.or_else(|| head.oid.as_deref().map(short)).unwrap_or_else(|| "HEAD".into());
            Ok((ours, "theirs".into()))
        }
    }
}

impl Repo {
    /// Conflicted paths with their kinds, sorted by path, and the operation in progress.
    ///
    /// # Errors
    /// [`GitError::TooLarge`] above 20,000 paths; [`GitError::Unsupported`] for output git should not print;
    /// process errors otherwise.
    pub async fn conflicts(&self) -> Result<ConflictList, GitError> {
        let stages = unmerged_stages(self).await?;
        if stages.len() > MAX_CONFLICT_FILES {
            return Err(GitError::TooLarge);
        }
        let mut files = Vec::with_capacity(stages.len());
        for (path, found) in &stages {
            files.push(ConflictFile { path: path.clone(), kind: found.kind()? });
        }
        Ok(ConflictList { operation: self.operation_state().await?, files })
    }

    /// The three-way model of the unmerged file `path`, or the reason it can only be resolved whole.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `path` is not unmerged or is not a regular work-tree file;
    /// [`GitError::Io`] and process errors otherwise.
    pub async fn conflict_model(&self, path: &str) -> Result<ConflictModel, GitError> {
        check_rel_path(path)?;
        let stages =
            unmerged_stages(self).await?.remove(path).ok_or_else(|| invalid("path is not unmerged"))?;
        let kind = stages.kind()?;
        let token = token_of(&stages);
        let (ours_label, theirs_label) = labels(self).await?;
        let loaded = [
            load_stage(self, &stages, 0).await?,
            load_stage(self, &stages, 1).await?,
            load_stage(self, &stages, 2).await?,
        ];
        let work = load_work_tree(self.root(), path)?;
        let as_text = |l: &Loaded| match l {
            Loaded::Bytes(b) => std::str::from_utf8(b).ok().map(str::to_string),
            _ => None,
        };
        let ours_text = as_text(&loaded[1]).unwrap_or_default();
        let work_text = as_text(&work).unwrap_or_default();
        let whole = |reason: Option<WholeFileReason>| ConflictModel {
            path: path.to_string(),
            kind,
            token: token.clone(),
            ours_label: ours_label.clone(),
            theirs_label: theirs_label.clone(),
            base_label: BASE_LABEL.to_string(),
            crlf: ours_text.contains("\r\n") || work_text.contains("\r\n"),
            final_newline: ours_text.ends_with('\n'),
            whole_file_only: reason,
            model: None,
        };
        if matches!(kind, ConflictKind::DeletedByUs | ConflictKind::DeletedByThem) {
            return Ok(whole(Some(WholeFileReason::DeleteConflict)));
        }
        let mut texts = [""; 3];
        for (i, l) in loaded.iter().enumerate() {
            match l {
                Loaded::Missing => {}
                Loaded::TooLarge => return Ok(whole(Some(WholeFileReason::TooLarge))),
                Loaded::Bytes(b) => {
                    if is_binary(b) {
                        return Ok(whole(Some(WholeFileReason::Binary)));
                    }
                    match std::str::from_utf8(b) {
                        Ok(t) => texts[i] = t,
                        Err(_) => return Ok(whole(Some(WholeFileReason::NotUtf8))),
                    }
                }
            }
        }
        let [base, ours, theirs] = texts;
        match merge3(base, ours, theirs, &MergeOptions::default()) {
            Ok(model) => {
                let mut out = whole(None);
                out.model = Some(model);
                Ok(out)
            }
            Err(MergeError::TooLarge) => Ok(whole(Some(WholeFileReason::TooLarge))),
            Err(MergeError::Binary) => Ok(whole(Some(WholeFileReason::Binary))),
        }
    }

    /// Writes `text` as the resolution of the unmerged file `path` and stages it.
    ///
    /// `token` must equal the token of [`Repo::conflict_model`]; a stale token changes nothing.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] for a path that is not unmerged, a text over 20 MiB or with a NUL byte, or a target
    /// that is a symlink or other non-regular file; [`GitError::Conflict`] when the token is stale.
    pub async fn resolve(&self, path: &str, text: &str, token: &str) -> Result<(), GitError> {
        check_rel_path(path)?;
        if text.len() > MAX_BLOB_BYTES || text.as_bytes().contains(&0) {
            return Err(invalid("text is too large or contains NUL"));
        }
        let stages =
            unmerged_stages(self).await?.remove(path).ok_or_else(|| invalid("path is not unmerged"))?;
        if token_of(&stages) != token {
            return Err(GitError::Conflict("the conflict changed".into()));
        }
        write_text(self.root(), &self.root().join(path), text.as_bytes())?;
        self.out(&["add", "--", path], write_spec(self.runner())).await?;
        Ok(())
    }

    /// Takes one side of the unmerged file `path` as a whole: `git checkout --ours|--theirs` then `git add`,
    /// or `git rm` when that side deleted the file or the side is `Delete`.
    ///
    /// # Errors
    /// [`GitError::InvalidInput`] when `path` is not unmerged; process errors of the git calls.
    pub async fn resolve_side(&self, path: &str, side: ConflictSide) -> Result<(), GitError> {
        check_rel_path(path)?;
        let stages =
            unmerged_stages(self).await?.remove(path).ok_or_else(|| invalid("path is not unmerged"))?;
        let kind = stages.kind()?;
        let removes = match side {
            ConflictSide::Delete => true,
            ConflictSide::Ours => kind == ConflictKind::DeletedByUs,
            ConflictSide::Theirs => kind == ConflictKind::DeletedByThem,
        };
        if removes {
            self.out(&["rm", "-q", "--", path], write_spec(self.runner())).await?;
            return Ok(());
        }
        let flag = if side == ConflictSide::Ours { "--ours" } else { "--theirs" };
        self.out(&["checkout", flag, "--", path], write_spec(self.runner())).await?;
        self.out(&["add", "--", path], write_spec(self.runner())).await?;
        Ok(())
    }
}
