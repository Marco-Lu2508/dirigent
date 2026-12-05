//! GIT34 end-to-end proof: the ENG-02/03/04 workflow as one scripted session over the real listener.
//! Steps are split across modules under `p2_git_e2e/`; each step checks the server against the git CLI.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

#[allow(dead_code)] // this binary uses the server and fixture helpers of git_support
mod git_support;
mod support;

#[path = "p2_git_e2e/helpers.rs"]
mod helpers;
#[path = "p2_git_e2e/merge.rs"]
mod merge;
#[path = "p2_git_e2e/stage.rs"]
mod stage;
#[path = "p2_git_e2e/worktree.rs"]
mod worktree;

use helpers::Session;

/// The whole session. Steps 1 to 8 run in order on one server; each step builds on the state of the one before.
#[tokio::test]
async fn eng_02_03_04_workflow_end_to_end() {
    let mut s = Session::start().await;

    // Step 1: a clean status, then a new file and an edit; the status shows both.
    stage::step1_status_after_writes(&mut s).await;
    // Steps 2 and 3: diffs, then a partial stage and commit checked against the CLI.
    stage::step2_diffs(&s).await;
    stage::step3_stage_and_commit(&s).await;
    // Steps 4 and 5: a conflicting merge resolved through the conflict routes, checked against a CLI twin.
    let twin = merge::step4_conflicting_merge(&s).await;
    merge::step5_resolve_and_continue(&s, twin).await;
    // Steps 6 and 7: a worktree session, then stash around a checkout.
    worktree::step6_worktree_lifecycle(&s).await;
    worktree::step7_stash_round_trip(&s).await;

    // Step 8: the repository is consistent and clean.
    let fsck = std::process::Command::new("git")
        .current_dir(s.fx().root())
        .args(["fsck", "--strict"])
        .output()
        .expect("git fsck");
    assert!(fsck.status.success(), "git fsck --strict: {}", String::from_utf8_lossy(&fsck.stderr));
    assert_eq!(helpers::porcelain(s.fx()), "", "git status --porcelain=v2 is empty at the end");
}
