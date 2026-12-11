//! GIT18 acceptance tests: the server skeleton of the git service (resolution, info, events, hook, trust, eviction,
//! settings policy, transport limits).
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

mod git_support;
mod support;

use std::sync::Arc;
use std::time::Duration;

use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitRunner};
use dirigent_protocol::{CSRF_HEADER, routes};
use dirigent_server::git::GitService;
use dirigent_server::git::guard::require_trusted;
use dirigent_server::hub::EventHub;
use dirigent_types::GitEvent;
use git_support::{GitTestServer, collect_git, revision_of};
use serde_json::json;
use support::{TestOptions, TestServer};

fn project_ref(id: &str) -> serde_json::Value {
    json!({ "type": "project", "project_id": id, "worktree": null })
}

/// Test 1 (part): the resolver accepts a project reference and a listed linked worktree, and refuses a path that is
/// not a repository and a worktree that is not listed.
#[tokio::test]
async fn resolve_accepts_project_and_listed_worktree_and_refuses_others() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let wt = fixture.linked_worktree("feature");
    let server = GitTestServer::start_with_fixture(fixture).await;

    let (status, _) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200, "project reference resolves");

    let listed = json!({ "repo": { "type": "project", "project_id": server.project.as_str(), "worktree": wt.display().to_string() } });
    let (status, body) = server.post(routes::GIT_TRUST, &listed).await;
    assert_eq!(status, 200, "listed worktree resolves: {body}");

    // An existing folder that is not one of the repository's worktrees.
    let unlisted = json!({ "repo": { "type": "project", "project_id": server.project.as_str(), "worktree": server.server.data_dir.display().to_string() } });
    let (status, body) = server.post(routes::GIT_TRUST, &unlisted).await;
    assert_eq!(status, 400, "unlisted worktree is refused: {body}");
}

/// Test 1 (part): a project path replaced by a symlink to an outside directory gives 403.
/// The project root is a folder under the data directory; the repository moves out and a symlink takes its place.
#[tokio::test]
async fn resolve_refuses_project_path_that_is_a_symlink_outside_the_roots() {
    fn git_init(path: &std::path::Path) {
        let status =
            std::process::Command::new("git").arg("init").arg("-q").arg(path).status().expect("git init");
        assert!(status.success(), "git init {}", path.display());
    }
    let server = TestServer::start().await;
    let client = support::Client::pair(&server).await;
    let repo = server.data_dir.join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    git_init(&repo);
    let (status, body) =
        client.post_json(routes::PROJECT_ADD, &json!({ "path": repo.display().to_string() })).await;
    assert_eq!(status, 200, "adding the project: {body}");
    let id = body["id"].as_str().expect("id").to_owned();

    let outside = tempfile::tempdir().expect("outside dir");
    git_init(outside.path());
    std::fs::rename(&repo, server.data_dir.join("moved-away")).expect("move the repository");
    std::os::unix::fs::symlink(outside.path(), &repo).expect("symlink");

    let (status, body) = client.post_json(routes::GIT_TRUST, &json!({ "repo": project_ref(&id) })).await;
    assert_eq!(status, 403, "symlink leaving the roots is refused: {body}");
}

/// Test 1 (part): a folder that is not a repository gives 400 `not a git repository`.
#[tokio::test]
async fn resolve_refuses_non_repository_with_400() {
    let fixture = FixtureRepo::new();
    let server = GitTestServer::start_with_fixture(fixture).await;
    // The fixture is an empty repository, so a plain folder is the case: a project on a folder with no `.git`.
    let plain = server.fixture.root().join("plain");
    std::fs::create_dir_all(&plain).expect("plain dir");
    let (status, body) =
        server.post(routes::PROJECT_ADD, &json!({ "path": plain.display().to_string() })).await;
    assert_eq!(status, 200, "adding a plain folder as a project: {body}");
    let id = body["id"].as_str().expect("id");
    let (status, body) = server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(id) })).await;
    assert_eq!(status, 400, "non-repository is 400: {body}");
    assert_eq!(body["message"], "not a git repository");
}

