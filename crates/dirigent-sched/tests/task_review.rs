//! Acceptance tests 1 to 9 of CO9 (approve, reject, answer) plus the restart test of the prompt persistence and two
//! tests with the real `GitMerge`. Test 13 of the section is a mutation and was NOT run: fast mode skips mutations.
//!
//! One deviation from the section text: the `InvalidTransition` of test 3 names its event in lower case
//! (`approve`), as `TaskEvent::name` does everywhere else.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_merge.rs"]
mod fake_merge;
#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/task_world.rs"]
mod task_world;

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use dirigent_git::{GitConfig, runner::GitRunner};
use dirigent_sched::error::OrchError;
use dirigent_sched::tasks::{GitMerge, MergeOutcome, MergePort};
use dirigent_types::git::GitAuthor;
use dirigent_types::{
    Actor, QuestionId, QuestionKind, QuestionRequest, QuestionResolution, SessionEventKind, SessionId,
    TaskState, TranscriptItem,
};
use fake_merge::{FakeMerge, RecSpawner, review_service, to_needs_input, to_review};
use task_world::{World, user};

fn session_actor() -> Actor {
    Actor::Session(SessionId::new("s-agent"))
}

fn count(world: &World, action: &str) -> usize {
    world.audit().iter().filter(|row| row.0 == action).count()
}

/// 1: the merge is called once with target `main` and the task branch of the run; the task is `approved`, one audit row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approve_merges_task_branch_into_base() {
    let world = World::new();
    let merge = FakeMerge::clean();
    let (service, _) = review_service(&world, Some(merge.clone() as Arc<dyn MergePort>));
    let (task, run) = to_review(&world, &service).await;
    let outcome = service.approve(&task, user()).await.expect("approve");
    assert_eq!(outcome, MergeOutcome::Clean);
    let calls = merge.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].1, "main");
    assert_eq!(calls[0].2, format!("dirigent/task/{}-{}", task.as_str(), run.as_str()));
    assert_eq!(calls[0].0, std::fs::canonicalize(world.repo.root()).expect("repo"));
    assert_eq!(world.state(&task), TaskState::Approved);
    let rows: Vec<_> = world.audit().into_iter().filter(|row| row.0 == "approved").collect();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].1.as_str(), rows[0].2.as_str(), rows[0].3.as_str()), ("user", "u1", task.as_str()));
}

/// 2: a session may not approve: `Forbidden`, no merge, still `review`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approve_by_session_is_forbidden() {
    let world = World::new();
    let merge = FakeMerge::clean();
    let (service, _) = review_service(&world, Some(merge.clone() as Arc<dyn MergePort>));
    let (task, _) = to_review(&world, &service).await;
    assert_eq!(service.approve(&task, session_actor()).await.unwrap_err(), OrchError::Forbidden);
    assert_eq!(service.approve(&task, Actor::System).await.unwrap_err(), OrchError::Forbidden);
    assert_eq!(merge.calls().len(), 0);
    assert_eq!(world.state(&task), TaskState::Review);
}

/// 3: a task that is not in `review` cannot be approved, and nothing is merged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approve_needs_review_state() {
    let world = World::new();
    let merge = FakeMerge::clean();
    let (service, _) = review_service(&world, Some(merge.clone() as Arc<dyn MergePort>));
    let task = service.create(world.draft("still running"), user()).await.expect("create");
    service.run(&task, user()).await.expect("run");
    let error = service.approve(&task, user()).await.unwrap_err();
    assert_eq!(
        error,
        OrchError::InvalidTransition { from: "running".to_owned(), event: "approve".to_owned() }
    );
    assert_eq!(merge.calls().len(), 0);
    assert_eq!(world.state(&task), TaskState::Running);
}

/// 4: conflicts come back as the outcome; the task stays in `review`; no `approved` audit row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approve_with_conflicts_keeps_review() {
    let world = World::new();
    let merge = FakeMerge::conflicts(&["out.txt"]);
    let (service, _) = review_service(&world, Some(merge.clone() as Arc<dyn MergePort>));
    let (task, _) = to_review(&world, &service).await;
    let outcome = service.approve(&task, user()).await.expect("approve");
    assert_eq!(outcome, MergeOutcome::Conflicts(vec!["out.txt".to_owned()]));
    assert_eq!(merge.calls().len(), 1);
    assert_eq!(world.state(&task), TaskState::Review);
    assert_eq!(count(&world, "approved"), 0);
}

