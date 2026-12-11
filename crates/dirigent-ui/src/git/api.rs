//! Typed wrappers of the git routes used by the Git panel. Each route has a pure `request_*` builder, which the tests
//! check against golden JSON, and an async wrapper that sends the body with the CSRF header and applies the answer
//! to `GitState`. Errors go to `ctx.error`. A 409 on a hunk request reloads the status once.
//!
//! Only some wrappers have a caller yet; the rest are used by the tab tasks (GIT26 to GIT30).

#![allow(dead_code)] // Builders and wrappers for the tab tasks that follow; each is covered by a golden test.

use dirigent_protocol::api::{
    Ack, GitBranchCreateRequest, GitCheckoutRequest, GitCommitMessageCancel, GitCommitMessageRequest,
    GitCommitMessageResponse, GitCommitRequest, GitCommitResponse, GitDiffFileRequest, GitDiscardRequest,
    GitDiscardResponse, GitHunksRequest, GitInfoResponse, GitInitRequest, GitPathsRequest, GitRepoRequest,
    GitStashPushRequest, GitStatusRequest, GitStatusResponse, RepoRef,
};
use dirigent_protocol::routes;
use dirigent_types::{DiffScope, FileDiff, RepoStatus};
use leptos::prelude::*;
use serde::Serialize;
use serde_json::{Map, Value};

use super::state::{Load, Selection};
use super::trust_logic::{PendingGitOp, is_trust_error, status_from_response, trust_request};
use crate::api::{CommandError, post, post_lenient};
use crate::app::Ctx;

/// Body of `git/status`.
#[must_use]
pub fn request_status(repo: RepoRef) -> GitStatusRequest {
    GitStatusRequest { repo, all_untracked: false }
}

/// Body of `git/init`.
#[must_use]
pub fn request_init(repo: RepoRef, initial_branch: Option<String>) -> GitInitRequest {
    GitInitRequest { repo, initial_branch }
}

/// Body of `git/info`: an empty JSON object.
#[must_use]
pub fn request_info() -> Value {
    Value::Object(Map::new())
}

/// Body of `git/diff/file`.
#[must_use]
pub fn request_diff_file(repo: RepoRef, scope: DiffScope, path: String) -> GitDiffFileRequest {
    GitDiffFileRequest { repo, scope, path, context: None, ignore_whitespace: None }
}

/// Body of `git/stage` and `git/unstage`.
#[must_use]
pub fn request_paths(repo: RepoRef, paths: Vec<String>) -> GitPathsRequest {
    GitPathsRequest { repo, paths }
}

/// Body of `git/stage-hunks`, `git/unstage-hunks` and `git/discard-hunks`. `token` is the `FileDiff.token` the user saw.
#[must_use]
pub fn request_hunks(
    repo: RepoRef,
    scope: DiffScope,
    path: String,
    token: String,
    hunks: Vec<u32>,
    confirm: bool,
) -> GitHunksRequest {
    GitHunksRequest { repo, scope, path, token, hunks, confirm }
}

/// Body of `git/discard`.
#[must_use]
pub fn request_discard(
    repo: RepoRef,
    paths: Vec<String>,
    include_untracked: bool,
    confirm: bool,
) -> GitDiscardRequest {
    GitDiscardRequest { repo, paths, confirm, include_untracked }
}

/// Body of `git/commit`.
#[must_use]
pub fn request_commit(
    repo: RepoRef,
    message: String,
    paths: Vec<String>,
    amend: bool,
    signoff: bool,
) -> GitCommitRequest {
    GitCommitRequest { repo, message, paths, amend, allow_empty: false, signoff }
}

/// Body of `git/branch/create`.
#[must_use]
pub fn request_branch_create(
    repo: RepoRef,
    name: String,
    start: Option<String>,
    checkout: bool,
) -> GitBranchCreateRequest {
    GitBranchCreateRequest { repo, name, start, checkout }
}