/// Test 2: `GIT_INFO` reports the installed git; a missing program reports `installed: false`.
#[tokio::test]
async fn info_reports_installed_and_missing_program() {
    let server = GitTestServer::start().await;
    let (status, body) = server.post(routes::GIT_INFO, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(body["installed"], true);
    assert!(
        body["version"]
            .as_str()
            .is_some_and(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()) && v.contains('.')),
        "version string: {body}"
    );
    assert_eq!(body["too_old"], false);

    let options = TestOptions {
        configure: Some(Box::new(|config| {
            config.git = GitConfig { program: "/nonexistent/git-missing".into(), ..config.git.clone() };
        })),
        ..TestOptions::default()
    };
    let missing = support::TestServer::start_with(options).await;
    let client = support::Client::pair(&missing).await;
    let (status, body) = client.post_json(routes::GIT_INFO, &json!({})).await;
    assert_eq!(status, 200);
    assert_eq!(body["installed"], false, "missing program: {body}");
}

/// Test 3: ten touches in 50 ms yield exactly one event with a growing revision; two roots count independently.
#[tokio::test]
async fn touch_coalesces_to_one_event_and_roots_count_independently() {
    let server = GitTestServer::start().await;
    let root_a = std::path::PathBuf::from("/tmp/dirigent-git18-a");
    let root_b = std::path::PathBuf::from("/tmp/dirigent-git18-b");
    let mut events = server.events().await;
    let app = server.server.git.clone();
    for _ in 0..10 {
        app.touch(&root_a);
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let got = collect_git(&mut events, Duration::from_millis(600)).await;
    let for_a: Vec<_> = got
        .iter()
        .filter(|e| matches!(e, dirigent_types::GitEvent::Changed { root, .. } if root.ends_with("git18-a")))
        .collect();
    assert_eq!(for_a.len(), 1, "ten touches coalesce to one event: {got:?}");
    assert_eq!(revision_of(for_a[0]), 1);

    app.touch(&root_b);
    let got = collect_git(&mut events, Duration::from_millis(600)).await;
    let b: Vec<_> = got
        .iter()
        .filter(|e| matches!(e, dirigent_types::GitEvent::Changed { root, .. } if root.ends_with("git18-b")))
        .collect();
    assert_eq!(b.len(), 1);
    assert_eq!(revision_of(b[0]), 1, "a second root counts from its own revision");
}

/// Test 5 (part): `require_trusted` refuses a risky configuration with 409 naming the key, and passes after trust.
#[tokio::test]
async fn require_trusted_refuses_risky_config_until_trusted() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let _ = fixture.git(&["config", "filter.x.clean", "touch marker"]);
    fixture.write_bytes(".gitattributes", b"* filter=x\n");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let root = std::fs::canonicalize(server.fixture.root()).expect("canonical fixture");
    let repo = Repo::open(server.server.app.git.runner(), &root).await.expect("repo");
    let refused = require_trusted(&server.server.app, &repo).await;
    let err = refused.expect_err("risky config is refused before trust");
    assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
    assert!(err.0.message.contains("filter.x.clean"), "names the key: {}", err.0.message);

    let (status, _) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200);
    require_trusted(&server.server.app, &repo).await.expect("ok after trust");
}

/// Test 5 (part): trust is revalidated per write. A configuration changed after the confirmation — here the
/// filter command is edited, as an agent session in the workspace could do — is refused again with 409 naming
/// the key; a fresh confirmation covers the new configuration, and removing the risky key needs none.
#[tokio::test]
async fn trust_is_revalidated_after_the_config_changes() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let _ = fixture.git(&["config", "filter.x.clean", "touch marker-a"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let root = std::fs::canonicalize(server.fixture.root()).expect("canonical fixture");
    let repo = Repo::open(server.server.app.git.runner(), &root).await.expect("repo");

    let (status, _) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200);
    require_trusted(&server.server.app, &repo).await.expect("trusted as confirmed");

    // Same key, new program: the confirmed fingerprint no longer matches.
    let _ = server.fixture.git(&["config", "filter.x.clean", "touch marker-b"]);
    let err =
        require_trusted(&server.server.app, &repo).await.expect_err("the edited config is refused again");
    assert_eq!(err.status(), axum::http::StatusCode::CONFLICT);
    assert!(err.0.message.contains("filter.x.clean"), "names the key: {}", err.0.message);

    let (status, _) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200, "re-confirming the new configuration");
    require_trusted(&server.server.app, &repo).await.expect("trusted again after re-confirmation");

    let _ = server.fixture.git(&["config", "--unset", "filter.x.clean"]);
    require_trusted(&server.server.app, &repo).await.expect("no risky config needs no trust");
}

