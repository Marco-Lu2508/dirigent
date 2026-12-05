//! Views for transcript items other than messages: tool cards, plans, permission requests, turn ends and notices.

use dirigent_types::{
    DiffViewMode, NoticeLevel, PermissionOptionKind, PermissionRequest, PermissionResolution, PlanEntry,
    PlanEntryStatus, StopReason, ToolCall, ToolCallStatus, ToolContent, ToolKind,
};
use leptos::prelude::*;

use crate::actions::answer_permission;
use crate::app::Ctx;
use crate::git::diff_view::DiffView;
use crate::git::diff_vm;
use crate::markdown;

/// Icon for a tool kind. Plain text or emoji; decorative, so hidden from assistive technology.
fn kind_icon(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Read => "📄",
        ToolKind::Edit => "✏️",
        ToolKind::Delete => "🗑️",
        ToolKind::Move => "↔️",
        ToolKind::Search => "🔍",
        ToolKind::Execute => "⚙️",
        ToolKind::Think => "💭",
        ToolKind::Fetch => "🌐",
        ToolKind::SwitchMode => "🔀",
        ToolKind::Other => "🔧",
    }
}

fn status_chip(status: ToolCallStatus) -> (&'static str, &'static str) {
    match status {
        ToolCallStatus::Pending => ("Pending", "badge-muted"),
        ToolCallStatus::InProgress => ("Running", "badge-accent"),
        ToolCallStatus::Completed => ("Done", "badge-ok"),
        ToolCallStatus::Failed => ("Failed", "badge-danger"),
    }
}

/// A tool call card: icon, title, status chip, contents and the files it touches.
pub fn tool_card(call: &ToolCall) -> impl IntoView {
    let (chip_text, chip_class) = status_chip(call.status);
    let contents = call.content.iter().map(content_view).collect_view();
    let locations = (!call.locations.is_empty()).then(|| {
        let items = call
            .locations
            .iter()
            .map(|loc| {
                let text = match loc.line {
                    Some(line) => format!("{}:{line}", loc.path),
                    None => loc.path.clone(),
                };
                view! { <li><code>{text}</code></li> }
            })
            .collect_view();
        view! { <ul class="locations" aria-label="Files">{items}</ul> }
    });
    view! {
        <article class="tool-card">
            <header>
                <span class="tool-icon" aria-hidden="true">{kind_icon(call.kind)}</span>
                <span class="tool-title">{call.title.clone()}</span>
                <span class=format!("badge {chip_class}")>{chip_text}</span>
            </header>
            {contents}
            {locations}
        </article>
    }
}

fn content_view(content: &ToolContent) -> AnyView {
    match content {
        ToolContent::Text { text } => {
            view! { <div class="md" inner_html=markdown::render(text)></div> }.into_any()
        }
        ToolContent::Diff { path, old_text, new_text } => {
            let file = dirigent_diff::build::diff_texts(
                old_text.as_deref().unwrap_or(""),
                new_text,
                path,
                path,
                &dirigent_diff::build::DiffOptions::default(),
            );
            let rows = dirigent_diff::layout::row_count(&file, DiffViewMode::Split);
            let file = Signal::derive(move || file.clone());
            let mode = Signal::derive(|| DiffViewMode::Split);
            let view = view! { <DiffView file=file mode=mode actions=None /> };
            if diff_vm::collapsed(rows) {
                view! { <details class="diff-details"><summary>{format!("Diff, {rows} rows")}</summary>{view}</details> }
                    .into_any()
            } else {
                view.into_any()
            }
        }
        ToolContent::Terminal { terminal_id } => {
            view! { <p class="muted">{format!("Terminal {terminal_id}")}</p> }.into_any()
        }
    }
}

/// The agent's plan as a checklist.
pub fn plan(entries: Vec<PlanEntry>) -> impl IntoView {
    let rows = entries
        .into_iter()
        .map(|entry| {
            let (mark, label) = match entry.status {
                PlanEntryStatus::Pending => ("☐", "pending"),
                PlanEntryStatus::InProgress => ("◐", "in progress"),
                PlanEntryStatus::Completed => ("☑", "completed"),
            };
            view! {
                <li>
                    <span aria-hidden="true">{mark}</span>
                    <span class="sr-only">{format!("{label}: ")}</span>
                    {entry.content}
                </li>
            }
        })
        .collect_view();
    view! { <ul class="plan" aria-label="Plan">{rows}</ul> }
}

/// A permission request: one button per option while unanswered, the answer afterwards.
pub fn permission(request: &PermissionRequest, ctx: Ctx) -> impl IntoView {
    let answer_text = match &request.resolution {
        Some(PermissionResolution::Selected { option_id }) => {
            let name = request
                .options
                .iter()
                .find(|opt| &opt.id == option_id)
                .map_or_else(|| option_id.clone(), |opt| opt.name.clone());
            Some(format!("Answered: {name}"))
        }
        Some(PermissionResolution::Cancelled) => Some("Cancelled".to_owned()),
        None => None,
    };
    let buttons = request
        .options
        .iter()
        .map(|opt| {
            let class = match opt.kind {
                PermissionOptionKind::AllowOnce | PermissionOptionKind::AllowAlways => "btn btn-allow",
                PermissionOptionKind::RejectOnce | PermissionOptionKind::RejectAlways => "btn btn-reject",
            };
            let request_id = request.id.clone();
            let option_id = opt.id.clone();
            view! {
                <button type="button" class=class
                    on:click=move |_| answer_permission(ctx, request_id.clone(), Some(option_id.clone()))>
                    {opt.name.clone()}
                </button>
            }
        })
        .collect_view();
    let body = match answer_text {
        None => view! { <div class="actions">{buttons}</div> }.into_any(),
        Some(text) => view! { <p class="muted">{text}</p> }.into_any(),
    };
    view! {
        <section class="permission" aria-label="Permission request">
            <p class="permission-title">{request.title.clone()}</p>
            {body}
        </section>
    }
}

/// A divider at the end of a turn. Labelled with the stop reason unless the turn ended normally.
pub fn turn_end(reason: &StopReason) -> impl IntoView {
    let label = match reason {
        StopReason::EndTurn => None,
        StopReason::MaxTokens => Some("token limit reached".to_owned()),
        StopReason::MaxTurnRequests => Some("request limit reached".to_owned()),
        StopReason::Refusal => Some("refused".to_owned()),
        StopReason::Cancelled => Some("cancelled".to_owned()),
        StopReason::Other(text) => Some(text.clone()),
    };
    view! {
        <div class="divider" role="separator">
            {label.map(|text| view! { <span>{format!("Turn ended: {text}")}</span> })}
        </div>
    }
}

/// A notice banner coloured by level.
pub fn notice(level: NoticeLevel, text: String) -> impl IntoView {
    let (class, role) = match level {
        NoticeLevel::Info => ("banner-info", "status"),
        NoticeLevel::Warning => ("banner-warning", "alert"),
        NoticeLevel::Error => ("banner-error", "alert"),
    };
    view! { <div class=format!("banner {class}") role=role>{text}</div> }
}
