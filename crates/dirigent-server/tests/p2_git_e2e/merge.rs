//! Steps 4 and 5 of the end-to-end script: a conflicting merge through the API, then the resolution through the
//! conflict routes, compared with a CLI twin of the same fixture.

use std::process::Command;

use dirigent_diff::compose::compose;
use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::merge::{ChunkChoice, ChunkKind, ConflictModel};
use serde_json::json;

use super::helpers::Session;

/// Replaces the 1-based lines `edits` of `base` with the given text.
fn with_lines(base: &str, edits: &[(usize, &str)]) -> String {
    let mut lines: Vec<String> = base.lines().map(str::to_owned).collect();
    for (no, text) in edits {
        lines[no - 1].clone_from(&(*text).to_owned());
    }
    lines.iter().fold(String::new(), |mut out, l| {
        out.push_str(l);
        out.push('\n');
        out
    })
}

/// Runs `git` with a fixed committer identity in `root`; returns whether it exited 0.
fn cli_ok(root: &std::path::Path, args: &[&str]) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=Tester", "-c", "user.email=tester@example.com", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git")
        .status
        .success()
}

/// Step 4: branch `feature`, a commit on each side touching the same two lines of README.md, then the merge through
/// the API. Returns the CLI twin taken before the merge started, for step 5.
pub async fn step4_conflicting_merge(s: &Session) -> FixtureRepo {
    // Commit the rest of README.md that step 3 left partly staged, so the branches start from a clean tree.
    let _ = s
        .ok(
            routes::GIT_COMMIT,
            json!({ "repo": s.repo(), "message": "feat: second README line", "paths": ["README.md"] }),
        )
        .await;

    let _ = s
        .ok(routes::GIT_BRANCH_CREATE, json!({ "repo": s.repo(), "name": "feature", "checkout": true }))
        .await;
    let base = std::fs::read_to_string(s.root().join("README.md")).expect("README");
    let on_feature = with_lines(&base, &[(2, "feature two"), (11, "feature eleven")]);
    super::helpers::save(s.fx(), "README.md", &on_feature);
    let _ = s
        .ok(
            routes::GIT_COMMIT,
            json!({ "repo": s.repo(), "message": "feat: feature side", "paths": ["README.md"] }),
        )
        .await;

    let _ = s.ok(routes::GIT_CHECKOUT, json!({ "repo": s.repo(), "target": "main" })).await;
    let on_main = with_lines(&base, &[(2, "main two"), (11, "main eleven")]);
    super::helpers::save(s.fx(), "README.md", &on_main);
    let _ = s.fx().git(&["commit", "-q", "-am", "main side"]);

    let twin = s.fx().twin();
    let merge = s.ok(routes::GIT_MERGE, json!({ "repo": s.repo(), "rev": "feature" })).await;
    assert_eq!(merge["completed"], false, "the merge stops with conflicts: {merge}");
    let paths: Vec<&str> = merge["conflicts"]
        .as_array()
        .expect("conflicts")
        .iter()
        .map(|c| c["path"].as_str().expect("path"))
        .collect();
    assert_eq!(paths, vec!["README.md"], "README.md is the conflicted file");
    twin
}

/// Step 5: the conflict model of README.md, both chunks resolved (chunk 0 takes theirs, chunk 1 takes custom text),
/// then `git/continue`. The merge commit's tree equals the tree of the CLI twin resolved with the same text.
pub async fn step5_resolve_and_continue(s: &Session, twin: FixtureRepo) {
    let body = s.ok(routes::GIT_CONFLICT_MODEL, json!({ "repo": s.repo(), "path": "README.md" })).await;
    let model: ConflictModel = serde_json::from_value(body).expect("a ConflictModel");
    let merge = model.model.as_ref().expect("a text model");
    let conflicts = merge.chunks.iter().filter(|c| c.kind == ChunkKind::Conflict).count();
    assert_eq!(conflicts, 2, "two conflict chunks in README.md");

    let mut seen = 0;
    let choices: Vec<ChunkChoice> = merge
        .chunks
        .iter()
        .map(|c| {
            if c.kind != ChunkKind::Conflict {
                return ChunkChoice::Auto;
            }
            seen += 1;
            if seen == 1 {
                ChunkChoice::Theirs
            } else {
                ChunkChoice::Custom { text: "custom eleven\n".to_owned() }
            }
        })
        .collect();
    let text = compose(merge, &choices).text;

    let resolve = s
        .ok(
            routes::GIT_CONFLICT_RESOLVE,
            json!({ "repo": s.repo(), "path": "README.md", "token": model.token, "text": text }),
        )
        .await;
    let conflicted_left = resolve["status"]["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter(|e| !e["conflict"].is_null())
        .count();
    assert_eq!(conflicted_left, 0, "no conflicted entries left after resolve: {resolve}");

    let cont = s.ok(routes::GIT_CONTINUE, json!({ "repo": s.repo(), "operation": "merge" })).await;
    assert_eq!(cont["completed"], true, "continue completes: {cont}");
    assert_eq!(cont["status"]["operation"], serde_json::Value::Null, "no operation in progress");

    let parents = s.fx().git(&["rev-list", "--parents", "-n", "1", "HEAD"]);
    assert_eq!(parents.split_whitespace().count(), 3, "a merge commit with two parents: {parents}");
    assert_eq!(s.fx().git(&["status", "--porcelain=v2", "-z"]), "", "status is clean");

    assert!(!cli_ok(twin.root(), &["merge", "feature"]), "the CLI twin conflicts as well");
    super::helpers::save(&twin, "README.md", &text);
    assert!(cli_ok(twin.root(), &["add", "README.md"]), "twin add");
    assert!(cli_ok(twin.root(), &["commit", "-q", "--no-edit"]), "twin commit");
    let server_tree = s.fx().git(&["rev-parse", "HEAD^{tree}"]);
    let twin_tree = twin.git(&["rev-parse", "HEAD^{tree}"]);
    assert_eq!(server_tree, twin_tree, "the merged tree equals the CLI twin's tree");
}
