//! Snapshot of a repository for the parity comparison: git's own status, refs, stashes, worktrees and every file.

use std::path::Path;

use dirigent_git::testkit::FixtureRepo;

/// What the parity rows compare. Commit ids are not compared (the server's commits carry the wall clock); trees are.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// `git status --porcelain=v2 -z`.
    pub status: String,
    /// `git symbolic-ref HEAD`.
    pub head: String,
    /// Every ref with the tree of the commit it points to.
    pub refs: Vec<String>,
    /// `git stash list`.
    pub stash: String,
    /// The worktree lines of `git worktree list --porcelain`, with the main folder and linked folders as placeholders.
    pub worktrees: Vec<String>,
    /// Every tracked and untracked file with its bytes; `None` when the tracked file is deleted.
    pub files: Vec<(String, Option<Vec<u8>>)>,
}

/// Takes the snapshot of `fx`.
pub fn snapshot(fx: &FixtureRepo) -> Snapshot {
    let root = std::fs::canonicalize(fx.root()).expect("canonical fixture").display().to_string();
    let refs = fx
        .git(&["for-each-ref", "--format=%(refname)"])
        .lines()
        .filter(|name| !name.is_empty())
        .map(|name| format!("{name} {}", fx.git(&["rev-parse", &format!("{name}^{{tree}}")]).trim()))
        .collect();
    let worktrees = fx
        .git(&["worktree", "list", "--porcelain"])
        .lines()
        .filter(|line| !line.starts_with("HEAD "))
        .map(|line| match line.strip_prefix("worktree ") {
            Some(path) if path == root => "worktree <ROOT>".to_owned(),
            Some(_) => "worktree <WT>".to_owned(),
            None => line.to_owned(),
        })
        .collect();
    let files = fx
        .git(&["ls-files", "-z", "--cached", "--others", "--exclude-standard"])
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| {
            let bytes = std::fs::read(Path::new(&root).join(path)).ok();
            (path.to_owned(), bytes)
        })
        .collect();
    Snapshot {
        status: fx.git(&["status", "--porcelain=v2", "-z"]),
        head: fx.git(&["symbolic-ref", "HEAD"]).trim().to_owned(),
        refs,
        stash: fx.git(&["stash", "list"]),
        worktrees,
        files,
    }
}
