//! The rows of the parity matrix. A row has a fixture setup, the route steps the server runs, and the CLI command(s) of
//! the same operation. A CLI command starting with `!` may exit non-zero (a conflicting merge does).

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use serde_json::{Value, json};

use crate::setups::{
    amend_ready, base, diverged_clean, diverged_conflict, mixed_edit, rebase_ready, staged_edit, two_commits,
    unstaged_edit, with_feature_branch, with_stash, with_worktree,
};

/// Builds the request body of one step from the repository reference and the worktree folder of the row.
pub type Body = fn(&Value, &str) -> Value;

/// One route call of a row.
pub struct Step {
    pub route: &'static str,
    pub body: Body,
}

/// One operation compared with the CLI.
pub struct Row {
    pub name: &'static str,
    pub setup: fn(&FixtureRepo, &str),
    pub steps: Vec<Step>,
    pub cli: Vec<Vec<&'static str>>,
}

fn step(route: &'static str, body: Body) -> Step {
    Step { route, body }
}

fn row(
    name: &'static str,
    setup: fn(&FixtureRepo, &str),
    steps: Vec<Step>,
    cli: Vec<Vec<&'static str>>,
) -> Row {
    Row { name, setup, steps, cli }
}

/// The matrix of GIT34: 22 rows, one per operation of the spec.
pub fn rows() -> Vec<Row> {
    let mut all = rows_a();
    all.extend(rows_b());
    all
}

fn rows_a() -> Vec<Row> {
    vec![
        row(
            "stage",
            |fx, _| unstaged_edit(fx),
            vec![step(routes::GIT_STAGE, |r, _| json!({ "repo": r, "paths": ["README.md"] }))],
            vec![vec!["add", "README.md"]],
        ),
        row(
            "unstage",
            |fx, _| staged_edit(fx),
            vec![step(routes::GIT_UNSTAGE, |r, _| json!({ "repo": r, "paths": ["README.md"] }))],
            vec![vec!["restore", "--staged", "README.md"]],
        ),
        row(
            "discard",
            |fx, _| mixed_edit(fx),
            vec![step(
                routes::GIT_DISCARD,
                |r, _| json!({ "repo": r, "paths": ["README.md"], "confirm": true, "include_untracked": false }),
            )],
            vec![vec!["restore", "--source=HEAD", "--staged", "--worktree", "README.md"]],
        ),
        row(
            "commit",
            |fx, _| staged_edit(fx),
            vec![step(routes::GIT_COMMIT, |r, _| json!({ "repo": r, "message": "feat: edit" }))],
            vec![vec!["commit", "-q", "-m", "feat: edit"]],
        ),
        row(
            "commit with paths",
            |fx, _| mixed_edit(fx),
            vec![step(
                routes::GIT_COMMIT,
                |r, _| json!({ "repo": r, "message": "feat: paths", "paths": ["README.md"] }),
            )],
            vec![vec!["commit", "-q", "-m", "feat: paths", "--", "README.md"]],
        ),
        row(
            "amend",
            |fx, _| amend_ready(fx),
            vec![step(
                routes::GIT_COMMIT,
                |r, _| json!({ "repo": r, "message": "first amended", "amend": true }),
            )],
            vec![vec!["commit", "-q", "--amend", "-m", "first amended"]],
        ),
        row(
            "stash push",
            |fx, _| unstaged_edit(fx),
            vec![step(routes::GIT_STASH_PUSH, |r, _| json!({ "repo": r, "message": "wip" }))],
            vec![vec!["stash", "push", "-q", "-m", "wip"]],
        ),
        row(
            "stash apply",
            |fx, _| with_stash(fx),
            vec![step(routes::GIT_STASH_APPLY, |r, _| json!({ "repo": r, "index": 0 }))],
            vec![vec!["stash", "apply", "-q", "stash@{0}"]],
        ),
        row(
            "stash pop",
            |fx, _| with_stash(fx),
            vec![step(routes::GIT_STASH_POP, |r, _| json!({ "repo": r, "index": 0 }))],
            vec![vec!["stash", "pop", "-q", "stash@{0}"]],
        ),
        row(
            "stash drop",
            |fx, _| with_stash(fx),
            vec![step(routes::GIT_STASH_DROP, |r, _| json!({ "repo": r, "index": 0, "confirm": true }))],
            vec![vec!["stash", "drop", "-q", "stash@{0}"]],
        ),
        row(
            "branch create",
            |fx, _| base(fx),
            vec![step(
                routes::GIT_BRANCH_CREATE,
                |r, _| json!({ "repo": r, "name": "feat", "checkout": false }),
            )],
            vec![vec!["branch", "feat"]],
        ),
        row(
            "checkout",
            |fx, _| with_feature_branch(fx),
            vec![step(routes::GIT_CHECKOUT, |r, _| json!({ "repo": r, "target": "feat" }))],
            vec![vec!["checkout", "-q", "feat"]],
        ),
        row(
            "branch delete",
            |fx, _| with_feature_branch(fx),
            vec![step(
                routes::GIT_BRANCH_DELETE,
                |r, _| json!({ "repo": r, "name": "feat", "force": false, "confirm": true }),
            )],
            vec![vec!["branch", "-d", "feat"]],
        ),
        row(
            "reset soft",
            |fx, _| two_commits(fx),
            vec![step(routes::GIT_RESET, |r, _| json!({ "repo": r, "rev": "HEAD~1", "mode": "soft" }))],
            vec![vec!["reset", "-q", "--soft", "HEAD~1"]],
        ),
        row(
            "reset mixed",
            |fx, _| two_commits(fx),
            vec![step(routes::GIT_RESET, |r, _| json!({ "repo": r, "rev": "HEAD~1", "mode": "mixed" }))],
            vec![vec!["reset", "-q", "--mixed", "HEAD~1"]],
        ),
        row(
            "reset hard",
            |fx, _| two_commits(fx),
            vec![step(
                routes::GIT_RESET,
                |r, _| json!({ "repo": r, "rev": "HEAD~1", "mode": "hard", "confirm": true }),
            )],
            vec![vec!["reset", "-q", "--hard", "HEAD~1"]],
        ),
    ]
}

