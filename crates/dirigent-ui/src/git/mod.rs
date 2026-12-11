//! The Git panel: repository picker, the repository check, the tabs and the active tab. The 30 s refresh timer is
//! browser glue behind the wasm cfg; the native build keeps the pure parts.

pub mod state;

// The diff types of `dirigent-diff` are used by the diff view (GIT26); linked here so the dependency is not unused.
use dirigent_diff as _;

mod api;
mod branches;
mod changes;
mod commit_box;
mod confirm;
pub(crate) mod diff_view;
pub(crate) mod diff_vm;
mod image_diff;
mod log;
mod merge;
mod operation;
mod stash;
mod trust_logic;
mod worktrees;

use branches::BranchesTab;
use changes::ChangesTab;
use dirigent_protocol::api::{GitInfoResponse, RepoRef};
use leptos::prelude::*;
use leptos::task::spawn_local;
use log::LogTab;
use merge::MergeEditor;
use operation::OperationBanner;
use stash::StashTab;
use state::GitTab;
pub(crate) use worktrees::WorktreeSwitcher;
use worktrees::WorktreesTab;

use crate::app::Ctx;

/// Label of each tab, in tab-bar order.
pub const TABS: [(GitTab, &str); 5] = [
    (GitTab::Changes, "Changes"),
    (GitTab::Log, "Log"),
    (GitTab::Branches, "Branches"),
    (GitTab::Stash, "Stash"),
    (GitTab::Worktrees, "Worktrees"),
];

/// The picker value of a repository: `project:<id>` or `session:<id>`.
#[must_use]
pub fn repo_value(repo: &RepoRef) -> String {
    match repo {
        RepoRef::Project { project_id, .. } => format!("project:{}", project_id.0),
        RepoRef::Session { session_id, .. } => format!("session:{}", session_id.0),
    }
}

/// The repository of a picker value, if the value is well formed.
#[must_use]
pub fn repo_from_value(value: &str) -> Option<RepoRef> {
    if let Some(id) = value.strip_prefix("project:") {
        return Some(RepoRef::Project { project_id: dirigent_types::ProjectId::new(id), worktree: None });
    }
    value
        .strip_prefix("session:")
        .map(|id| RepoRef::Session { session_id: dirigent_types::SessionId::new(id), worktree: None })
}

/// Git panel: repository picker, the `git/info` check, the repository check and the tabs.
#[component]
pub fn GitPanel(ctx: Ctx) -> impl IntoView {
    let info = RwSignal::new(None::<GitInfoResponse>);
    let not_repo = RwSignal::new(false);
    spawn_local(async move {
        if let Ok(found) = api::info(ctx).await {
            info.set(Some(found));
        }
    });
    // Reloads when the repository changes or the status is stale; a failed reload does not repeat by itself.
    let target =
        Memo::new(move |_| ctx.state.with(|s| (s.git.repo.clone(), s.git.stale || s.git.status.is_none())));
    Effect::new(move |_| {
        let (repo, needs) = target.get();
        if needs && repo.is_some() {
            spawn_local(async move {
                match api::refresh(ctx).await {
                    Ok(_) => not_repo.set(false),
                    // The server answers "not a repository" with 400; other 400s also land here, see the notes.
                    Err(err) => not_repo.set(err.status == 400),
                }
            });
        }
    });
    #[cfg(target_arch = "wasm32")]
    {
        use std::time::Duration;
        if let Ok(handle) = set_interval_with_handle(
            move || {
                if ctx.state.with_untracked(|s| s.git.repo.is_some()) {
                    spawn_local(async move {
                        let _ = api::refresh(ctx).await;
                    });
                }
            },
            Duration::from_secs(30),
        ) {
            on_cleanup(move || handle.clear());
        }
    }
    let body = move || gate(ctx, info, not_repo);
    view! {
        <section class="git-panel" aria-label="Git">
            <h2>"Git"</h2>
            <RepoPicker ctx=ctx />
            <OperationBanner ctx=ctx />
            <TrustOffer ctx=ctx />
            {body}
        </section>
    }
}

/// The repository-trust offer (audit 06 F02): shown while the server's trust refusal is remembered in
/// the state. "Trust repository" confirms the repository (`git/trust`) and replays the refused operation.
#[component]
fn TrustOffer(ctx: Ctx) -> impl IntoView {
    view! {
        <Show when=move || ctx.state.with(|s| s.git.trust_needed.is_some())>
            <div class="git-card" role="alert">
                <p>{move || ctx.state.with(|s| s.git.trust_needed.clone().unwrap_or_default())}</p>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| spawn_local(async move { api::trust_and_retry(ctx).await })
                >
                    "Trust repository"
                </button>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| ctx.state.update(|s| s.git.clear_trust())
                >
                    "Dismiss"
                </button>
            </div>
        </Show>
    }
}

