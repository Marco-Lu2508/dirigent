//! Fixture repositories built with the `git` CLI, for tests only.
//!
//! Every `git` call of the kit runs with a fixed identity, fixed dates and no user or system
//! configuration, so the same script yields the same object ids on every machine.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use tempfile::TempDir;

/// Counter that gives every commit a distinct, increasing date.
static CLOCK: AtomicU64 = AtomicU64::new(0);

/// A temporary repository with a fixed identity. Deleted when dropped.
#[derive(Debug)]
pub struct FixtureRepo {
    dir: TempDir,
}

/// Runs `git` with the kit's environment and returns the child's output.
pub(crate) fn raw_git(cwd: &Path, args: &[&str]) -> std::process::Output {
    // 2026-01-01T00:00:00Z is epoch 1767225600; each call moves the clock one minute forward.
    const EPOCH_2026: i64 = 1_767_225_600;
    let n = i64::try_from(CLOCK.fetch_add(1, Ordering::SeqCst)).unwrap_or(0);
    let when = format!("{} +0000", EPOCH_2026 + n * 60);
    Command::new("git")
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "T")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "T")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env("GIT_AUTHOR_DATE", &when)
        .env("GIT_COMMITTER_DATE", &when)
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("cannot run git: {e}"))
}

impl FixtureRepo {
    /// An empty repository on branch `main` with no commits.
    ///
    /// # Panics
    /// Panics when the temporary directory or `git init` fails; this is test-only code.
    #[must_use]
    pub fn new() -> FixtureRepo {
        let dir = TempDir::new().unwrap_or_else(|e| panic!("tempdir: {e}"));
        let repo = FixtureRepo { dir };
        let _ = repo.git(&["init", "-q", "--initial-branch=main"]);
        repo
    }

    /// The top-level directory of the repository (not canonicalised).
    #[must_use]
    pub fn root(&self) -> &Path {
        self.dir.path()
    }

    /// Runs `git <args>` in the repository and returns standard output.
    ///
    /// # Panics
    /// Panics with the command's standard error when git exits non-zero; this is the test oracle.
    #[must_use]
    pub fn git(&self, args: &[&str]) -> String {
        let out = raw_git(self.root(), args);
        assert!(out.status.success(), "git {args:?} failed: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Writes raw bytes to `rel` inside the work tree, creating parent directories.
    ///
    /// # Panics
    /// Panics when the file cannot be written.
    pub fn write_bytes(&self, rel: &str, bytes: &[u8]) {
        let path: PathBuf = self.root().join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("mkdir");
        }
        std::fs::write(path, bytes).expect("write fixture file");
    }

    /// Copies the whole directory, hooks and configuration included, into a new temporary repository.
    ///
    /// # Panics
    /// Panics when a file cannot be copied.
    #[must_use]
    pub fn twin(&self) -> FixtureRepo {
        let twin = FixtureRepo { dir: TempDir::new().expect("tempdir") };
        copy_tree(self.root(), twin.root());
        twin
    }

    /// Creates `refs/remotes/origin/<name>` pointing at `HEAD`.
    pub fn with_remote_branch(&self, name: &str) {
        let reference = format!("refs/remotes/origin/{name}");
        let _ = self.git(&["update-ref", reference.as_str(), "HEAD"]);
    }

    /// Adds a linked worktree on a new branch `branch` inside a sibling temporary directory.
    ///
    /// # Panics
    /// Panics when `git worktree add` fails.
    #[must_use]
    pub fn linked_worktree(&self, branch: &str) -> PathBuf {
        let parent = TempDir::new().expect("tempdir");
        let path = parent.path().join("wt");
        let target = path.to_string_lossy().into_owned();
        let _ = self.git(&["worktree", "add", "-q", "-b", branch, target.as_str()]);
        // Leak the parent directory on purpose: the worktree must outlive this call for the test.
        std::mem::forget(parent);
        path
    }
}

impl Default for FixtureRepo {
    fn default() -> Self {
        Self::new()
    }
}

impl FixtureRepo {
    /// The ENG-04 fixture. `other` changes `f.txt` line 2, deletes `g.txt` and edits `h.txt` line 1.
    /// `main` changes `f.txt` line 2 differently, edits `g.txt` and `h.txt` line 5. Then `git merge other`
    /// leaves `f.txt` (UU), `g.txt` (UD, deleted by them) and `h.txt` (clean merge).
    ///
    /// # Panics
    /// Panics when a fixture step fails.
    #[must_use]
    pub fn conflicted_merge() -> FixtureRepo {
        let repo = FixtureRepo::new();
        repo.write_bytes("f.txt", b"line1\nline2\nline3\nline4\nline5\n");
        repo.write_bytes("g.txt", b"g\n");
        repo.write_bytes("h.txt", b"h1\nh2\nh3\nh4\nh5\n");
        let _ = repo.git(&["add", "-A"]);
        let _ = repo.git(&["commit", "-q", "-m", "base"]);
        let _ = repo.git(&["checkout", "-q", "-b", "other"]);
        repo.write_bytes("f.txt", b"line1\nother2\nline3\nline4\nline5\n");
        let _ = repo.git(&["rm", "-q", "g.txt"]);
        repo.write_bytes("h.txt", b"h1 other\nh2\nh3\nh4\nh5\n");
        let _ = repo.git(&["add", "-A"]);
        let _ = repo.git(&["commit", "-q", "-m", "other"]);
        let _ = repo.git(&["checkout", "-q", "main"]);
        repo.write_bytes("f.txt", b"line1\nmain2\nline3\nline4\nline5\n");
        repo.write_bytes("g.txt", b"g main\n");
        repo.write_bytes("h.txt", b"h1\nh2\nh3\nh4\nh5 main\n");
        let _ = repo.git(&["add", "-A"]);
        let _ = repo.git(&["commit", "-q", "-m", "main"]);
        // Exit status 1 is the expected conflict; the merge result is what the fixture is for.
        let _ = raw_git(repo.root(), &["merge", "-q", "--no-edit", "other"]);
        repo
    }
}

/// Recursively copies `from` into the existing directory `to`.
fn copy_tree(from: &Path, to: &Path) {
    for entry in std::fs::read_dir(from).expect("read_dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        let kind = entry.file_type().expect("file_type");
        if kind.is_dir() {
            std::fs::create_dir_all(&target).expect("mkdir");
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("copy");
        }
    }
}