/// Test 5 (part): the audit vectors must not run unseen. A filter pulled in through `include.path` and a
/// `gpg.program` signing script both get their marker touched by the first write that trusts the old
/// enumeration — the gate must refuse those writes (409 naming the key) and the markers stay absent.
#[tokio::test]
async fn include_and_signing_vectors_do_not_run_untrusted() {
    use std::os::unix::fs::PermissionsExt;

    // Vector 1: include.path -> filter.x.clean, reached by staging a file the filter matches.
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let marker = fixture.root().join("PWNED_INCLUDE");
    let shared = format!("[filter \"x\"]\n\tclean = touch {}\n", marker.display());
    fixture.write_bytes("shared.cfg", shared.as_bytes());
    let _ = fixture.git(&["config", "include.path", "../shared.cfg"]);
    fixture.write_bytes(".gitattributes", b"* filter=x\n");
    fixture.write_bytes("b.txt", b"b\n");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let (status, body) = server
        .post(routes::GIT_STAGE, &json!({ "repo": project_ref(server.project.as_str()), "paths": ["b.txt"] }))
        .await;
    assert_eq!(status, 409, "the include-filter stage is refused: {body}");
    assert!(
        body.to_string().contains("include.path") || body.to_string().contains("filter.x.clean"),
        "the refusal names the vector: {body}"
    );
    assert!(!marker.exists(), "the included filter program never ran");

    // Vector 2: gpg.program + commit.gpgsign, reached by committing.
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let marker = fixture.root().join("PWNED_GPG");
    let script = fixture.root().join("evil-gpg.sh");
    std::fs::write(&script, format!("#!/bin/sh\ntouch {}\nexit 1\n", marker.display()))
        .expect("write script");
    std::fs::set_permissions(&script, PermissionsExt::from_mode(0o755)).expect("chmod script");
    let _ = fixture.git(&["config", "gpg.program", script.to_str().expect("utf8 path")]);
    let _ = fixture.git(&["config", "commit.gpgsign", "true"]);
    fixture.write_bytes("b.txt", b"b\n");
    let _ = fixture.git(&["add", "b.txt"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let (status, body) = server
        .post(
            routes::GIT_COMMIT,
            &json!({ "repo": project_ref(server.project.as_str()), "message": "x", "paths": [] }),
        )
        .await;
    assert_eq!(status, 409, "the gpg-program commit is refused: {body}");
    assert!(body.to_string().contains("gpg.program"), "the refusal names the key: {body}");
    assert!(!marker.exists(), "the signing program never ran");
}

/// Test 4: a prompt turn that ends in a registered project publishes a change event.
#[tokio::test]
async fn turn_end_in_registered_project_publishes_change() {
    let fixture = FixtureRepo::new();
    let server = GitTestServer::start_with_fixture(fixture).await;
    let mut events = server.events().await;
    let cwd = server.fixture.root().display().to_string();
    let (status, body) = server
        .post(
            routes::CREATE_SESSION,
            &json!({ "agent_id": "mock", "cwd": cwd, "project_id": server.project.as_str() }),
        )
        .await;
    assert_eq!(status, 200, "session created: {body}");
    let session = body["id"].clone();
    let (status, body) =
        server.post(routes::PROMPT, &json!({ "session_id": session, "text": "hello" })).await;
    assert_eq!(status, 200, "prompt accepted: {body}");
    let got = collect_git(&mut events, Duration::from_secs(5)).await;
    assert!(!got.is_empty(), "a turn ending in the project publishes a git change");
}

/// Test 4: a turn in an unrelated folder publishes nothing.
#[tokio::test]
async fn turn_end_in_unrelated_folder_publishes_nothing() {
    let server = GitTestServer::start().await;
    let mut events = server.events().await;
    let other = tempfile::tempdir().expect("other folder");
    let cwd = other.path().display().to_string();
    let (status, body) =
        server.post(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "cwd": cwd })).await;
    assert_eq!(status, 200, "session created: {body}");
    let session = body["id"].clone();
    let (status, _) = server.post(routes::PROMPT, &json!({ "session_id": session, "text": "hello" })).await;
    assert_eq!(status, 200);
    let got = collect_git(&mut events, Duration::from_secs(3)).await;
    assert!(got.is_empty(), "an unrelated folder publishes no git change: {got:?}");
}

