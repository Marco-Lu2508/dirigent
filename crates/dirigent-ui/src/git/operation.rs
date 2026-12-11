//! The banner of an operation in progress (merge or rebase): the conflict count, Continue, Abort and the conflicted
//! files. The rule is in `vm` and is tested natively; the component calls `git/continue` and `git/abort`.

use dirigent_protocol::api::{GitOperationRef, GitOperationResponse, GitStatusResponse, RepoRef};
use dirigent_protocol::routes;
use dirigent_types::OperationKind;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::api;
use super::confirm::ConfirmDialog;
use crate::api::post;
use crate::app::Ctx;
use crate::git::api::{capture_trust, pending_op};

/// Pure rules of the banner; no signals or browser calls.
pub(crate) mod vm {
    use dirigent_types::{OperationKind, RepoStatus};

    /// What the banner shows for an operation in progress.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Banner {
        /// The operation: merge or rebase.
        pub kind: OperationKind,
        /// Text of the banner, for example `Merge in progress: 2 conflicts left`.
        pub text: String,
        /// Entries still in conflict.
        pub conflicts: usize,
        /// True when no conflict is left, so the operation can continue.
        pub can_continue: bool,
    }

    /// Banner of `status`, or `None` when no operation is in progress.
    #[must_use]
    pub fn banner(status: &RepoStatus) -> Option<Banner> {
        let kind = status.operation?;
        let conflicts = status.entries.iter().filter(|e| e.conflict.is_some()).count();
        let what = match kind {
            OperationKind::Merge => "Merge",
            OperationKind::Rebase => "Rebase",
        };
        let noun = if conflicts == 1 { "conflict" } else { "conflicts" };
        Some(Banner {
            kind,
            text: format!("{what} in progress: {conflicts} {noun} left"),
            conflicts,
            can_continue: conflicts == 0,
        })
    }
}

/// Body of `git/continue` and `git/abort`.
#[must_use]
pub fn request_operation(repo: RepoRef, kind: OperationKind) -> GitOperationRef {
    GitOperationRef { repo, operation: kind }
}

/// Operation banner. Shows nothing when no operation is in progress.
#[component]
pub fn OperationBanner(ctx: Ctx) -> impl IntoView {
    let confirm_abort = RwSignal::new(false);
    let status = move || ctx.state.with(|s| s.git.status.clone());
    let banner = move || status().as_ref().and_then(vm::banner);
    let kind = move || banner().map(|b| b.kind);
    let conflict_paths = move || {
        status().map_or_else(Vec::new, |st| {
            st.entries.into_iter().filter(|e| e.conflict.is_some()).map(|e| e.path).collect::<Vec<String>>()
        })
    };

    let run_continue = move || {
        let (Some(repo), Some(kind)) = (ctx.state.with_untracked(|s| s.git.repo.clone()), kind()) else {
            return;
        };
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            let body = request_operation(repo, kind);
            match post::<_, GitOperationResponse>(routes::GIT_CONTINUE, Some(&token), &body).await {
                Ok(answer) if answer.completed => {
                    ctx.state.update(|s| s.git.set_status(answer.status));
                    ctx.error.set(None);
                }
                // Not finished: the remaining conflicts stay visible; refresh and keep the banner.
                Ok(_) => {
                    let _ = api::refresh(ctx).await;
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_CONTINUE, &body))) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    };

    let run_abort = move || {
        confirm_abort.set(false);
        let (Some(repo), Some(kind)) = (ctx.state.with_untracked(|s| s.git.repo.clone()), kind()) else {
            return;
        };
        let token = ctx.csrf.get_untracked();
        spawn_local(async move {
            let body = request_operation(repo, kind);
            match post::<_, GitStatusResponse>(routes::GIT_ABORT, Some(&token), &body).await {
                Ok(answer) => {
                    ctx.state.update(|s| s.git.set_status(answer.status));
                    ctx.error.set(None);
                }
                Err(err) => {
                    if !capture_trust(ctx, &err, Some(pending_op(routes::GIT_ABORT, &body))) {
                        ctx.error.set(Some(err.message));
                    }
                }
            }
        });
    };

    view! {
        <Show when=move || banner().is_some()>
            <div class="git-card git-operation" role="status">
                <p>{move || banner().map_or_else(String::new, |b| b.text)}</p>
                <div class="git-operation-actions">
                    <button
                        type="button"
                        class="git-button"
                        disabled=move || !banner().is_some_and(|b| b.can_continue)
                        on:click=move |_| run_continue()
                    >
                        "Continue"
                    </button>
                    <button type="button" class="git-button danger" on:click=move |_| confirm_abort.set(true)>
                        "Abort"
                    </button>
                </div>
                <ul class="git-list">
                    {move || {
                        conflict_paths()
                            .into_iter()
                            .map(|path| {
                                let open = path.clone();
                                view! {
                                    <li>
                                        <button
                                            type="button"
                                            class="git-button link"
                                            on:click=move |_| {
                                                ctx.state.update(|s| s.git.merge_path = Some(open.clone()));
                                            }
                                        >
                                            {path}
                                        </button>
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
            </div>
        </Show>
        <Show when=move || confirm_abort.get()>
            <ConfirmDialog
                title="Abort the operation?".to_owned()
                items=vec!["Discard the merge and return to the state before it?".to_owned()]
                confirm_label="Abort".to_owned()
                on_confirm=Callback::new(move |()| run_abort())
                on_cancel=Callback::new(move |()| confirm_abort.set(false))
            />
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{ConflictKind, FileStatus, HeadInfo, OperationKind, RepoStatus, StatusEntry};

    use super::vm::banner;

    fn conflicted(path: &str) -> StatusEntry {
        StatusEntry {
            path: path.to_owned(),
            orig_path: None,
            index: Some(FileStatus::Modified),
            worktree: Some(FileStatus::Modified),
            conflict: Some(ConflictKind::BothModified),
            untracked: false,
        }
    }

    fn status(operation: Option<OperationKind>, entries: Vec<StatusEntry>) -> RepoStatus {
        RepoStatus {
            root: "/r".to_owned(),
            head: HeadInfo {
                branch: Some("main".to_owned()),
                oid: None,
                detached: false,
                unborn: false,
                upstream: None,
                ahead: None,
                behind: None,
            },
            entries,
            operation,
            truncated: false,
            revision: 1,
        }
    }

    #[test]
    fn banner_text_and_continue_follow_the_conflict_count() {
        let two = status(Some(OperationKind::Merge), vec![conflicted("a"), conflicted("b")]);
        let b = banner(&two).expect("merge is in progress");
        assert_eq!(b.text, "Merge in progress: 2 conflicts left");
        assert!(!b.can_continue);
        let one = status(Some(OperationKind::Rebase), vec![conflicted("a")]);
        assert_eq!(banner(&one).expect("rebase").text, "Rebase in progress: 1 conflict left");
        let none = status(Some(OperationKind::Merge), vec![]);
        assert!(banner(&none).expect("merge").can_continue);
        assert_eq!(banner(&status(None, vec![conflicted("a")])), None);
    }
}
