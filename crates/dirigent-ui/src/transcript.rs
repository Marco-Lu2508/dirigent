//! Transcript pane: the open session's items, with auto-scroll while the user is at the bottom.

use dirigent_types::TranscriptItem;
use leptos::html;
use leptos::prelude::*;

use crate::app::Ctx;
use crate::items::{notice, permission, plan, tool_card, turn_end};
use crate::markdown;

/// Scroll pane showing the open session.
#[component]
pub fn Transcript(ctx: Ctx) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let at_bottom = RwSignal::new(true);

    let items = move || -> Vec<TranscriptItem> {
        ctx.state.with(|s| {
            s.open
                .as_ref()
                .and_then(|id| s.transcripts.get(id))
                .map_or_else(Vec::new, |view| view.transcript.items.clone())
        })
    };
    let has_session = move || ctx.state.with(|s| s.open.is_some());

    // Follow new items while the user is at the bottom; leave the position alone once they scroll up.
    Effect::new(move |_| {
        // Track the item count only; cloning the whole transcript here would be wasteful.
        let _ = ctx.state.with(|s| {
            s.open.as_ref().and_then(|id| s.transcripts.get(id)).map(|view| view.transcript.items.len())
        });
        if let Some(el) = node.get_untracked().filter(|_| at_bottom.get_untracked()) {
            el.set_scroll_top(el.scroll_height());
        }
    });

    let on_scroll = move |_| {
        if let Some(el) = node.get_untracked() {
            let distance = el.scroll_height() - el.scroll_top() - el.client_height();
            at_bottom.set(distance <= 4);
        }
    };

    view! {
        <div class="transcript" role="log" aria-live="polite" aria-label="Transcript" tabindex="0"
            node_ref=node on:scroll=on_scroll>
            <Show when=move || !has_session()>
                <p class="muted empty">"Start a session with an agent, or pick one from the sidebar."</p>
            </Show>
            {move || items().into_iter().map(|item| view! { <ItemView item=item ctx=ctx /> }).collect_view()}
        </div>
    }
}

/// Renders one transcript item, dispatching on its kind.
#[component]
fn ItemView(item: TranscriptItem, ctx: Ctx) -> impl IntoView {
    match item {
        TranscriptItem::UserMessage { text, .. } => view! {
            <div class="msg msg-user"><div class="md" inner_html=markdown::render(&text)></div></div>
        }
        .into_any(),
        TranscriptItem::AgentMessage { text, .. } => view! {
            <div class="msg msg-agent"><div class="md" inner_html=markdown::render(&text)></div></div>
        }
        .into_any(),
        TranscriptItem::Thought { text, .. } => view! {
            <details class="thought">
                <summary>"Thinking"</summary>
                <div class="md" inner_html=markdown::render(&text)></div>
            </details>
        }
        .into_any(),
        TranscriptItem::ToolCall(call) => tool_card(&call).into_any(),
        TranscriptItem::Plan { entries } => plan(entries).into_any(),
        TranscriptItem::PermissionRequest(request) => permission(&request, ctx).into_any(),
        TranscriptItem::TurnEnded { stop_reason } => turn_end(&stop_reason).into_any(),
        TranscriptItem::Notice { level, text } => notice(level, text).into_any(),
        // Compactions are drawn by CV-21, agent notes by A2-T8 and questions by A3-H8b; no P0 driver produces
        // them, and an item type from a newer server is skipped.
        TranscriptItem::Compaction(_)
        | TranscriptItem::AgentNote { .. }
        | TranscriptItem::Question(_)
        | TranscriptItem::Unknown => ().into_any(),
    }
}
