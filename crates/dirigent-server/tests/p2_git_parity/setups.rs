//! Fixture states the parity rows start from. Each function runs with git commands on the fixture only.

use dirigent_git::testkit::FixtureRepo;

/// The README of the fixtures: twelve numbered lines.
fn readme() -> String {
    (1..=12).fold(String::new(), |mut out, i| {
        use std::fmt::Write as _;
        let _ = writeln!(out, "line {i}");
        out
    })
}

/// Replaces line `n` (1-based) of README.md.
pub fn edit(fx: &FixtureRepo, n: usize, text: &str) {
    let body = std::fs::read_to_string(fx.root().join("README.md")).expect("README");
    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
    lines[n - 1] = String::from(text);
    let out: String = lines.iter().fold(String::new(), |mut out, l| {
        out.push_str(l);
        out.push('\n');
        out
    });
    fx.write_bytes("README.md", out.as_bytes());
}

/// Stages everything and commits with `message`.
fn commit_all(fx: &FixtureRepo, message: &str) {
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", message]);
}

/// One commit `init` with README.md of twelve lines, on `main`.
pub fn base(fx: &FixtureRepo) {
    fx.write_bytes("README.md", readme().as_bytes());
    commit_all(fx, "init");
}

/// The base with line 3 edited and not staged.
pub fn unstaged_edit(fx: &FixtureRepo) {
    base(fx);
    edit(fx, 3, "edited three");
}

/// The base with line 3 edited and staged.
pub fn staged_edit(fx: &FixtureRepo) {
    unstaged_edit(fx);
    let _ = fx.git(&["add", "README.md"]);
}

/// Staged line 3, then a different line 5 in the work tree: index, work tree and HEAD all differ.
pub fn mixed_edit(fx: &FixtureRepo) {
    staged_edit(fx);
    edit(fx, 5, "edited five");
}

/// The base with a stash of line 3 named `wip`, and a clean work tree.
pub fn with_stash(fx: &FixtureRepo) {
    unstaged_edit(fx);
    let _ = fx.git(&["stash", "push", "-q", "-m", "wip"]);
}

/// Two commits: `init`, then `second` changing line 3; HEAD is `second`, the index is clean.
pub fn two_commits(fx: &FixtureRepo) {
    base(fx);
    edit(fx, 3, "second three");
    commit_all(fx, "second");
}

/// The base with branch `feat` at the same commit as `main`.
pub fn with_feature_branch(fx: &FixtureRepo) {
    base(fx);
    let _ = fx.git(&["branch", "feat"]);
}

/// The base with `feat` adding `src/b.rs`, and `main` changing line 3: diverged, no conflict.
pub fn diverged_clean(fx: &FixtureRepo) {
    base(fx);
    let _ = fx.git(&["checkout", "-q", "-b", "feat"]);
    fx.write_bytes("src/b.rs", b"pub fn b() {}\n");
    commit_all(fx, "feat b");
    let _ = fx.git(&["checkout", "-q", "main"]);
    edit(fx, 3, "main three");
    commit_all(fx, "main edit");
}

/// The base with line 2 changed differently on `feat` and on `main`: a conflict on merge.
pub fn diverged_conflict(fx: &FixtureRepo) {
    base(fx);
    let _ = fx.git(&["checkout", "-q", "-b", "feat"]);
    edit(fx, 2, "feat two");
    commit_all(fx, "feat two");
    let _ = fx.git(&["checkout", "-q", "main"]);
    edit(fx, 2, "main two");
    commit_all(fx, "main two");
}

/// Like `diverged_clean`, with HEAD on `feat`, ready to rebase onto `main`.
pub fn rebase_ready(fx: &FixtureRepo) {
    diverged_clean(fx);
    let _ = fx.git(&["checkout", "-q", "feat"]);
}

/// The base with a linked worktree on `wt-r` at the folder the runner gives.
pub fn with_worktree(fx: &FixtureRepo, wt: &str) {
    base(fx);
    let _ = fx.git(&["worktree", "add", "-q", "-b", "wt-r", wt]);
}

/// The base with the amend setup: `first` committed, then line 4 staged again.
pub fn amend_ready(fx: &FixtureRepo) {
    base(fx);
    edit(fx, 3, "edited three");
    commit_all(fx, "first");
    edit(fx, 4, "edited four");
    let _ = fx.git(&["add", "README.md"]);
}