/// What the panel shows below the picker: the git check, the repository check, then the merge editor or the tabs.
fn gate(ctx: Ctx, info: RwSignal<Option<GitInfoResponse>>, not_repo: RwSignal<bool>) -> impl IntoView {
    if let Some(found) = info.get().filter(|found| !found.installed || found.too_old) {
        let text = if found.installed {
            format!("git {} or newer is required.", found.min_version)
        } else {
            "git is not installed on this machine.".to_owned()
        };
        return view! { <div class="git-card"><p>{text}</p></div> }.into_any();
    }
    if ctx.state.with(|s| s.git.repo.is_none()) {
        return view! { <p class="muted">"Choose a repository to see its changes."</p> }.into_any();
    }
    if not_repo.get() {
        return view! {
            <div class="git-card">
                <p>"This folder is not a Git repository."</p>
                <button
                    type="button"
                    class="git-button"
                    on:click=move |_| {
                        let repo = ctx.state.with_untracked(|s| s.git.repo.clone());
                        if let Some(repo) = repo {
                            spawn_local(async move {
                                if api::init(ctx, repo, None).await.is_ok() {
                                    not_repo.set(false);
                                }
                            });
                        }
                    }
                >
                    "Create repository"
                </button>
            </div>
        }
        .into_any();
    }
    let merge_path = ctx.state.with(|s| s.git.merge_path.clone());
    if let Some(path) = merge_path {
        return view! {
            <button type="button" class="git-button" on:click=move |_| ctx.state.update(|s| s.git.merge_path = None)>
                "Back to changes"
            </button>
            <MergeEditor ctx=ctx path=path />
        }
        .into_any();
    }
    view! {
        <nav class="git-tabs" aria-label="Git tabs">
            {TABS
                .iter()
                .map(|(tab, label)| {
                    let tab = *tab;
                    let current = move || ctx.state.with(|s| s.git.tab) == tab;
                    view! {
                        <button
                            type="button"
                            class="git-tab"
                            aria-current=move || if current() { "page" } else { "false" }
                            on:click=move |_| ctx.state.update(|s| s.git.tab = tab)
                        >
                            {*label}
                        </button>
                    }
                })
                .collect_view()}
        </nav>
        {move || match ctx.state.with(|s| s.git.tab) {
            GitTab::Changes => view! { <ChangesTab ctx=ctx /> }.into_any(),
            GitTab::Log => view! { <LogTab ctx=ctx /> }.into_any(),
            GitTab::Branches => view! { <BranchesTab ctx=ctx /> }.into_any(),
            GitTab::Stash => view! { <StashTab ctx=ctx /> }.into_any(),
            GitTab::Worktrees => view! { <WorktreesTab ctx=ctx /> }.into_any(),
        }}
    }
    .into_any()
}

/// Repository picker: every project, plus the open session's folder when the session has no project.
#[component]
fn RepoPicker(ctx: Ctx) -> impl IntoView {
    let options = move || {
        let mut options: Vec<(String, String)> = ctx
            .state
            .with(|s| s.projects.iter().map(|p| (format!("project:{}", p.id.0), p.name.clone())).collect());
        let session = ctx.state.with(|s| {
            let open = s.open.as_ref()?;
            let session = s.sessions.iter().find(|x| &x.id == open)?;
            session.project_id.is_none().then(|| (session.id.clone(), session.cwd.clone()))
        });
        if let Some((id, cwd)) = session {
            options.push((format!("session:{}", id.0), format!("Session folder: {cwd}")));
        }
        options
    };
    let current = move || ctx.state.with(|s| s.git.repo.as_ref().map_or_else(String::new, repo_value));
    view! {
        <label class="git-picker">
            <span>"Repository"</span>
            <select
                prop:value=current
                on:change=move |ev| {
                    let value = event_target_value(&ev);
                    ctx.state.update(|s| s.git.select_repo(repo_from_value(&value)));
                }
            >
                <option value="">"Choose a repository"</option>
                {move || options().into_iter().map(|(value, label)| view! { <option value=value>{label}</option> }).collect_view()}
            </select>
        </label>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::RepoRef;
    use dirigent_types::{ProjectId, SessionId};

    use super::{repo_from_value, repo_value};

    #[test]
    fn picker_value_round_trips_for_projects_and_sessions() {
        let project = RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None };
        let session = RepoRef::Session { session_id: SessionId::new("s1"), worktree: None };
        assert_eq!(repo_value(&project), "project:p1");
        assert_eq!(repo_from_value(&repo_value(&project)), Some(project));
        assert_eq!(repo_from_value(&repo_value(&session)), Some(session));
        assert_eq!(repo_from_value(""), None);
    }
}