/// Body of `git/checkout`.
#[must_use]
pub fn request_checkout(repo: RepoRef, target: String, stash_first: bool) -> GitCheckoutRequest {
    GitCheckoutRequest { repo, target, stash_first }
}

/// Body of `git/stash/push`.
#[must_use]
pub fn request_stash_push(
    repo: RepoRef,
    message: Option<String>,
    include_untracked: bool,
    keep_index: bool,
) -> GitStashPushRequest {
    GitStashPushRequest { repo, message, include_untracked, keep_index }
}

/// The CSRF token for a state-changing call.
fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

/// If `err` is the server's repository-trust refusal, remembers the refused operation `op` (route + body)
/// for the "Trust repository" button and returns true — the caller must not report the error anywhere
/// else, the panel shows the offer instead. Any other error returns false and is reported as before.
pub(crate) fn capture_trust(ctx: Ctx, err: &CommandError, op: Option<PendingGitOp>) -> bool {
    if is_trust_error(err.status, &err.message) {
        ctx.state.update(|s| s.git.note_trust(err.message.clone(), op));
        ctx.error.set(None);
        true
    } else {
        false
    }
}

/// The pending-operation form of one request body: the route and the JSON it was sent with, so it can be
/// replayed verbatim after trusting the repository.
pub(crate) fn pending_op<B: Serialize>(path: &'static str, body: &B) -> PendingGitOp {
    PendingGitOp { path, body: serde_json::to_value(body).unwrap_or(Value::Null) }
}

/// "Trust repository": confirms the repository's config for this server run (`git/trust`), then replays
/// the refused operation remembered in the state, if any. A failed trust keeps the offer (and the
/// operation) so the user can retry or dismiss it.
pub async fn trust_and_retry(ctx: Ctx) {
    let Some(repo) = ctx.state.with_untracked(|s| s.git.repo.clone()) else {
        ctx.state.update(|s| s.git.clear_trust());
        return;
    };
    let body: GitRepoRequest = trust_request(repo);
    match post::<_, Ack>(routes::GIT_TRUST, Some(&csrf(ctx)), &body).await {
        Ok(_) => {
            let pending = ctx.state.with_untracked(|s| s.git.pending_op.clone());
            ctx.state.update(|s| s.git.clear_trust());
            ctx.error.set(None);
            if let Some(op) = pending {
                ctx.state.update(|s| s.git.begin());
                let replayed = post_lenient(op.path, Some(&csrf(ctx)), &op.body).await;
                ctx.state.update(|s| s.git.end());
                match replayed {
                    Ok(answer) => {
                        if let Some(value) = &answer
                            && let Some(status) = status_from_response(value)
                        {
                            ctx.state.update(|s| s.git.set_status(status));
                        }
                        ctx.error.set(None);
                        let _ = refresh(ctx).await;
                    }
                    Err(err) => {
                        // A second trust refusal cannot happen for a just-trusted repo; anything else is
                        // reported like the original call would have been.
                        if !capture_trust(ctx, &err, Some(op)) {
                            ctx.error.set(Some(err.message));
                        }
                    }
                }
            }
        }
        Err(err) => ctx.error.set(Some(err.message)),
    }
}

/// Sends a command whose answer is a status, stores the status and clears the error banner. Errors go to the banner.
async fn call_status<B>(ctx: Ctx, path: &'static str, body: &B) -> Result<RepoStatus, CommandError>
where
    B: Serialize + ?Sized,
{
    ctx.state.update(|s| s.git.begin());
    let result = post::<B, GitStatusResponse>(path, Some(&csrf(ctx)), body).await;
    ctx.state.update(|s| s.git.end());
    match result {
        Ok(response) => {
            ctx.state.update(|s| s.git.set_status(response.status.clone()));
            ctx.error.set(None);
            Ok(response.status)
        }
        Err(err) => {
            ctx.error.set(Some(err.message.clone()));
            Err(err)
        }
    }
}

/// Reads `git/status` of `repo` and stores it.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn status(ctx: Ctx, repo: RepoRef) -> Result<RepoStatus, CommandError> {
    call_status(ctx, routes::GIT_STATUS, &request_status(repo)).await
}

