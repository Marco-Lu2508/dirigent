//! Transcript pane: the open session's items, with auto-scroll while the user is at the bottom. Long transcripts
//! render only the rows near the viewport; the rest is stood in for by spacers.

use dirigent_protocol::api::ForkAnchor;
use dirigent_types::{SessionState, TranscriptItem};
use leptos::html;
use leptos::prelude::*;

use crate::actions::create_session;
use crate::agent_note::agent_note;
use crate::app::Ctx;
use crate::chat::message::AgentBody;
use crate::code_block::MarkdownBody;
use crate::compaction::CompactionItem;
use crate::items::{notice, permission, plan, tool_card, turn_end};
use crate::message_actions::{MessageActions, MessageRole, fork_anchor_for};
use crate::question::question_dialog;
use crate::sidebar_sessions::create_request;
use crate::user_message::UserMessageView;
use crate::windowing::{self, ESTIMATED_HEIGHT, OVERSCAN, WINDOW_THRESHOLD};

/// Scroll pane showing the open session.
#[component]
pub fn Transcript(ctx: Ctx) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let at_bottom = RwSignal::new(true);
    let scroll_top = RwSignal::new(0.0_f64);
    let viewport = RwSignal::new(0.0_f64);
    // Measured height of each row by index; unmeasured rows use the estimate.
    let heights = RwSignal::new(Vec::<f64>::new());

    let items = move || -> Vec<TranscriptItem> {
        ctx.state.with(|s| {
            s.open
                .as_ref()
                .and_then(|id| s.transcripts.get(id))
                .map_or_else(Vec::new, |view| view.transcript.items.clone())
        })
    };
    let has_session = move || ctx.state.with(|s| s.open.is_some());
    // Whether the open session can still change its last message.
    let live = move || {
        ctx.state.with(|s| {
            s.open.as_ref().and_then(|id| s.sessions.iter().find(|info| &info.id == id)).is_some_and(|info| {
                matches!(info.state, SessionState::Running | SessionState::AwaitingPermission)
            })
        })
    };

    // The rows to render. Short transcripts render in full.
    let window = Memo::new(move |_| {
        let count = ctx.state.with(|s| {
            s.open.as_ref().and_then(|id| s.transcripts.get(id)).map_or(0, |view| view.transcript.items.len())
        });
        if count <= WINDOW_THRESHOLD {
            return windowing::Window { range: 0..count, top_pad: 0.0, bottom_pad: 0.0 };
        }
        let known = heights.get();
        let row_heights: Vec<f64> =
            (0..count).map(|i| known.get(i).copied().unwrap_or(ESTIMATED_HEIGHT)).collect();
        windowing::compute(&row_heights, scroll_top.get(), viewport.get(), OVERSCAN)
    });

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

    // Measure the rendered rows and store their heights. Storing only changed values lets the window settle.
    Effect::new(move |_| {
        let _ = window.get();
        let Some(el) = node.get_untracked() else { return };
        let children = el.children();
        let mut updates = heights.get_untracked();
        let mut changed = false;
        for i in 0..children.length() {
            let Some(row) = children.item(i) else { continue };
            let Some(index) = row.get_attribute("data-index").and_then(|v| v.parse::<usize>().ok()) else {
                continue;
            };
            let measured = row.get_bounding_client_rect().height();
            if updates.len() <= index {
                updates.resize(index + 1, ESTIMATED_HEIGHT);
            }
            if (updates[index] - measured).abs() > 0.5 {
                updates[index] = measured;
                changed = true;
            }
        }
        if changed {
            heights.set(updates);
        }
    });

    let on_scroll = move |_| {
        if let Some(el) = node.get_untracked() {
            let distance = el.scroll_height() - el.scroll_top() - el.client_height();
            at_bottom.set(distance <= 4);
            scroll_top.set(f64::from(el.scroll_top()));
            viewport.set(f64::from(el.client_height()));
        }
    };

    let rows = move || {
        let all = items();
        let count = all.len();
        let live = live();
        let win = window.get();
        let top = win.top_pad;
        let bottom = win.bottom_pad;
        // Fork anchors are computed from the whole list (a reply's anchor depends on the items after it) and only
        // for the rendered rows.
        let anchors: Vec<Option<ForkAnchor>> = win.range.clone().map(|i| fork_anchor_for(&all, i)).collect();
        let rendered: Vec<AnyView> = all
            .into_iter()
            .enumerate()
            .filter(|(i, _)| win.range.contains(i))
            .map(|(i, item)| {
                let complete = windowing::block_is_complete(i, count, live);
                let anchor = anchors[i - win.range.start].clone();
                view! {
                    <div class="row" data-index=i.to_string()>
                        <ItemView item=item ctx=ctx complete=complete anchor=anchor />
                    </div>
                }
                .into_any()
            })
            .collect();
        (top, bottom, rendered)
    };

    let available_agents =
        move || ctx.state.with(|s| s.agents.iter().filter(|a| a.available).cloned().collect::<Vec<_>>());

    view! {
        <div class="transcript" role="log" aria-live="polite" aria-label="Transcript" tabindex="0"
            node_ref=node on:scroll=on_scroll>
            <Show when=move || !has_session()>
                <div class="welcome-stage">
                    <span class="welcome-mark" aria-hidden="true">
                        <svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
                            <path d="M4 18L20 6" />
                            <circle cx="19" cy="7" r="2" />
                            <path d="M5 9h5" />
                            <path d="M13 17h6" />
                        </svg>
                    </span>
                    <h2>"What are we building?"</h2>
                    <p class="muted">"Start a session with an available agent below, or pick one from the sidebar."</p>
                    <div class="welcome-agents">
                        <For
                            each=available_agents
                            key=|agent| agent.id.clone()
                            children=move |agent| {
                                let id = agent.id.clone();
                                view! {
                                    <button
                                        type="button"
                                        class="welcome-agent"
                                        on:click=move |_| create_session(ctx, create_request(id.clone(), None))
                                    >
                                        {agent.name}
                                    </button>
                                }
                            }
                        />
                    </div>
                </div>
            </Show>
            <div class="spacer" style:height=move || format!("{}px", rows().0) aria-hidden="true"></div>
            {move || rows().2.into_iter().collect_view()}
            <div class="spacer" style:height=move || format!("{}px", rows().1) aria-hidden="true"></div>
        </div>
    }
}

