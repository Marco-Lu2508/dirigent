//! Steps 1 to 3 of the end-to-end script: status after the writes, the diffs, and a partial stage and commit.

use std::time::Duration;

use dirigent_diff::layout::{RowView, window_rows};
use dirigent_protocol::routes;
use dirigent_types::{DiffViewMode, FileStatus};
use serde_json::json;

use super::helpers::{Session, readme, save};

/// Step 1: a clean status, then a new file and an edit. The status shows an untracked entry and a modified entry.
/// The watcher publishes a `GlobalEvent::Git` only after a git command ran, so no event arrives after the writes.
pub async fn step1_status_after_writes(s: &mut Session) {
    let before = s.status().await;
    assert!(before.entries.is_empty(), "clean at the start: {:?}", before.entries);

    let mut events = s.server.events().await;
    save(s.fx(), "src/a.rs", "pub fn a() {}\n");
    let edited: String =
        readme().replace("line 1\n", "line 1 edited\n").replace("line 12\n", "line 12 edited\n");
    save(s.fx(), "README.md", &edited);
    let early = crate::git_support::collect_git(&mut events, Duration::from_secs(3)).await;
    assert!(early.is_empty(), "no git event before a git command ran: {early:?}");

    let status = s.status().await;
    let a = status.entries.iter().find(|e| e.path == "src/a.rs").expect("src/a.rs listed");
    assert!(a.untracked, "src/a.rs is untracked");
    let readme_entry = status.entries.iter().find(|e| e.path == "README.md").expect("README.md listed");
    assert_eq!(readme_entry.worktree, Some(FileStatus::Modified), "README.md is modified in the work tree");
    assert_eq!(status.entries.len(), 2, "exactly two entries: {:?}", status.entries);
}

/// Step 2: `git/diff/files` and `git/diff/file` for both files, and the first rows of the view of README.md.
pub async fn step2_diffs(s: &Session) {
    let files = s.diff_files(json!({ "type": "work_tree" })).await;
    let paths: Vec<&str> = files.files.iter().map(|f| f.path.as_str()).collect();
    assert!(paths.contains(&"README.md"), "README.md in the work-tree diff: {paths:?}");

    let file = s.diff_file("README.md", json!({ "type": "work_tree" })).await;
    assert_eq!(file.hunks.len(), 2, "two hunks, one per edited line");
    let rows = window_rows(&file, DiffViewMode::Split, 0, 3, false);
    assert!(matches!(rows.first(), Some(RowView::HunkHeader { .. })), "the view starts with a hunk header");
}

/// Step 3: stage `src/a.rs`, stage the first hunk of `README.md`, commit. The CLI shows exactly those changes;
/// the second hunk stays unstaged.
pub async fn step3_stage_and_commit(s: &Session) {
    let _ = s.ok(routes::GIT_STAGE, json!({ "repo": s.repo(), "paths": ["src/a.rs"] })).await;
    let file = s.diff_file("README.md", json!({ "type": "work_tree" })).await;
    let token = file.token.clone();
    let _ = s
        .ok(
            routes::GIT_STAGE_HUNKS,
            json!({
                "repo": s.repo(),
                "scope": { "type": "work_tree" },
                "path": "README.md",
                "token": token,
                "hunks": [file.hunks[0].id],
            }),
        )
        .await;

    // Commit the index as it is: src/a.rs and the first README hunk. The second hunk stays unstaged.
    let commit = s
        .ok(routes::GIT_COMMIT, json!({ "repo": s.repo(), "message": "feat: add a and first README line" }))
        .await;
    assert_eq!(commit["committed_files"], 2, "two files committed: {commit}");
    let names = s.fx().git(&["show", "--name-only", "--format=", "HEAD"]);
    assert_eq!(names.lines().collect::<Vec<_>>(), vec!["README.md", "src/a.rs"], "committed files");
    assert_eq!(
        s.fx().git(&["log", "-1", "--format=%s"]).trim(),
        "feat: add a and first README line",
        "commit message"
    );

    let entries = commit["status"]["entries"].as_array().expect("entries");
    assert!(entries.iter().all(|e| e["path"] != "src/a.rs"), "src/a.rs is gone from the status: {commit}");
    let readme = entries.iter().find(|e| e["path"] == "README.md").expect("README.md in the status");
    assert!(readme["index"].is_null(), "nothing of README.md stays staged: {readme}");
    assert!(!readme["worktree"].is_null(), "the second hunk stays unstaged: {readme}");
    assert_eq!(s.fx().git(&["diff", "--numstat"]).trim(), "1\t1\tREADME.md", "one hunk unstaged");
    assert_eq!(
        s.fx().git(&["diff", "--cached", "--name-only"]).trim(),
        "",
        "index is clean after the commit"
    );
}
