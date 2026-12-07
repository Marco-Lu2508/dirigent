//! Accounts section of the forge pane: the list of configured forges, the add form, the write-only token field and the
//! remove button. The token is sent in a request body only; it is cleared from its field at submit and never shown.

use dirigent_protocol::api::{ForgeAddRequest, ForgeRemoveRequest, ForgeTokenResponse, ForgeTokenSetRequest};
use dirigent_protocol::routes;
use dirigent_types::{ForgeConfig, ForgeId};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::logic::{AccountDraft, FormError, kind_from_value, kind_value, submit_token};
use super::state::{ACCOUNT_ADDED, REQUEST_FAILED, TOKEN_SAVED};
use super::{load_accounts, notice};
use crate::api::{post, post_empty};
use crate::app::Ctx;

/// Notice for an add form that cannot be sent.
fn form_notice(error: FormError) -> &'static str {
    match error {
        FormError::Id => "Forge id: 1 to 32 characters of a-z, 0-9 and '-'.",
        FormError::BaseUrl => "Base URL must start with http:// or https://.",
    }
}

/// Saves a forge account, then reloads the list.
fn add_account(ctx: Ctx, forge: ForgeConfig) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let body = ForgeAddRequest { forge };
        match post_empty(routes::FORGE_ADD, Some(csrf.as_str()), &body).await {
            Ok(()) => {
                notice(ctx, ACCOUNT_ADDED);
                load_accounts(ctx);
            }
            Err(_) => notice(ctx, REQUEST_FAILED),
        }
    });
}

/// Stores a token for an account. The token travels in the POST body only; the reply carries `has_token` alone.
fn set_token(ctx: Ctx, id: ForgeId, token: String) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let body = ForgeTokenSetRequest { id, token };
        match post::<_, ForgeTokenResponse>(routes::FORGE_TOKEN_SET, Some(csrf.as_str()), &body).await {
            Ok(_) => {
                notice(ctx, TOKEN_SAVED);
                load_accounts(ctx);
            }
            Err(_) => notice(ctx, REQUEST_FAILED),
        }
    });
}

/// Removes an account and its stored token.
fn remove_account(ctx: Ctx, id: ForgeId) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let body = ForgeRemoveRequest { id };
        match post_empty(routes::FORGE_REMOVE, Some(csrf.as_str()), &body).await {
            Ok(()) => load_accounts(ctx),
            Err(_) => notice(ctx, REQUEST_FAILED),
        }
    });
}

/// The accounts section: the list, the add form and the per-account token and remove controls.
#[component]
pub fn AccountsSection(ctx: Ctx) -> impl IntoView {
    let draft = RwSignal::new(AccountDraft::default());
    let accounts = move || ctx.state.with(|s| s.forge.accounts.clone());
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        match draft.get_untracked().build() {
            Ok(forge) => {
                add_account(ctx, forge);
                draft.set(AccountDraft::default());
            }
            Err(error) => notice(ctx, form_notice(error)),
        }
    };
    view! {
        <div class="forge-accounts">
            <ul class="forge-account-list">
                {move || accounts().into_iter().map(|account| view! {
                    <AccountRow ctx=ctx account=account />
                }).collect_view()}
            </ul>
            <form class="forge-add" on:submit=submit>
                <label>
                    "Kind"
                    <select on:change=move |ev| {
                        if let Some(kind) = kind_from_value(&event_target_value(&ev)) {
                            draft.update(|d| d.kind = kind);
                        }
                    }>
                        {[
                            dirigent_types::ForgeKind::GitHub,
                            dirigent_types::ForgeKind::GitLab,
                            dirigent_types::ForgeKind::Gitea,
                            dirigent_types::ForgeKind::Forgejo,
                        ].into_iter().map(|kind| view! {
                            <option value=kind_value(kind)>{kind_value(kind)}</option>
                        }).collect_view()}
                    </select>
                </label>
                <label>
                    "Forge id"
                    <input type="text" prop:value=move || draft.with(|d| d.id.clone())
                        on:input=move |ev| draft.update(|d| d.id = event_target_value(&ev)) />
                </label>
                <label>
                    "Base URL"
                    <input type="url" prop:value=move || draft.with(|d| d.base_url.clone())
                        on:input=move |ev| draft.update(|d| d.base_url = event_target_value(&ev)) />
                </label>
                <label>
                    "Private host allow-list (comma separated)"
                    <input type="text" prop:value=move || draft.with(|d| d.allow_private_hosts.clone())
                        on:input=move |ev| draft.update(|d| d.allow_private_hosts = event_target_value(&ev)) />
                </label>
                <label>
                    <input type="checkbox" prop:checked=move || draft.with(|d| d.allow_insecure_loopback)
                        on:change=move |ev| draft.update(|d| d.allow_insecure_loopback = event_target_checked(&ev)) />
                    "Allow http to loopback (local forges only)"
                </label>
                <button type="submit">"Add account"</button>
            </form>
        </div>
    }
}

/// One account: its id, kind and base URL as text, a write-only token field and a remove button.
#[component]
fn AccountRow(ctx: Ctx, account: ForgeConfig) -> impl IntoView {
    let token = RwSignal::new(String::new());
    let id = account.id.clone();
    let id_remove = account.id.clone();
    let save_token = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        // The field is emptied at submit whatever the outcome; the token exists only in this request.
        if let Some(value) = token.try_update(submit_token).flatten() {
            set_token(ctx, id.clone(), value);
        }
    };
    view! {
        <li class="forge-account">
            <span class="forge-account-name">{account.id.to_string()}</span>
            <span class="forge-account-kind">{kind_value(account.kind)}</span>
            <span class="forge-account-url">{account.base_url.clone()}</span>
            <span class="forge-account-token">
                {if account.has_token { "Token stored" } else { "No token" }}
            </span>
            <form class="forge-token" on:submit=save_token>
                <label>
                    "Token"
                    <input type="password" autocomplete="off" prop:value=move || token.get()
                        on:input=move |ev| token.set(event_target_value(&ev)) />
                </label>
                <button type="submit">"Save token"</button>
            </form>
            <button type="button" on:click=move |_| remove_account(ctx, id_remove.clone())>"Remove"</button>
        </li>
    }
}