/// Without a merge port approve refuses and changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn approve_without_merge_port_is_refused() {
    let world = World::new();
    let (service, _) = review_service(&world, None);
    let (task, _) = to_review(&world, &service).await;
    assert_eq!(service.approve(&task, user()).await.unwrap_err(), OrchError::NotAllowed);
    assert_eq!(world.state(&task), TaskState::Review);
}

/// 5: reject removes the worktree and the branch, the task is `rejected`, one audit row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reject_removes_worktree_and_branch() {
    let world = World::new();
    let (service, _) = review_service(&world, None);
    let (task, run) = to_review(&world, &service).await;
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    assert!(Path::new(&row.worktree_path).join("README.md").is_file());
    assert_eq!(world.repo.git(&["branch", "--list", "dirigent/*"]).trim(), format!("+ {}", row.branch));
    let session = session_actor();
    assert_eq!(service.reject(&task, session).await.unwrap_err(), OrchError::Forbidden);
    assert_eq!(world.state(&task), TaskState::Review);
    service.reject(&task, user()).await.expect("reject");
    assert!(!Path::new(&row.worktree_path).exists());
    assert_eq!(world.repo.git(&["branch", "--list", "dirigent/*"]), "");
    assert_eq!(world.state(&task), TaskState::Rejected);
    assert_eq!(count(&world, "rejected"), 1);
    assert_eq!(world.main_status(), "");
}

/// 6: a symlink in the task directory and one in the worktree are unlinked, never followed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reject_does_not_follow_symlinks() {
    let world = World::new();
    let (service, _) = review_service(&world, None);
    let (task, run) = to_review(&world, &service).await;
    let outside = world.dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("precious.txt"), "keep").expect("file");
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    let task_dir = world.home.join("tasks").join(task.as_str());
    std::os::unix::fs::symlink(&outside, task_dir.join("link")).expect("task dir link");
    std::os::unix::fs::symlink(&outside, Path::new(&row.worktree_path).join("escape"))
        .expect("worktree link");
    service.reject(&task, user()).await.expect("reject");
    assert!(outside.join("precious.txt").is_file());
    assert!(!task_dir.exists());
    assert_eq!(world.state(&task), TaskState::Rejected);
}

fn open_question(id: &str) -> SessionEventKind {
    SessionEventKind::ItemAdded(TranscriptItem::Question(QuestionRequest {
        id: QuestionId::new(id),
        message: "which one?".to_owned(),
        kind: QuestionKind::Text,
        resolution: None,
    }))
}

/// 7: the answer reaches the session once, the task is `running` again, the audit entry holds no answer text.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answer_reaches_the_session() {
    let world = World::new();
    let (service, spawner) = review_service(&world, None);
    let (task, session) = to_needs_input(&world, &service).await;
    let resolution = QuestionResolution::Answered { answers: vec!["option-two-secret".to_owned()] };
    service.answer(&task, QuestionId::new("q1"), resolution.clone(), user()).await.expect("answer");
    assert_eq!(spawner.answered(), vec![(session, QuestionId::new("q1"), resolution)]);
    assert_eq!(world.state(&task), TaskState::Running);
    let rows: Vec<_> = world.audit().into_iter().filter(|row| row.0 == "answered").collect();
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].4.to_string().contains("option-two-secret"));
    assert_eq!(count(&world, "dismissed"), 0);
}

/// 8: a dismissal reaches the session as given; audit `dismissed`; no error.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dismissal_reaches_the_session() {
    let world = World::new();
    let (service, spawner) = review_service(&world, None);
    let (task, _) = to_needs_input(&world, &service).await;
    service
        .answer(&task, QuestionId::new("q1"), QuestionResolution::Declined, user())
        .await
        .expect("dismiss");
    assert_eq!(spawner.answered()[0].2, QuestionResolution::Declined);
    assert_eq!(world.state(&task), TaskState::Running);
    assert_eq!(count(&world, "dismissed"), 1);
    assert_eq!(count(&world, "answered"), 0);
}

/// 9: an unknown request, a request of another session, a session actor: nothing reaches the spawner.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn answer_refuses_foreign_requests() {
    let world = World::new();
    let (service, spawner) = review_service(&world, None);
    let (task, _) = to_needs_input(&world, &service).await;
    let other = service.create(world.draft("other task"), user()).await.expect("create");
    service.run(&other, user()).await.expect("run other");
    world
        .store
        .append_events(&world.child(2), &[open_question("q2")])
        .expect("question of the other session");
    let answer = || QuestionResolution::Answered { answers: vec!["x".to_owned()] };
    for unknown in ["q9", "q2"] {
        let error = service.answer(&task, QuestionId::new(unknown), answer(), user()).await.unwrap_err();
        assert_eq!(error, OrchError::NotFound, "{unknown}");
    }
    let by_session = service.answer(&task, QuestionId::new("q1"), answer(), session_actor()).await;
    assert_eq!(by_session.unwrap_err(), OrchError::Forbidden);
    assert_eq!(spawner.answered().len(), 0);
    assert_eq!(world.state(&task), TaskState::NeedsInput);
}

