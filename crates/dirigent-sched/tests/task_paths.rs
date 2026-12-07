//! Acceptance tests 6 and 7 of CO6 and the hostile-input tests of the path rules: titles, ids, containment, symlinks and
//! symlink loops. The mutation test 10 of the section (remove the `symlink_metadata` check) was NOT run: fast mode
//! skips mutations.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "support/fake_spawner.rs"]
mod fake_spawner;
#[path = "support/task_world.rs"]
mod task_world;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use dirigent_sched::error::OrchError;
use dirigent_sched::tasks::paths::{
    PathError, Removal, Resolved, check_component, check_title, contained_in, ensure_task_dir,
    remove_task_dir, resolve_removal, task_branch, task_root, task_slug, task_worktree_path,
};
use dirigent_types::{TaskId, TaskRunId};
use task_world::{World, user};

fn home() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = std::fs::canonicalize(dir.path()).expect("canonical").join("home");
    std::fs::create_dir_all(task_root(&home)).expect("root");
    (dir, home)
}

/// 6: a symlink inside `<home>/tasks/x` to a directory outside the root: cleanup removes the link only.
#[test]
fn cleanup_does_not_follow_a_symlink() {
    let (dir, home) = home();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(outside.join("deep")).expect("outside");
    std::fs::write(outside.join("deep").join("precious.txt"), "keep").expect("file");
    let task_dir = task_root(&home).join("x");
    std::fs::create_dir_all(task_dir.join("run")).expect("task dir");
    std::fs::write(task_dir.join("run").join("work.txt"), "w").expect("work");
    symlink(&outside, task_dir.join("run").join("escape")).expect("link");
    symlink(&outside, task_dir.join("top-escape")).expect("link");
    let root = task_root(&home);
    assert_eq!(remove_task_dir(&root, &task_dir).expect("remove"), Removal::TreeRemoved);
    assert!(!task_dir.exists());
    assert!(outside.join("deep").join("precious.txt").is_file());
    assert_eq!(std::fs::read_to_string(outside.join("deep").join("precious.txt")).expect("read"), "keep");
}

/// 6b: the target itself is a symlink (also to the root's parent): only the link goes.
#[test]
fn a_symlink_target_is_unlinked_not_followed() {
    let (dir, home) = home();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("precious.txt"), "keep").expect("file");
    let root = task_root(&home);
    let link = root.join("x");
    symlink(&outside, &link).expect("link");
    assert_eq!(
        resolve_removal(&root, &link),
        Ok(Resolved::Link(std::fs::canonicalize(&root).expect("c").join("x")))
    );
    assert_eq!(remove_task_dir(&root, &link).expect("remove"), Removal::LinkRemoved);
    assert!(std::fs::symlink_metadata(&link).is_err());
    assert!(outside.join("precious.txt").is_file());
    let up = root.join("up");
    symlink(&home, &up).expect("link to home");
    assert_eq!(remove_task_dir(&root, &up).expect("remove"), Removal::LinkRemoved);
    assert!(home.is_dir() && root.is_dir());
}

/// Symlink loops and links to the root itself do not hang and do not delete anything outside.
#[test]
fn symlink_loops_terminate() {
    let (dir, home) = home();
    let root = task_root(&home);
    let task_dir = root.join("loop");
    std::fs::create_dir_all(&task_dir).expect("dir");
    symlink(&task_dir, task_dir.join("self")).expect("self link");
    symlink(task_dir.join("b"), task_dir.join("a")).expect("a");
    symlink(task_dir.join("a"), task_dir.join("b")).expect("b");
    symlink(&root, task_dir.join("to-root")).expect("to root");
    std::fs::write(dir.path().join("sentinel"), "s").expect("sentinel");
    assert_eq!(remove_task_dir(&root, &task_dir).expect("remove"), Removal::TreeRemoved);
    assert!(root.is_dir());
    assert!(dir.path().join("sentinel").is_file());
    let loop_target = root.join("l1");
    symlink(root.join("l2"), &loop_target).expect("l1");
    symlink(&loop_target, root.join("l2")).expect("l2");
    assert_eq!(remove_task_dir(&root, &loop_target).expect("remove loop"), Removal::LinkRemoved);
}

/// Targets outside the root, the root itself, `..` and prefix look-alikes are refused.
#[test]
fn containment_is_strict() {
    let (dir, home) = home();
    let root = task_root(&home);
    assert!(contained_in(&root.join("a"), &root));
    assert!(!contained_in(&root, &root));
    assert!(!contained_in(&home.join("tasks2").join("a"), &root));
    assert!(!contained_in(&root.join("..").join("a"), &root));
    assert!(!contained_in(Path::new("/etc"), &root));
    std::fs::create_dir_all(home.join("tasks2").join("a")).expect("look-alike");
    std::fs::write(dir.path().join("f"), "f").expect("f");
    for target in
        [root.clone(), home.join("tasks2").join("a"), root.join("..").join("tasks2"), dir.path().join("f")]
    {
        assert_eq!(resolve_removal(&root, &target), Err(PathError::Outside), "{target:?}");
        assert_eq!(remove_task_dir(&root, &target), Err(PathError::Outside));
    }
    assert!(home.join("tasks2").join("a").is_dir());
    assert_eq!(resolve_removal(&root, &root.join("missing")), Ok(Resolved::Absent));
}

