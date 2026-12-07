//! The forge pane (P4 PI13) in the settings page: accounts, issue and pull lists, checks, the merge dialog and the
//! make-a-task action. The state changes live in `logic` and `state` (tested natively); this file connects them to the
//! server. Item text reaches the DOM only as text nodes. The token is write-only: no element of the pane shows it.

pub mod accounts;
pub mod lists;
pub mod logic;
pub mod merge;
pub mod select;
pub mod state;
pub mod to_task;

pub use state::apply;

use dirigent_protocol::api::{
    ForgeChecksRequest, ForgeChecksResponse, ForgeIssuesResponse, ForgeListResponse, ForgePullsResponse,
    ForgeRepoRequest,
};
use dirigent_protocol::routes;
use dirigent_types::MergeOutcome;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::de::DeserializeOwned;
use web_sys::RequestCredentials;

use self::accounts::AccountsSection;
use self::lists::ListsSection;
use self::merge::MergeSection;
use self::state::{REQUEST_FAILED, RepoSelection};
use crate::api::post;
use crate::app::Ctx;

/// Fetches a `GET` route and decodes its JSON body. Errors are the fixed notice, never the server text.
async fn get_json<R: DeserializeOwned>(path: &str) -> Result<R, &'static str> {
    let response = gloo_net::http::Request::get(path)
        .credentials(RequestCredentials::Include)
        .send()
        .await
        .map_err(|_| REQUEST_FAILED)?;
    if !response.ok() {
        return Err(REQUEST_FAILED);
    }
    response.json::<R>().await.map_err(|_| REQUEST_FAILED)
}

/// Sets the fixed notice of the pane.
fn notice(ctx: Ctx, text: &'static str) {
    ctx.state.update(|s| s.forge.notice = Some(text));
}

/// Reloads the account list from the server.
pub fn load_accounts(ctx: Ctx) {
    spawn_local(async move {
        match get_json::<ForgeListResponse>(routes::FORGE_LIST).await {
            Ok(list) => ctx.state.update(|s| s.forge.accounts = list.forges),
            Err(text) => notice(ctx, text),
        }
    });
}

/// Loads the issues and pulls of the selected repository, both through the page cap of the account.
pub fn load_lists(ctx: Ctx) {
    let Some(repo) = ctx.state.with_untracked(|s| s.forge.repo.clone()) else { return };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let body = ForgeRepoRequest {
            forge: repo.forge.clone(),
            owner: repo.owner.clone(),
            repo: repo.repo.clone(),
        };
        let issues = post::<_, ForgeIssuesResponse>(routes::FORGE_ISSUES, Some(csrf.as_str()), &body).await;
        let pulls = post::<_, ForgePullsResponse>(routes::FORGE_PULLS, Some(csrf.as_str()), &body).await;
        match (issues, pulls) {
            (Ok(issues), Ok(pulls)) => ctx.state.update(|s| {
                s.forge.issues = issues.issues;
                s.forge.pulls = pulls.pulls;
            }),
            _ => notice(ctx, REQUEST_FAILED),
        }
    });
}

/// Loads the check runs of one pull request of the selected repository.
pub fn load_checks(ctx: Ctx, number: u64) {
    let Some(repo) = ctx.state.with_untracked(|s| s.forge.repo.clone()) else { return };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let item = dirigent_types::ForgeRef {
            forge: repo.forge,
            owner: repo.owner,
            repo: repo.repo,
            kind: dirigent_types::ForgeItemKind::Pull,
            number,
        };
        match post::<_, ForgeChecksResponse>(
            routes::FORGE_CHECKS,
            Some(csrf.as_str()),
            &ForgeChecksRequest { item },
        )
        .await
        {
            Ok(checks) => ctx.state.update(|s| {
                s.forge.checks.insert(number, checks.checks);
            }),
            Err(_) => notice(ctx, REQUEST_FAILED),
        }
    });
}

/// Selects a repository and loads its lists.
pub fn select_repo(ctx: Ctx, repo: RepoSelection) {
    ctx.state.update(|s| s.forge.select_repo(repo));
    load_lists(ctx);
}

/// The forge pane. Mounted in the settings page after the platform panes.
#[component]
pub fn ForgePane(ctx: Ctx) -> impl IntoView {
    load_accounts(ctx);
    // A `forge updated` event marks the forge stale; the open repository's lists are refetched once.
    Effect::new(move |_| {
        let repo_forge = ctx.state.with(|s| s.forge.repo.as_ref().map(|r| r.forge.clone()));
        let stale = ctx.state.with(|s| s.forge.stale.clone());
        let Some(forge) = repo_forge else { return };
        if stale.contains(&forge) {
            ctx.state.update(|s| s.forge.stale.retain(|id| id != &forge));
            load_lists(ctx);
        }
    });
    view! {
        <section class="settings-section forge-pane" aria-labelledby="settings-forge">
            <h3 id="settings-forge">"Forges"</h3>
            <AccountsSection ctx=ctx />
            <ListsSection ctx=ctx />
            <MergeSection ctx=ctx />
            {move || ctx.state.with(|s| s.forge.notice).map(|text| view! {
                <p role="status" class="settings-note">{text}</p>
            })}
        </section>
    }
}

/// Sends a merge after the dialog checked its confirmation. Returns the server outcome as a fixed notice.
pub fn send_merge(ctx: Ctx) {
    let Some(body) = ctx.state.with_untracked(|s| s.forge.merge.body()) else { return };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match post::<_, MergeOutcome>(routes::FORGE_MERGE, Some(csrf.as_str()), &body).await {
            Ok(outcome) => {
                ctx.state.update(|s| s.forge.merge.close());
                notice(
                    ctx,
                    if outcome.merged { "Pull request merged." } else { "The forge refused the merge." },
                );
                load_lists(ctx);
            }
            Err(_) => notice(ctx, REQUEST_FAILED),
        }
    });
}