/// Renders one transcript item, dispatching on its kind. `complete` is false only for a message that may still grow.
#[component]
fn ItemView(item: TranscriptItem, ctx: Ctx, complete: bool, anchor: Option<ForkAnchor>) -> impl IntoView {
    match item {
        TranscriptItem::UserMessage { text, attachments, .. } => {
            view! { <UserMessageView ctx=ctx text=text attachments=attachments anchor=anchor /> }.into_any()
        }
        TranscriptItem::AgentMessage { text, .. } => view! {
            <div class="msg msg-agent">
                <AgentBody ctx=ctx text=text complete=complete />
                <MessageActions ctx=ctx role=MessageRole::Agent anchor=anchor />
            </div>
        }
        .into_any(),
        TranscriptItem::Compaction(compaction) => {
            view! { <CompactionItem ctx=ctx compaction=compaction /> }.into_any()
        }
        TranscriptItem::Thought { text, .. } => view! {
            <details class="thought">
                <summary>"Thinking"</summary>
                <MarkdownBody ctx=ctx text=text complete=complete />
            </details>
        }
        .into_any(),
        TranscriptItem::ToolCall(call) => tool_card(&call).into_any(),
        TranscriptItem::Plan { entries } => plan(entries).into_any(),
        TranscriptItem::PermissionRequest(request) => permission(&request, ctx).into_any(),
        TranscriptItem::TurnEnded { stop_reason } => turn_end(&stop_reason).into_any(),
        TranscriptItem::Notice { level, text } => notice(level, text).into_any(),
        TranscriptItem::AgentNote { kind, text } if kind == crate::delegation::SUMMARY_KIND => {
            crate::orch_ui::summary_item(&text).into_any()
        }
        TranscriptItem::AgentNote { kind, text } => agent_note(&kind, &text).into_any(),
        TranscriptItem::Question(request) => question_dialog(&request, ctx).into_any(),
        // An item type from a newer server is skipped.
        TranscriptItem::Unknown => ().into_any(),
    }
}