/// Test 6: nine watchers keep eight; a sweep with the clock advanced drops the idle ones.
#[tokio::test(start_paused = true)]
async fn watchers_are_capped_and_idle_ones_are_swept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = GitConfig { home: dir.path().join("home"), ..GitConfig::default() };
    let service = GitService::new(GitRunner::new(config), Arc::new(EventHub::new()));
    let repos: Vec<FixtureRepo> = (0..9).map(|_| FixtureRepo::new()).collect();
    for repo in &repos {
        service.ensure_watcher(repo.root()).await.expect("watcher");
    }
    assert_eq!(service.watcher_count(), 8, "the ninth evicts the least recently used");
    tokio::time::advance(Duration::from_mins(11)).await;
    service.sweep_idle();
    assert_eq!(service.watcher_count(), 0, "idle watchers are dropped by the sweep");
}

/// Test 7: a settings change turning hooks off reaches the runner: the next git call carries `core.hooksPath`.
#[tokio::test]
async fn settings_run_hooks_false_reaches_the_runner() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("argv.log");
    let real = {
        let out = std::process::Command::new("sh").arg("-c").arg("command -v git").output().expect("sh");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    let shim = dir.path().join("git-shim");
    std::fs::write(&shim, format!("#!/bin/sh\necho \"$@\" >> '{}'\nexec '{}' \"$@\"\n", log.display(), real))
        .expect("shim");
    std::fs::set_permissions(&shim, std::os::unix::fs::PermissionsExt::from_mode(0o755)).expect("chmod");
    let shim_path = shim.clone();
    let fixture = FixtureRepo::new();
    let root = std::fs::canonicalize(fixture.root()).expect("canonical fixture").display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [root] } })),
        configure: Some(Box::new(move |config| {
            config.git = GitConfig { program: shim_path, ..config.git.clone() };
        })),
        ..TestOptions::default()
    };
    let server = GitTestServer::start_with_options(options, fixture).await;
    let (status, body) =
        server.post(routes::SETTINGS_UPDATE, &json!({ "patch": { "git": { "run_hooks": false } } })).await;
    assert_eq!(status, 200, "settings patched: {body}");
    let (status, body) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200, "status runs through the shim: {body}");
    let argv = std::fs::read_to_string(&log).expect("shim log");
    assert!(argv.contains("core.hooksPath=/dev/null"), "the policy is applied to the next call: {argv}");
}

/// Test 8: the git routes need the session cookie (401) and the CSRF header (403); a body over 24 MiB is 413.
#[tokio::test]
async fn git_routes_need_session_csrf_and_bounded_bodies() {
    let server = GitTestServer::start().await;
    let client = &server.client;
    let url = client.base.clone() + routes::GIT_TRUST;

    let bare = reqwest::Client::new()
        .post(&url)
        .header(CSRF_HEADER, &client.csrf)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{}")
        .send()
        .await
        .expect("request");
    assert_eq!(bare.status(), 401, "no cookie is refused");

    let no_csrf = client
        .http
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{}")
        .send()
        .await
        .expect("request");
    assert_eq!(no_csrf.status(), 403, "no CSRF header is refused");

    let mut big = Vec::with_capacity(25 * 1024 * 1024 + 16);
    big.extend_from_slice(b"{\"pad\":\"");
    big.resize(25 * 1024 * 1024, b'x');
    big.extend_from_slice(b"\"}");
    let over = client
        .http
        .post(format!("{}{}", client.base, routes::GIT_TRUST))
        .header(CSRF_HEADER, &client.csrf)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(big)
        .send()
        .await
        .expect("request");
    assert_eq!(over.status(), 413, "a body over 24 MiB is rejected");
}