/// Creates a repository in the folder of `repo`, then reads its status.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn init(
    ctx: Ctx,
    repo: RepoRef,
    initial_branch: Option<String>,
) -> Result<RepoStatus, CommandError> {
    call_status(ctx, routes::GIT_INIT, &request_init(repo, initial_branch)).await
}

/// Reads whether git is installed and its version.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn info(ctx: Ctx) -> Result<GitInfoResponse, CommandError> {
    let result = post::<Value, GitInfoResponse>(routes::GIT_INFO, Some(&csrf(ctx)), &request_info()).await;
    if let Err(err) = &result {
        ctx.error.set(Some(err.message.clone()));
    }
    result
}

/// Loads the diff of the selected file into `GitState.diff`. The state shows `Loading` while the request runs.
pub async fn load_diff(ctx: Ctx, repo: RepoRef, selection: Selection) {
    ctx.state.update(|s| s.git.diff = Load::Loading);
    let body = request_diff_file(repo, selection.scope, selection.path);
    let result = post::<GitDiffFileRequest, FileDiff>(routes::GIT_DIFF_FILE, Some(&csrf(ctx)), &body).await;
    match result {
        Ok(file) => ctx.state.update(|s| s.git.diff = Load::Ready(file)),
        Err(err) => {
            ctx.error.set(Some(err.message.clone()));
            ctx.state.update(|s| s.git.diff = Load::Failed(err.message));
        }
    }
}

/// Stages whole files. A trust refusal is captured for the "Trust repository" button (the banner
/// `call_status` just set is cleared again by the capture).
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn stage(ctx: Ctx, repo: RepoRef, paths: Vec<String>) -> Result<RepoStatus, CommandError> {
    let body = request_paths(repo, paths);
    match call_status(ctx, routes::GIT_STAGE, &body).await {
        Err(err) => {
            let _ = capture_trust(ctx, &err, Some(pending_op(routes::GIT_STAGE, &body)));
            Err(err)
        }
        ok => ok,
    }
}

/// Unstages whole files.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn unstage(ctx: Ctx, repo: RepoRef, paths: Vec<String>) -> Result<RepoStatus, CommandError> {
    let body = request_paths(repo, paths);
    match call_status(ctx, routes::GIT_UNSTAGE, &body).await {
        Err(err) => {
            let _ = capture_trust(ctx, &err, Some(pending_op(routes::GIT_UNSTAGE, &body)));
            Err(err)
        }
        ok => ok,
    }
}

/// Appends whole files to `.gitignore`.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn ignore(ctx: Ctx, repo: RepoRef, paths: Vec<String>) -> Result<RepoStatus, CommandError> {
    let body = request_paths(repo, paths);
    match call_status(ctx, routes::GIT_IGNORE_FILE, &body).await {
        Err(err) => {
            let _ = capture_trust(ctx, &err, Some(pending_op(routes::GIT_IGNORE_FILE, &body)));
            Err(err)
        }
        ok => ok,
    }
}

/// Discards changes of whole files. The server answers `performed: false` with a preview until `confirm` is true.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn discard(
    ctx: Ctx,
    repo: RepoRef,
    paths: Vec<String>,
    include_untracked: bool,
    confirm: bool,
) -> Result<GitDiscardResponse, CommandError> {
    let body = request_discard(repo, paths, include_untracked, confirm);
    let result =
        post::<GitDiscardRequest, GitDiscardResponse>(routes::GIT_DISCARD, Some(&csrf(ctx)), &body).await;
    match &result {
        Ok(response) => {
            if let Some(status) = &response.status {
                ctx.state.update(|s| s.git.set_status(status.clone()));
            }
            ctx.error.set(None);
        }
        Err(err) => {
            if !capture_trust(ctx, err, Some(pending_op(routes::GIT_DISCARD, &body))) {
                ctx.error.set(Some(err.message.clone()));
            }
        }
    }
    result
}

