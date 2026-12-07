//! CO13: the five chains of P3 orchestration, driven through the real HTTP router with scripted fake agents (no real
//! Codex or Claude Code, no network, no container engine), the production git merge on a testkit repository, and a
//! temporary `DIRIGENT_HOME`. Tests 8 and 9 of the section are mutations; fast mode skips them and they were NOT run.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::print_stdout, clippy::doc_markdown)]
mod support;

use std::time::{Duration, Instant};

use dirigent_protocol::routes;
use dirigent_sched::tasks::state::{TaskEvent, transition};
use dirigent_types::SessionState;
use dirigent_types::TaskState::{self, Draft, NeedsInput, Queued, Review, Running};
use serde_json::json;
use support::orch_fixture::{AGENT, World, wait_until};

const MARKER: &str = "delegated-prompt-text-7";

/// Chain 1 (MA-02): the parent transcript gets exactly one summary item, with outcome `done`; nothing of the child
/// conversation is copied into it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t01_chain1_delegation_reports_one_summary_into_the_parent() {
    let world = World::start().await;
    let parent = world.create_session("parent").await;
    let id = world.delegate(&parent, MARKER).await;
    let summaries = world.wait_summaries(&parent, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let later = world.summaries(&parent).await;
    assert_eq!(later.len(), 1, "exactly one summary, even after a pause: {later:?}");
    assert!(summaries[0].contains("ended: done,"), "{summaries:?}");
    let items = world.transcript(&parent).await.items;
    assert_eq!(items.len(), 1, "the parent holds the summary and nothing else: {items:?}");
    assert!(!format!("{items:?}").contains(MARKER), "the child's prompt is not copied: {items:?}");
    let child_items = world.transcript(&world.child_of(&id)).await.items;
    assert!(child_items.len() >= 2, "the child has its own messages: {child_items:?}");
    assert!(format!("{child_items:?}").contains(MARKER));
}

/// Chain 2 (MA-03): the child shows an agent origin; a foreign agent session cannot stop it (403), the user can.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t02_chain2_agent_session_is_attributed_and_only_the_user_stops_it() {
    let world = World::start().await;
    let parent = world.create_session("parent").await;
    let id = world.delegate(&parent, "slow work").await;
    let child = world.child_of(&id);
    let origin = world.rig.server.app.store.session_origin(&child).expect("origin");
    assert_eq!((origin.origin.as_str(), origin.parent.as_ref()), ("agent", Some(&parent)));
    wait_until("the child to run", 10, || world.session_state(&child) == Some(SessionState::Running)).await;
    let path = routes::DELEGATION_STOP.replace("{id}", id.as_str());
    let (status, body) = world.rig.post_json(&path, &json!({}), &[(AGENT, "some-other-session")]).await;
    assert_eq!(status, 403, "an agent-originated stop: {body}");
    assert_eq!(world.session_state(&child), Some(SessionState::Running), "the 403 stopped nothing");
    let (status, body) = world.rig.post_json(&path, &json!({}), &[]).await;
    assert_eq!(status, 204, "the user stop: {body}");
    wait_until("the child to close", 10, || world.session_state(&child) == Some(SessionState::Closed)).await;
    let summaries = world.wait_summaries(&parent, 1).await;
    assert!(summaries[0].contains("ended: stopped"), "{summaries:?}");
}

/// Chain 3 (MA-04): the task runs in a worktree under `DIRIGENT_HOME/tasks`; the main repository is untouched until
/// approve; approve merges; a second task is rejected and its worktree and branch are gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t03_chain3_task_is_isolated_until_approved_and_reject_cleans_up() {
    let world = World::start().await;
    let task = world.create_task("Fix it", "write out.txt").await;
    let (status, run) = world.run_task(&task).await;
    assert_eq!(status, 200, "{run}");
    wait_until("the task to reach review", 20, || world.task_state(&task) == TaskState::Review).await;
    let row = world.rig.server.app.store.orch().latest_task_run(&task).expect("read").expect("run");
    let worktree = std::path::PathBuf::from(&row.worktree_path);
    assert!(worktree.starts_with(world.tasks_dir()), "{worktree:?} is under {:?}", world.tasks_dir());
    assert!(worktree.join("out.txt").is_file(), "the agent wrote into the worktree");
    assert_eq!(world.coder.cwds().len(), 1);
    assert_eq!(std::fs::canonicalize(&world.coder.cwds()[0]).expect("cwd"), worktree);
    assert_eq!(
        world.main_status(),
        "",
        "git status --porcelain of the main repository is empty before approve"
    );
    assert!(!world.repo.root().join("out.txt").exists());
    let (status, bytes) = world.rig.client.get_bytes(&routes::TASK_DIFF.replace("{id}", task.as_str())).await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&bytes).contains("out.txt"), "the diff lists the file");
    let approve = routes::TASK_APPROVE.replace("{id}", task.as_str());
    let (status, body) = world.rig.post_json(&approve, &json!({}), &[]).await;
    assert_eq!((status, &body["completed"]), (200, &json!(true)), "{body}");
    assert!(world.repo.root().join("out.txt").is_file(), "out.txt is in the main worktree after approve");
    assert!(world.repo.git(&["log", "--oneline", "-1"]).contains("Merge"), "the last commit is the merge");
    assert_eq!(world.main_status(), "");
    assert_eq!(world.task_state(&task), TaskState::Approved);

    let other = world.create_task("Other", "write other.txt").await;
    assert_eq!(world.run_task(&other).await.0, 200);
    wait_until("the second task to reach review", 20, || world.task_state(&other) == TaskState::Review).await;
    let row = world.rig.server.app.store.orch().latest_task_run(&other).expect("read").expect("run");
    assert!(std::path::Path::new(&row.worktree_path).is_dir());
    assert!(world.repo.git(&["branch", "--list", &row.branch]).contains("dirigent/task/"));
    let reject = routes::TASK_REJECT.replace("{id}", other.as_str());
    let (status, body) = world.rig.post_json(&reject, &json!({}), &[]).await;
    assert_eq!(status, 204, "{body}");
    assert!(!std::path::Path::new(&row.worktree_path).exists(), "the worktree is removed");
    assert_eq!(world.repo.git(&["branch", "--list", &row.branch]).trim(), "", "the branch is removed");
    assert!(!world.repo.root().join("other.txt").exists());
    assert_eq!(world.task_state(&other), TaskState::Rejected);
}

