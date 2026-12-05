//! Shared helpers of the end-to-end script: the session state, request builders and the git CLI oracle.

use dirigent_git::testkit::FixtureRepo;
use dirigent_protocol::routes;
use dirigent_types::{DiffFiles, FileDiff, RepoStatus};
use serde_json::{Value, json};

use crate::git_support::GitTestServer;
use crate::support::TestOptions;

/// The state the script carries from one step to the next.
pub struct Session {
    pub server: GitTestServer,
}

/// Settings with a commit author, so commits and merges do not depend on the machine's git identity.
pub fn settings_with_author(root: &str) -> Value {
    json!({
        "general": { "project_roots": [root] },
        "git": { "author": { "name": "Tester", "email": "tester@example.com" } },
    })
}

impl Session {
    /// Starts the server over a fresh fixture: a README of twelve lines and one commit on `main`.
    pub async fn start() -> Session {
        let fixture = FixtureRepo::new();
        fixture.write_bytes("README.md", readme().as_bytes());
        let _ = fixture.git(&["add", "README.md"]);
        let _ = fixture.git(&["commit", "-q", "-m", "init"]);
        let root = std::fs::canonicalize(fixture.root()).expect("canonical fixture").display().to_string();
        let options = TestOptions { settings: Some(settings_with_author(&root)), ..TestOptions::default() };
        let server = GitTestServer::start_with_options(options, fixture).await;
        Session { server }
    }

    /// The project reference of the fixture.
    pub fn repo(&self) -> Value {
        json!({ "type": "project", "project_id": self.server.project.as_str(), "worktree": null })
    }

    /// POSTs to a git route and asserts status 200; returns the body.
    pub async fn ok(&self, route: &str, body: Value) -> Value {
        let (status, reply) = self.server.post(route, &body).await;
        assert_eq!(status, 200, "{route} with {body}: {reply}");
        reply
    }

    /// POSTs to a git route and returns the status and body without asserting.
    pub async fn raw(&self, route: &str, body: Value) -> (u16, Value) {
        self.server.post(route, &body).await
    }

    /// The root of the fixture repository.
    pub fn root(&self) -> std::path::PathBuf {
        self.server.fixture.root().to_path_buf()
    }

    /// The fixture, for CLI oracle commands.
    pub fn fx(&self) -> &FixtureRepo {
        &self.server.fixture
    }

    /// The diff of one file in the work tree against the index, as the server returns it.
    pub async fn diff_file(&self, path: &str, scope: Value) -> FileDiff {
        let body = self
            .ok(routes::GIT_DIFF_FILE, json!({ "repo": self.repo(), "scope": scope, "path": path }))
            .await;
        serde_json::from_value(body).expect("a FileDiff")
    }

    /// The changed files of a scope, as the server returns them.
    pub async fn diff_files(&self, scope: Value) -> DiffFiles {
        let body = self.ok(routes::GIT_DIFF_FILES, json!({ "repo": self.repo(), "scope": scope })).await;
        serde_json::from_value(body).expect("DiffFiles")
    }

    /// The repository status with untracked files listed, as `git/status` answers it.
    pub async fn status(&self) -> RepoStatus {
        let body = self.ok(routes::GIT_STATUS, json!({ "repo": self.repo(), "all_untracked": true })).await;
        serde_json::from_value(body["status"].clone()).expect("a RepoStatus")
    }
}

/// The CLI oracle: `git status --porcelain=v2 -z` of a repository, as text.
pub fn porcelain(fx: &FixtureRepo) -> String {
    fx.git(&["status", "--porcelain=v2", "-z"])
}

/// The README used by the script: twelve numbered lines, so two edits far apart give two hunks.
pub fn readme() -> String {
    (1..=12).fold(String::new(), |mut out, i| {
        use std::fmt::Write as _;
        let _ = writeln!(out, "line {i}");
        out
    })
}

/// Writes `content` as the editor would: a plain file write in the fixture directory.
pub fn save(fx: &FixtureRepo, rel: &str, content: &str) {
    fx.write_bytes(rel, content.as_bytes());
}
