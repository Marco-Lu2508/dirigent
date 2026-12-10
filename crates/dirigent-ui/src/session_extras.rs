//! Session extras in the session header (Dir9): tags of the open session, its share links and the mentions
//! that point at it. Tags: `GET /tags` (counts) plus `GET /sessions?tag=` membership probes seed the current
//! set — there is no single-session tag GET — and `PUT /sessions/{id}/tags` replaces the whole set. Shares:
//! `POST`/`GET /sessions/{id}/shares`, `DELETE /shares/{id}`; the created token is shown once in a signal
//! and never stored. Mentions: `GET /sessions/{id}/mentions` (the list the server has; writing a mention
//! link on send is server-side and not wired there yet). Pure rules live in `session_extras_logic`.

use dirigent_protocol::api::{MentionList, ShareList, TagSet};
use dirigent_protocol::routes;
use dirigent_types::{SessionId, SessionTags, ShareCreated, ShareDraft, ShareId, ShareSummary, TagCounts};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Deserialize;

use crate::api::{del, get, post, put};
use crate::app::Ctx;
use crate::session_extras_logic as logic;

/// Response of `GET /api/v1/sessions?tag=`: the matching session ids (the server's `SessionIds` body).
#[derive(Debug, Deserialize)]
struct SessionsByTagBody {
    sessions: Vec<SessionId>,
}

#[allow(clippy::cast_possible_truncation)] // Date::now is whole milliseconds well inside i64.
fn now_ms() -> i64 {
    web_sys::js_sys::Date::now() as i64
}