fn rows_b() -> Vec<Row> {
    vec![
        row(
            "worktree add",
            |fx, _| base(fx),
            vec![step(
                routes::GIT_WORKTREE_ADD,
                |r, wt| json!({ "repo": r, "branch": "wt-add", "new_branch": true, "path": wt }),
            )],
            vec![vec!["worktree", "add", "-q", "-b", "wt-add", "{WT}"]],
        ),
        row(
            "worktree remove",
            with_worktree,
            vec![step(
                routes::GIT_WORKTREE_REMOVE,
                |r, wt| json!({ "repo": r, "path": wt, "force": false, "confirm": true }),
            )],
            vec![vec!["worktree", "remove", "{WT}"]],
        ),
        row(
            "merge clean",
            |fx, _| diverged_clean(fx),
            vec![step(routes::GIT_MERGE, |r, _| json!({ "repo": r, "rev": "feat" }))],
            vec![vec!["merge", "-q", "--no-edit", "feat"]],
        ),
        row(
            "merge conflicting",
            |fx, _| diverged_conflict(fx),
            vec![step(routes::GIT_MERGE, |r, _| json!({ "repo": r, "rev": "feat" }))],
            vec![vec!["!", "merge", "-q", "--no-edit", "feat"]],
        ),
        row(
            "merge abort",
            |fx, _| diverged_conflict(fx),
            vec![
                step(routes::GIT_MERGE, |r, _| json!({ "repo": r, "rev": "feat" })),
                step(routes::GIT_ABORT, |r, _| json!({ "repo": r, "operation": "merge" })),
            ],
            vec![vec!["!", "merge", "-q", "--no-edit", "feat"], vec!["merge", "--abort"]],
        ),
        row(
            "rebase clean",
            |fx, _| rebase_ready(fx),
            vec![step(routes::GIT_REBASE, |r, _| json!({ "repo": r, "onto": "main" }))],
            vec![vec!["rebase", "-q", "main"]],
        ),
    ]
}