/// Chain 4 (MA-08): a question during a task moves it to `needs_input`; the dismissal reaches the agent as the
/// literal no-answer value and the task resumes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t04_chain4_dismissed_question_returns_no_answer_and_the_task_resumes() {
    let world = World::start().await;
    let since = world.rig.server.hub.server_seq();
    let task = world.create_task("Ask it", "ask which file, then write out.txt").await;
    assert_eq!(world.run_task(&task).await.0, 200);
    wait_until("needs_input", 20, || world.task_state(&task) == TaskState::NeedsInput).await;
    let session = world.task_session(&task);
    let body = json!({ "session_id": session, "request_id": "q1", "answer": { "outcome": "cancelled" } });
    let (status, answer) =
        world.rig.post_json(&routes::TASK_ANSWER.replace("{id}", task.as_str()), &body, &[]).await;
    assert_eq!(status, 200, "{answer}");
    wait_until("the task to reach review", 20, || world.task_state(&task) == TaskState::Review).await;
    assert_eq!(
        world.coder.received(),
        vec![r#"{"status":"dismissed"}"#.to_owned()],
        "the literal no-answer value"
    );
    let audit = world.audit_of(&task);
    let asked = audit.iter().position(|a| a == "asked").expect("asked is audited");
    assert_eq!(audit.get(asked + 1).map(String::as_str), Some("dismissed"), "{audit:?}");
    wait_until("the events", 10, || world.task_events(&task, since).len() >= 6).await;
    assert_eq!(world.task_events(&task, since), vec![Draft, Queued, Running, NeedsInput, Running, Review]);
}

/// Chain 5: halt with two delegations and one task running stops all three within 2 s (real clock for this bound
/// only; the work takes milliseconds, so the margin is large); release restarts nothing and the task stays halted
/// until the explicit release event.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t05_chain5_halt_stops_all_three_and_release_restarts_nothing() {
    let world = World::start().await;
    let parent = world.create_session("parent").await;
    let (one, two) = (world.delegate(&parent, "slow one").await, world.delegate(&parent, "slow two").await);
    let task = world.create_task("Slow", "slow work").await;
    assert_eq!(world.run_task(&task).await.0, 200);
    let sessions = [world.child_of(&one), world.child_of(&two), world.task_session(&task)];
    for id in &sessions {
        wait_until("a session to run", 10, || world.session_state(id) == Some(SessionState::Running)).await;
    }
    let started = Instant::now();
    let (status, body) = world.rig.post_json(routes::ORCH_HALT, &json!({ "engaged": true }), &[]).await;
    assert_eq!(status, 200, "{body}");
    while sessions.iter().any(|id| world.session_state(id) != Some(SessionState::Closed)) {
        assert!(started.elapsed() < Duration::from_secs(2), "not all three stopped within 2 s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    println!("halt: three sessions stopped after {:?} (bound 2 s)", started.elapsed());
    wait_until("the task to be halted", 5, || world.task_state(&task) == TaskState::Halted).await;
    let (status, body) = world.rig.post_json(routes::ORCH_HALT, &json!({ "engaged": false }), &[]).await;
    assert_eq!(status, 200, "{body}");
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(sessions.iter().all(|id| world.session_state(id) == Some(SessionState::Closed)));
        assert_eq!((world.child.cwds().len(), world.coder.cwds().len()), (2, 1), "nothing was started again");
        assert_eq!(world.task_state(&task), TaskState::Halted, "released halt, task still halted");
    }
    // No route or service method sends `TaskEvent::Release` yet (missing seam): the event is applied to the store
    // the way the state machine defines it, and only then does the task leave `halted`.
    let next = transition(TaskState::Halted, TaskEvent::Release).expect("release");
    assert_eq!(next, TaskState::Queued);
    assert!(world.rig.server.app.store.orch().swap_task_state(&task, TaskState::Halted, next).expect("swap"));
    assert_eq!(world.task_state(&task), TaskState::Queued);
}

/// 7: the user guide has the five headings, each once.
#[test]
fn t07_the_user_guide_has_its_five_headings_once() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user/orchestration.md");
    let text = std::fs::read_to_string(path).expect("docs/user/orchestration.md");
    for heading in ["Delegation", "Agent sessions", "Tasks and review", "Ask-user", "Halt"] {
        let count = text.lines().filter(|line| line.trim_end() == format!("## {heading}")).count();
        assert_eq!(count, 1, "heading `## {heading}`");
    }
}