/// Reads the status and, when a file is selected, its diff again.
///
/// # Errors
///
/// Returns the status request's error.
pub async fn refresh(ctx: Ctx) -> Result<RepoStatus, CommandError> {
    let repo = ctx.state.with_untracked(|s| s.git.repo.clone());
    let Some(repo) = repo else {
        return Err(CommandError { status: 0, message: "No repository selected.".to_owned() });
    };
    let status = status(ctx, repo.clone()).await?;
    let selection = ctx.state.with_untracked(|s| s.git.selection.clone());
    if let Some(selection) = selection {
        load_diff(ctx, repo, selection).await;
    }
    Ok(status)
}

/// Stages, unstages or discards hunks of one file. `confirm` must be true for a discard the user
/// confirmed in the dialog (the server refuses an unconfirmed discard with 409). A 409 means the diff
/// moved on: the status is reloaded once — unless it is the repository-trust refusal, which is captured
/// for the trust button instead of being masked as a stale diff.
///
/// # Errors
///
/// Returns the server's error; the banner shows it too.
pub async fn hunks(
    ctx: Ctx,
    path: &'static str,
    repo: RepoRef,
    scope: DiffScope,
    file: &FileDiff,
    hunks: Vec<u32>,
    confirm: bool,
) -> Result<RepoStatus, CommandError> {
    let body = request_hunks(repo, scope, file.path.clone(), file.token.clone(), hunks, confirm);
    match call_status(ctx, path, &body).await {
        Err(err) if is_trust_error(err.status, &err.message) => {
            let _ = capture_trust(ctx, &err, Some(pending_op(path, &body)));
            Err(err)
        }
        Err(err) if err.status == 409 => {
            let _ = refresh(ctx).await;
            Err(err)
        }
        other => other,
    }
}

/// Commits the index (or the amended last commit) with `body`. Stores the returned status.
///
/// # Errors
///
/// Returns the server's error; a 400 carries the hook output in its message.
pub async fn commit(ctx: Ctx, body: GitCommitRequest) -> Result<GitCommitResponse, CommandError> {
    ctx.state.update(|s| s.git.begin());
    let result =
        post::<GitCommitRequest, GitCommitResponse>(routes::GIT_COMMIT, Some(&csrf(ctx)), &body).await;
    ctx.state.update(|s| s.git.end());
    match result {
        Ok(response) => {
            ctx.state.update(|s| s.git.set_status(response.status.clone()));
            ctx.error.set(None);
            Ok(response)
        }
        Err(err) => {
            let _ = capture_trust(ctx, &err, Some(pending_op(routes::GIT_COMMIT, &body)));
            Err(err)
        }
    }
}

/// Asks the agent for a commit message of the staged diff. `request_id` lets `commit_message_cancel` stop it.
///
/// # Errors
///
/// Returns the server's error.
pub async fn commit_message(
    ctx: Ctx,
    repo: RepoRef,
    request_id: String,
) -> Result<GitCommitMessageResponse, CommandError> {
    let body = GitCommitMessageRequest { repo, paths: Vec::new(), agent_id: None, request_id };
    post::<GitCommitMessageRequest, GitCommitMessageResponse>(
        routes::GIT_COMMIT_MESSAGE,
        Some(&csrf(ctx)),
        &body,
    )
    .await
}