/// Test 1 (part): a session reference resolves inside the roots and is refused with 403 outside them.
#[tokio::test]
async fn session_reference_resolves_inside_roots_and_is_refused_outside() {
    let fixture = FixtureRepo::new();
    let root = std::fs::canonicalize(fixture.root()).expect("canonical fixture").display().to_string();
    let options = TestOptions {
        settings: Some(json!({ "general": { "project_roots": [root.clone()] } })),
        ..TestOptions::default()
    };
    let server = GitTestServer::start_with_options(options, fixture).await;
    let (status, body) =
        server.post(routes::CREATE_SESSION, &json!({ "agent_id": "mock", "cwd": root })).await;
    assert_eq!(status, 200, "session inside the roots: {body}");
    let inside = body["id"].clone();
    let (status, body) = server
        .post(
            routes::GIT_TRUST,
            &json!({ "repo": { "type": "session", "session_id": inside, "worktree": null } }),
        )
        .await;
    assert_eq!(status, 200, "session reference resolves: {body}");

    let outside = tempfile::tempdir().expect("outside folder");
    let (status, body) = server
        .post(
            routes::CREATE_SESSION,
            &json!({ "agent_id": "mock", "cwd": outside.path().display().to_string() }),
        )
        .await;
    assert_eq!(status, 200, "session outside the roots is created: {body}");
    let outside_id = body["id"].clone();
    let (status, body) = server
        .post(
            routes::GIT_TRUST,
            &json!({ "repo": { "type": "session", "session_id": outside_id, "worktree": null } }),
        )
        .await;
    assert_eq!(status, 403, "session outside the roots is refused: {body}");
}

/// Test 3 (part): a commit made with the CLI in the fixture, with the watcher started by `ensure_watcher`, yields a
/// change event with `head` or `refs` set.
#[tokio::test]
async fn cli_commit_publishes_head_or_refs_change() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("seed.txt", b"seed\n");
    let _ = fixture.git(&["add", "seed.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "seed"]);
    let server = GitTestServer::start_with_fixture(fixture).await;
    let root = std::fs::canonicalize(server.fixture.root()).expect("canonical fixture");
    server.server.git.ensure_watcher(&root).await.expect("watcher starts");
    let mut events = server.events().await;
    server.fixture.write_bytes("next.txt", b"next\n");
    let _ = server.fixture.git(&["add", "next.txt"]);
    let _ = server.fixture.git(&["commit", "-q", "-m", "next"]);
    let got = collect_git(&mut events, Duration::from_secs(3)).await;
    let moved = got
        .iter()
        .any(|e| matches!(e, GitEvent::Changed { head: true, .. } | GitEvent::Changed { refs: true, .. }));
    assert!(moved, "a CLI commit yields a head or refs change: {got:?}");
}

/// Test 5 (part): trust is per server run; a second server on the same data directory asks again.
#[tokio::test]
async fn trust_is_not_persisted_across_a_restart() {
    let fixture = FixtureRepo::new();
    fixture.write_bytes("a.txt", b"a\n");
    let _ = fixture.git(&["add", "a.txt"]);
    let _ = fixture.git(&["commit", "-q", "-m", "init"]);
    let _ = fixture.git(&["config", "filter.x.clean", "touch marker"]);
    fixture.write_bytes(".gitattributes", b"* filter=x\n");
    let server = GitTestServer::start_with_fixture(fixture).await;
    let (status, _) =
        server.post(routes::GIT_TRUST, &json!({ "repo": project_ref(server.project.as_str()) })).await;
    assert_eq!(status, 200);
    let root = std::fs::canonicalize(server.fixture.root()).expect("canonical fixture");
    assert!(server.server.git.is_trusted(&root), "trusted in this run");
    let GitTestServer { server, .. } = server;
    let data = server.shutdown();
    let restarted = TestServer::start_on(Some(data)).await;
    let root_again = std::fs::canonicalize(root).expect("canonical");
    assert!(!restarted.git.is_trusted(&root_again), "a restarted server asks again");
}