/// 7: the title `../../etc` slugs to `etc`; hostile titles never escape the root.
#[test]
fn hostile_titles() {
    assert_eq!(task_slug("../../etc"), "etc");
    assert_eq!(task_slug("/etc/passwd"), "etc-passwd");
    assert_eq!(task_slug("é日本語 title"), "title");
    assert_eq!(task_slug("   "), "wt");
    assert_eq!(task_slug("a\0b"), "a-b");
    assert_eq!(task_slug(&"x".repeat(5000)).len(), 60);
    assert_eq!(task_slug("My Task!"), "My-Task-");
    assert_eq!(
        task_slug("Fix: A/B"),
        task_slug("Fix- A\\B"),
        "colliding slugs are equal; ids keep paths apart"
    );
    for title in ["", "   ", "a\0b", "line\nbreak", &"t".repeat(201)] {
        assert_eq!(check_title(title), Err(PathError::Invalid("task title")), "{title:?}");
    }
    for title in ["../../etc", "/etc/passwd", "é日本語", &"t".repeat(200)] {
        assert_eq!(check_title(title), Ok(()), "{title:?}");
    }
}

/// Ids are the only path material: anything but `[A-Za-z0-9_-]` is refused, so no path leaves `<home>/tasks`.
#[test]
fn hostile_ids_never_reach_a_path() {
    let (_dir, home) = home();
    let run = TaskRunId::new("run-1");
    for bad in
        ["", ".", "..", "../../etc", "/abs", "a/b", "a\0b", "é", "with space", &"x".repeat(129), "a\\b"]
    {
        let task = TaskId::new(bad);
        assert!(task_worktree_path(&home, &task, &run).is_err(), "{bad:?}");
        assert!(task_branch(&task, &run).is_err(), "{bad:?}");
        assert!(check_component(bad, "id").is_err(), "{bad:?}");
        assert!(ensure_task_dir(&home, &task).is_err(), "{bad:?}");
    }
    let task = TaskId::new("0f3a-91");
    let path = task_worktree_path(&home, &task, &run).expect("path");
    assert_eq!(path, task_root(&home).join("0f3a-91").join("run-1"));
    assert!(contained_in(&path, &task_root(&home)));
    assert_eq!(task_branch(&task, &run).expect("branch"), "dirigent/task/0f3a-91-run-1");
    assert!(task_worktree_path(Path::new("relative"), &task, &run).is_err());
}

/// A symlink at `<home>/tasks` or at `<home>/tasks/<task>` is refused when a run prepares its directory.
#[test]
fn prepare_refuses_symlinked_directories() {
    let (dir, home) = home();
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    symlink(&outside, task_root(&home).join("linked")).expect("link");
    assert!(ensure_task_dir(&home, &TaskId::new("linked")).is_err());
    assert_eq!(std::fs::read_dir(&outside).expect("read").count(), 0);
    let fresh = dir.path().join("fresh");
    std::fs::create_dir_all(&fresh).expect("fresh");
    symlink(&outside, fresh.join("tasks")).expect("tasks link");
    assert!(ensure_task_dir(&fresh, &TaskId::new("t1")).is_err());
    assert_eq!(std::fs::read_dir(&outside).expect("read").count(), 0);
}

/// A title like `../../etc` creates a task whose worktree is inside the root; the audit and the row hold no path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hostile_title_runs_inside_the_root() {
    let world = World::new();
    let service = world.service(true);
    let task = service.create(world.draft("../../etc"), user()).await.expect("create");
    let run = service.run(&task, user()).await.expect("run");
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    assert!(contained_in(Path::new(&row.worktree_path), &task_root(&world.home)));
    assert!(!row.branch.contains("etc"));
    assert_eq!(world.main_status(), "");
    for bad in ["a\0b", ""] {
        assert_eq!(service.create(world.draft(bad), user()).await.unwrap_err(), OrchError::NotAllowed);
    }
}

/// Cancel removes the worktree, the branch and the task directory; a symlink planted in the worktree is not followed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_cleans_up_without_following_links() {
    let world = World::new();
    let service = world.service(true);
    let outside = world.dir.path().join("outside");
    std::fs::create_dir_all(&outside).expect("outside");
    std::fs::write(outside.join("precious.txt"), "keep").expect("file");
    let task = service.create(world.draft("cancel me"), user()).await.expect("create");
    let run = service.run(&task, user()).await.expect("run");
    let row = world.store.orch().task_run(&run).expect("read").expect("row");
    symlink(&outside, Path::new(&row.worktree_path).join("escape")).expect("link");
    let session = Actor::Session(dirigent_types::SessionId::new("s"));
    assert_eq!(service.cancel(&task, session).await.unwrap_err(), OrchError::Forbidden);
    service.cancel(&task, user()).await.expect("cancel");
    assert_eq!(world.state(&task), dirigent_types::TaskState::Cancelled);
    assert!(!world.home.join("tasks").join(task.as_str()).exists());
    assert!(outside.join("precious.txt").is_file());
    assert_eq!(world.repo.git(&["branch", "--list", "dirigent/*"]), "");
    assert_eq!(world.repo.git(&["worktree", "list", "--porcelain"]).matches("worktree ").count(), 1);
    assert_eq!(world.main_status(), "");
    assert!(world.spawner.inner.stops().iter().any(|(s, _)| *s == world.child(1)));
}

use dirigent_types::Actor;