/// A session that refuses the answer leaves the task in `needs_input` and writes no audit row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn failed_answer_returns_to_needs_input() {
    let world = World::new();
    let (service, spawner): (_, RecSpawner) = review_service(&world, None);
    let (task, _) = to_needs_input(&world, &service).await;
    *spawner.fail_answer.lock().expect("lock") = true;
    let resolution = QuestionResolution::Answered { answers: vec!["x".to_owned()] };
    let error = service.answer(&task, QuestionId::new("q1"), resolution, user()).await.unwrap_err();
    assert!(matches!(error, OrchError::Spawn(_)), "{error:?}");
    assert_eq!(world.state(&task), TaskState::NeedsInput);
    assert_eq!(count(&world, "answered"), 0);
}

/// The prompt lives in the store: a second service over the same store (a restart) runs the task; the audit log
/// never holds the prompt; an oversized prompt is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn run_works_after_a_restart() {
    let world = World::new();
    let task = {
        let (first, _) = review_service(&world, None);
        first.create(world.draft("survives restart"), user()).await.expect("create")
    };
    let stored = world.store.orch().task_row(&task).expect("read").expect("row");
    assert_eq!(stored.prompt, "write out.txt");
    let (second, _) = review_service(&world, None);
    second.run(&task, user()).await.expect("run after restart");
    assert_eq!(world.state(&task), TaskState::Running);
    let spawns = world.spawner.inner.spawns();
    assert_eq!(spawns[0].prompt, "write out.txt");
    for row in world.audit() {
        assert!(!row.4.to_string().contains("write out.txt"), "{row:?}");
    }
    let mut big = world.draft("too big");
    big.prompt = "x".repeat(32 * 1024 + 1);
    assert_eq!(second.create(big, user()).await.unwrap_err(), OrchError::NotAllowed);
}

fn git_in(dir: &str, args: &[&str]) {
    let status = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .expect("git runs");
    assert!(status.success(), "git {args:?}");
}

fn real_merge(world: &World) -> Arc<dyn MergePort> {
    let runner =
        GitRunner::new(GitConfig { home: world.dir.path().join("merge-home"), ..GitConfig::default() });
    let author = GitAuthor { name: "T".to_owned(), email: "t@example.invalid".to_owned() };
    Arc::new(GitMerge::new(runner).with_author(author))
}

/// The real engine: the committed work of the task lands in `main`, and the task is `approved`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_merge_lands_the_work_in_main() {
    let world = World::new();
    let (service, _) = review_service(&world, Some(real_merge(&world)));
    let (task, run) = to_review(&world, &service).await;
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    git_in(&row.worktree_path, &["add", "-A"]);
    git_in(&row.worktree_path, &["commit", "-q", "-m", "agent work"]);
    assert!(!world.repo.root().join("out.txt").exists());
    assert_eq!(service.approve(&task, user()).await.expect("approve"), MergeOutcome::Clean);
    assert!(world.repo.root().join("out.txt").is_file());
    assert_eq!(world.state(&task), TaskState::Approved);
    assert_eq!(world.main_status(), "");
}

/// The real engine: a conflict is reported, the merge is aborted, `main` is as it was and the task stays in review.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_merge_conflict_leaves_main_clean() {
    let world = World::new();
    let (service, _) = review_service(&world, Some(real_merge(&world)));
    let (task, run) = to_review(&world, &service).await;
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    git_in(&row.worktree_path, &["add", "-A"]);
    git_in(&row.worktree_path, &["commit", "-q", "-m", "agent work"]);
    world.repo.write_bytes("out.txt", b"written on main\n");
    let _ = world.repo.git(&["add", "out.txt"]);
    let _ = world.repo.git(&["commit", "-q", "-m", "main work"]);
    let outcome = service.approve(&task, user()).await.expect("approve");
    assert_eq!(outcome, MergeOutcome::Conflicts(vec!["out.txt".to_owned()]));
    assert_eq!(world.state(&task), TaskState::Review);
    assert_eq!(count(&world, "approved"), 0);
    assert_eq!(world.main_status(), "");
    assert_eq!(
        std::fs::read_to_string(world.repo.root().join("out.txt")).expect("read"),
        "written on main\n"
    );
}