/// Loads tags, shares and mentions of the open session into the signals.
fn load(
    ctx: Ctx,
    session: SessionId,
    tags: RwSignal<Vec<String>>,
    counts: RwSignal<Vec<(String, u32)>>,
    shares: RwSignal<Vec<ShareSummary>>,
    mentions: RwSignal<Option<Vec<dirigent_types::Mention>>>,
) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match get::<TagCounts>(routes::TAGS_LIST, Some(csrf.as_str())).await {
            Ok(all) => {
                let pairs: Vec<(String, u32)> =
                    all.counts.iter().map(|(tag, n)| (tag.as_str().to_owned(), *n)).collect();
                counts.set(pairs.clone());
                // No single-session tag GET exists: a tag belongs to this session when the by-tag list
                // (at most 200, the server maximum) contains it.
                let mut own: Vec<String> = Vec::new();
                for (tag, _) in &pairs {
                    if let Ok(body) =
                        get::<SessionsByTagBody>(&logic::sessions_by_tag_path(tag), Some(csrf.as_str())).await
                        && body.sessions.contains(&session)
                    {
                        own.push(tag.clone());
                    }
                }
                tags.set(own);
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
        match get::<ShareList>(&logic::session_shares_path(&session), Some(csrf.as_str())).await {
            Ok(list) => shares.set(list.shares),
            Err(err) => ctx.error.set(Some(err.message)),
        }
        match get::<MentionList>(&logic::session_mentions_path(&session), Some(csrf.as_str())).await {
            Ok(list) => mentions.set(Some(list.mentions)),
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Replaces the session's whole tag set (`PUT`) and stores the set the server answers.
fn save_tags(
    ctx: Ctx,
    session: SessionId,
    next: Vec<String>,
    tags: RwSignal<Vec<String>>,
    counts: RwSignal<Vec<(String, u32)>>,
) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match put::<TagSet, SessionTags>(
            &logic::session_tags_path(&session),
            Some(csrf.as_str()),
            &TagSet { tags: next },
        )
        .await
        {
            Ok(stored) => {
                tags.set(stored.tags.iter().map(|t| t.as_str().to_owned()).collect());
                if let Ok(all) = get::<TagCounts>(routes::TAGS_LIST, Some(csrf.as_str())).await {
                    counts.set(all.counts.iter().map(|(tag, n)| (tag.as_str().to_owned(), *n)).collect());
                }
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// Revokes one share link (`DELETE /shares/{id}`) and marks it revoked in the list signal.
fn revoke_share(ctx: Ctx, shares: RwSignal<Vec<ShareSummary>>, id: ShareId) {
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match del(&logic::share_revoke_path(&id), Some(csrf.as_str())).await {
            Ok(()) => {
                shares.update(|list| {
                    for item in list.iter_mut().filter(|s| s.id == id) {
                        item.revoked_at_ms = Some(now_ms());
                    }
                });
            }
            Err(err) => ctx.error.set(Some(err.message)),
        }
    });
}

/// One share row: id, status and views, with a Revoke button while the link is active.
#[allow(clippy::needless_pass_by_value)] // The owned summary is consumed to build the owned row view.
fn share_chip(ctx: Ctx, shares: RwSignal<Vec<ShareSummary>>, share: ShareSummary) -> impl IntoView {
    let status = logic::share_status(&share, now_ms());
    let id = share.id.clone();
    let label = format!("{} · {} · {} views", share.id.as_str(), status, share.views);
    view! {
        <span class="tag-chip">
            {label}
            {move || {
                (status == "active").then(|| {
                    let revoke_id = id.clone();
                    view! {
                        <button
                            type="button"
                            class="tag-remove"
                            aria-label="Revoke share link"
                            on:click=move |_| revoke_share(ctx, shares, revoke_id.clone())
                        >"Revoke"</button>
                    }
                    .into_any()
                })
            }}
        </span>
    }
}

/// The session extras (tags, shares, mentions) for the open session; renders nothing without one.
#[component]
pub fn SessionExtras(ctx: Ctx) -> impl IntoView {
    let tags = RwSignal::new(Vec::<String>::new());
    let counts = RwSignal::new(Vec::<(String, u32)>::new());
    let shares = RwSignal::new(Vec::<ShareSummary>::new());
    let mentions = RwSignal::new(None::<Vec<dirigent_types::Mention>>);
    let tag_input = RwSignal::new(String::new());
    let tag_error = RwSignal::new(None::<String>);
    let days_input = RwSignal::new("7".to_owned());
    let created = RwSignal::new(None::<ShareCreated>);
    let open = Memo::new(move |_| ctx.state.with(|s| s.open.clone()));
    Effect::new(move |_| {
        if let Some(session) = open.get() {
            load(ctx, session, tags, counts, shares, mentions);
        }
    });

    let apply_tags = move |next: Vec<String>| {
        let Some(session) = open.get_untracked() else { return };
        save_tags(ctx, session, next, tags, counts);
    };
    let add_from_input = move |()| match logic::parse_tag_input(&tag_input.get_untracked()) {
        Ok(parsed) => {
            tag_error.set(None);
            tag_input.set(String::new());
            let mut next = tags.get_untracked();
            for tag in parsed {
                next = logic::add_tag(&next, &tag);
            }
            apply_tags(next);
        }
        Err(message) => tag_error.set(Some(message.to_owned())),
    };
    let create_share = move |()| {
        let Some(session) = open.get_untracked() else { return };
        let days = days_input.get_untracked().trim().parse::<u8>().ok();
        match days.and_then(|d| logic::valid_expiry(d).ok()) {
            Some(days) => {
                let csrf = ctx.csrf.get_untracked();
                spawn_local(async move {
                    match post::<ShareDraft, ShareCreated>(
                        &logic::session_shares_path(&session),
                        Some(csrf.as_str()),
                        &ShareDraft { expires_in_days: days },
                    )
                    .await
                    {
                        Ok(done) => {
                            created.set(Some(done));
                            if let Ok(list) =
                                get::<ShareList>(&logic::session_shares_path(&session), Some(csrf.as_str()))
                                    .await
                            {
                                shares.set(list.shares);
                            }
                        }
                        Err(err) => ctx.error.set(Some(err.message)),
                    }
                });
            }
            None => tag_error.set(Some("A share link must last 1 to 30 days.".to_owned())),
        }
    };

    view! {
        <Show when=move || open.get().is_some()>
            <div class="session-extras">
                <div class="extras-group">
                    <span class="extras-label">"Tags"</span>
                    <span class="extras-chips">
                        {move || tags.get().into_iter().map(|tag| {
                            let remove = tag.clone();
                            view! {
                                <span class="tag-chip">
                                    {tag.clone()}
                                    <button
                                        type="button"
                                        class="tag-remove"
                                        aria-label=format!("Remove tag {tag}")
                                        on:click=move |_| apply_tags(logic::remove_tag(&tags.get_untracked(), &remove))
                                    >"×"</button>
                                </span>
                            }
                        }).collect_view()}
                    </span>
                    <input
                        type="text"
                        class="tag-input"
                        aria-label="Add tags, comma separated"
                        prop:value=move || tag_input.get()
                        on:input=move |ev| tag_input.set(event_target_value(&ev))
                        on:keydown=move |ev: leptos::ev::KeyboardEvent| if ev.key() == "Enter" { ev.prevent_default(); add_from_input(()); }
                    />
                    <button type="button" on:click=move |_| add_from_input(())>"Add tag"</button>
                    <Show when=move || tag_error.get().is_some()>
                        <span role="alert">{move || tag_error.get().unwrap_or_default()}</span>
                    </Show>
                    <span class="extras-counts">
                        {move || counts.get().into_iter().map(|(tag, n)| {
                            let toggle = tag.clone();
                            let pressed = tag.clone();
                            view! {
                                <button
                                    type="button"
                                    class="tag-count"
                                    aria-pressed=move || tags.with(|t| t.contains(&pressed))
                                    on:click=move |_| apply_tags(logic::toggle_tag(&tags.get_untracked(), &toggle))
                                >{format!("{tag} ({n})")}</button>
                            }
                        }).collect_view()}
                    </span>
                </div>
                <div class="extras-group">
                    <span class="extras-label">"Share links"</span>
                    <span class="extras-chips">
                        {move || shares.get().into_iter().map(|share| share_chip(ctx, shares, share)).collect_view()}
                    </span>
                    <input
                        type="number"
                        min="1"
                        max="30"
                        class="share-days"
                        aria-label="Share lifetime in days"
                        prop:value=move || days_input.get()
                        on:input=move |ev| days_input.set(event_target_value(&ev))
                    />
                    <button type="button" on:click=move |_| create_share(())>"Create share link"</button>
                    {move || created.get().map(|done| view! {
                        <span class="share-created" role="status">
                            {"Link (shown once): "}
                            <a href=done.url.clone()>{done.url.clone()}</a>
                        </span>
                    })}
                </div>
                <div class="extras-group">
                    <span class="extras-label">"Mentioned by"</span>
                    {move || match mentions.get() {
                        None => view! { <span class="muted">"Loading…"</span> }.into_any(),
                        Some(list) if list.is_empty() => view! { <span class="muted">"No mentions yet."</span> }.into_any(),
                        Some(list) => view! {
                            <span class="extras-chips">
                                {list.into_iter().map(|m| view! {
                                    <span class="tag-chip">{format!("{} · message {}", m.from.as_str(), m.message_seq)}</span>
                                }).collect_view()}
                            </span>
                        }.into_any(),
                    }}
                </div>
            </div>
        </Show>
    }
}