/// Cancels the commit-message generation with `request_id`.
///
/// # Errors
///
/// Returns the server's error.
pub async fn commit_message_cancel(ctx: Ctx, request_id: String) -> Result<Value, CommandError> {
    let body = GitCommitMessageCancel { request_id };
    post::<GitCommitMessageCancel, Value>(routes::GIT_COMMIT_MESSAGE_CANCEL, Some(&csrf(ctx)), &body).await
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::RepoRef;
    use dirigent_types::{DiffScope, ProjectId, SessionId};
    use serde_json::json;

    use super::*;

    fn project() -> RepoRef {
        RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
    }

    fn session() -> RepoRef {
        RepoRef::Session { session_id: SessionId::new("s1"), worktree: None }
    }

    fn body<T: serde::Serialize>(value: &T) -> serde_json::Value {
        serde_json::to_value(value).unwrap_or(serde_json::Value::Null)
    }

    #[test]
    fn status_project_golden() {
        let expected = json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "all_untracked": false});
        assert_eq!(body(&request_status(project())), expected);
    }

    #[test]
    fn status_session_golden() {
        let expected = json!({"repo": {"type": "session", "session_id": "s1", "worktree": null}, "all_untracked": false});
        assert_eq!(body(&request_status(session())), expected);
    }

    #[test]
    fn init_golden() {
        let expected = json!({"repo": {"type": "session", "session_id": "s1", "worktree": null}, "initial_branch": "main"});
        assert_eq!(body(&request_init(session(), Some("main".to_owned()))), expected);
    }

    #[test]
    fn info_golden_is_empty_object() {
        assert_eq!(request_info(), json!({}));
    }

    #[test]
    fn diff_file_golden() {
        let scope = DiffScope::Commit { rev: "abc".to_owned() };
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "scope": {"type": "commit", "rev": "abc"},
            "path": "a.rs",
            "context": null,
            "ignore_whitespace": null
        });
        assert_eq!(body(&request_diff_file(project(), scope, "a.rs".to_owned())), expected);
    }

    #[test]
    fn stage_paths_golden() {
        let expected =
            json!({"repo": {"type": "project", "project_id": "p1", "worktree": null}, "paths": ["a.rs"]});
        assert_eq!(body(&request_paths(project(), vec!["a.rs".to_owned()])), expected);
    }

    #[test]
    fn stage_hunks_golden() {
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "scope": {"type": "work_tree"},
            "path": "a.rs",
            "token": "t1",
            "hunks": [0, 2],
            "confirm": false
        });
        let req = request_hunks(
            project(),
            DiffScope::WorkTree,
            "a.rs".to_owned(),
            "t1".to_owned(),
            vec![0, 2],
            false,
        );
        assert_eq!(body(&req), expected);
    }

    #[test]
    fn discard_hunks_carry_the_confirmation() {
        // Regression test (audit 06 F05): a confirmed hunk discard must send confirm:true — with false the
        // server refuses with 409 and the button could never work.
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "scope": {"type": "work_tree"},
            "path": "a.rs",
            "token": "t1",
            "hunks": [1],
            "confirm": true
        });
        let req =
            request_hunks(project(), DiffScope::WorkTree, "a.rs".to_owned(), "t1".to_owned(), vec![1], true);
        assert_eq!(body(&req), expected);
    }

    #[test]
    fn discard_golden_with_confirm() {
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "paths": ["a.rs"],
            "confirm": true,
            "include_untracked": false
        });
        assert_eq!(body(&request_discard(project(), vec!["a.rs".to_owned()], false, true)), expected);
    }

    #[test]
    fn commit_golden() {
        let expected = json!({
            "repo": {"type": "session", "session_id": "s1", "worktree": null},
            "message": "m",
            "paths": [],
            "amend": false,
            "allow_empty": false,
            "signoff": true
        });
        assert_eq!(body(&request_commit(session(), "m".to_owned(), Vec::new(), false, true)), expected);
    }

    #[test]
    fn branch_create_golden() {
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "name": "feat",
            "start": null,
            "checkout": true
        });
        assert_eq!(body(&request_branch_create(project(), "feat".to_owned(), None, true)), expected);
    }

    #[test]
    fn checkout_golden() {
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "target": "main",
            "stash_first": false
        });
        assert_eq!(body(&request_checkout(project(), "main".to_owned(), false)), expected);
    }

    #[test]
    fn stash_push_golden() {
        let expected = json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "message": null,
            "include_untracked": true,
            "keep_index": false
        });
        assert_eq!(body(&request_stash_push(project(), None, true, false)), expected);
    }
}
