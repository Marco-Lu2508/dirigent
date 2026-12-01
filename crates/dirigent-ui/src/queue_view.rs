//! The queue of messages waiting behind the running turn: rows with edit, move, remove, and clear or resume when paused.
//!
//! The view model is pure and tested natively; the component only wires buttons to `act_queue`.

use dirigent_types::{QueueItemId, QueueState};
use leptos::prelude::*;

use crate::act_queue;
use crate::app::Ctx;

/// Longest text shown in a row, in characters; longer text is cut and ends with an ellipsis.
pub const ROW_TEXT_LIMIT: usize = 120;

/// One row of the queue as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRow {
    /// The item's id, used by the row's buttons.
    pub id: QueueItemId,
    /// Text cut to [`ROW_TEXT_LIMIT`] characters.
    pub text: String,
    /// The full text, shown when editing.
    pub full_text: String,
    /// Number of attachments sent with the message.
    pub attachments: usize,
    /// Position in the queue, starting at 1.
    pub position: usize,
}

/// Cuts `text` to `limit` characters, appending an ellipsis when it was longer.
#[must_use]
pub fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut cut: String = text.chars().take(limit).collect();
    cut.push('…');
    cut
}

/// The rows of a queue, in sending order.
#[must_use]
pub fn rows(queue: &QueueState) -> Vec<QueueRow> {
    queue
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| QueueRow {
            id: item.id.clone(),
            text: truncate(&item.text, ROW_TEXT_LIMIT),
            full_text: item.text.clone(),
            attachments: item.attachments.len(),
            position: index + 1,
        })
        .collect()
}

/// The count heading, such as "Queued (2)". Empty queues show no heading.
#[must_use]
pub fn count_label(queue: &QueueState) -> Option<String> {
    (!queue.items.is_empty()).then(|| format!("Queued ({})", queue.items.len()))
}

/// The banner shown while the queue is paused after a cancelled or failed turn.
#[must_use]
pub fn paused_banner(queue: &QueueState) -> Option<&'static str> {
    queue.paused.then_some("Queue paused. Resume or clear it.")
}

/// The item ids after moving `id` one place earlier. Unknown ids and the first item leave the order unchanged.
#[must_use]
pub fn move_up(order: &[QueueItemId], id: &QueueItemId) -> Vec<QueueItemId> {
    let mut next = order.to_vec();
    if let Some(index) = next.iter().position(|item| item == id).filter(|index| *index > 0) {
        next.swap(index, index - 1);
    }
    next
}

/// The item ids after moving `id` one place later. Unknown ids and the last item leave the order unchanged.
#[must_use]
pub fn move_down(order: &[QueueItemId], id: &QueueItemId) -> Vec<QueueItemId> {
    let mut next = order.to_vec();
    if let Some(index) = next.iter().position(|item| item == id).filter(|index| *index + 1 < next.len()) {
        next.swap(index, index + 1);
    }
    next
}

fn ids_of(queue: &QueueState) -> Vec<QueueItemId> {
    queue.items.iter().map(|item| item.id.clone()).collect()
}

/// Queue above the composer. Renders nothing while the queue is empty and not paused.
#[component]
pub fn QueueView(ctx: Ctx) -> impl IntoView {
    let queue = move || {
        ctx.state.with(|s| {
            s.open
                .as_ref()
                .and_then(|id| s.details.get(id))
                .map_or_else(QueueState::default, |detail| detail.queue.clone())
        })
    };
    let visible = move || {
        let q = queue();
        !q.items.is_empty() || q.paused
    };
    let heading = move || count_label(&queue()).unwrap_or_else(|| "Queued".to_owned());
    view! {
        <Show when=visible>
            <section class="queue" aria-labelledby="queue-heading">
                <h2 id="queue-heading">{heading}</h2>
                <Show when=move || paused_banner(&queue()).is_some()>
                    <div class="queue-paused" role="status">
                        <p>{move || paused_banner(&queue()).unwrap_or_default()}</p>
                        <button type="button" class="btn" on:click=move |_| act_queue::resume(ctx)>"Resume queue"</button>
                        <button type="button" class="btn btn-reject" on:click=move |_| act_queue::clear(ctx)>"Clear queue"</button>
                    </div>
                </Show>
                <ol class="queue-items">
                    <For each=move || rows(&queue()) key=|row| row.id.clone() let:row>
                        <QueueRowView row=row ctx=ctx />
                    </For>
                </ol>
                <Show when=move || !queue().items.is_empty()>
                    <button type="button" class="btn" on:click=move |_| act_queue::clear(ctx)>"Clear"</button>
                </Show>
            </section>
        </Show>
    }
}

/// One queued message with its buttons. Edit replaces the text in place; Enter saves, Escape cancels.
#[component]
fn QueueRowView(row: QueueRow, ctx: Ctx) -> impl IntoView {
    let editing = RwSignal::new(false);
    let draft = RwSignal::new(row.full_text.clone());
    // `StoredValue` is `Copy`, so the view's closures can read the original text repeatedly.
    let original = StoredValue::new(row.full_text.clone());
    let id = row.id.clone();
    let order = move || {
        ids_of(&ctx.state.with(|s| {
            s.open
                .as_ref()
                .and_then(|sid| s.details.get(sid))
                .map_or_else(QueueState::default, |d| d.queue.clone())
        }))
    };
    let id_up = id.clone();
    let id_down = id.clone();
    let id_save = id.clone();
    let id_remove = id.clone();
    // A `Callback` is `Copy`, so the click and key handlers can both call it.
    let save = Callback::new(move |(): ()| {
        let text = draft.get_untracked().trim().to_owned();
        if !text.is_empty() {
            act_queue::edit_item(ctx, id_save.clone(), text);
        }
        editing.set(false);
    });
    let label = format!("Queued message {}", row.position);
    view! {
        <li class="queue-item">
            <Show
                when=move || editing.get()
                fallback={
                    let text = row.text.clone();
                    let attachments = row.attachments;
                    let has_attachments = attachments > 0;
                    let label = label.clone();
                    move || view! {
                        <span class="queue-text" aria-label=label.clone()>{text.clone()}</span>
                        <Show when=move || has_attachments>
                            <span class="queue-attachments">{format!("{attachments} attached")}</span>
                        </Show>
                        <button type="button" class="btn" on:click=move |_| editing.set(true)>"Edit"</button>
                    }
                }
            >
                <textarea
                    aria-label=format!("Edit queued message {}", row.position)
                    prop:value=move || draft.get()
                    on:input=move |ev| draft.set(event_target_value(&ev))
                    on:keydown=move |ev| {
                        if ev.key() == "Enter" && !ev.shift_key() {
                            ev.prevent_default();
                            save.run(());
                        } else if ev.key() == "Escape" {
                            ev.prevent_default();
                            draft.set(original.get_value());
                            editing.set(false);
                        }
                    }
                ></textarea>
                <button type="button" class="btn" on:click=move |_| save.run(())>"Save"</button>
            </Show>
            <button
                type="button"
                class="btn"
                aria-label=format!("Move queued message {} up", row.position)
                on:click=move |_| act_queue::reorder(ctx, move_up(&order(), &id_up))
            >
                "Up"
            </button>
            <button
                type="button"
                class="btn"
                aria-label=format!("Move queued message {} down", row.position)
                on:click=move |_| act_queue::reorder(ctx, move_down(&order(), &id_down))
            >
                "Down"
            </button>
            <button
                type="button"
                class="btn btn-reject"
                aria-label=format!("Remove queued message {}", row.position)
                on:click=move |_| act_queue::remove_item(ctx, id_remove.clone())
            >
                "Remove"
            </button>
        </li>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::QueuedMessage;

    use super::*;

    fn item(id: &str, text: &str, attachments: usize) -> QueuedMessage {
        QueuedMessage {
            id: QueueItemId::new(id),
            text: text.into(),
            attachments: (0..attachments)
                .map(|n| dirigent_types::AttachmentMeta {
                    id: dirigent_types::AttachmentId::new(format!("a{n}")),
                    name: "n".into(),
                    mime: "text/plain".into(),
                    kind: dirigent_types::AttachmentKind::Text,
                    size: 1,
                })
                .collect(),
            created_at_ms: 0,
        }
    }

    fn queue(paused: bool, items: Vec<QueuedMessage>) -> QueueState {
        QueueState { items, paused }
    }

    fn ids(list: &[&str]) -> Vec<QueueItemId> {
        list.iter().map(|id| QueueItemId::new(*id)).collect()
    }

    #[test]
    fn truncation_cuts_at_the_limit_by_characters() {
        assert_eq!(truncate("short", 120), "short");
        let long = "é".repeat(121);
        let cut = truncate(&long, 120);
        assert_eq!(cut.chars().count(), 121);
        assert!(cut.ends_with('…'));
        assert_eq!(truncate(&"x".repeat(120), 120).chars().count(), 120);
    }

    #[test]
    fn rows_count_attachments_and_number_positions() {
        let q = queue(false, vec![item("q1", &"y".repeat(150), 2), item("q2", "next", 0)]);
        let rows = rows(&q);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text.chars().count(), 121);
        assert_eq!(rows[0].full_text.chars().count(), 150);
        assert_eq!(rows[0].attachments, 2);
        assert_eq!(rows[1].position, 2);
        assert_eq!(count_label(&q).as_deref(), Some("Queued (2)"));
        assert_eq!(count_label(&QueueState::default()), None);
    }

    #[test]
    fn paused_banner_shows_only_when_paused() {
        assert_eq!(paused_banner(&queue(true, vec![])), Some("Queue paused. Resume or clear it."));
        assert_eq!(paused_banner(&queue(false, vec![])), None);
    }

    #[test]
    fn move_up_and_down_give_the_right_order() {
        let order = ids(&["a", "b", "c"]);
        assert_eq!(move_up(&order, &QueueItemId::new("b")), ids(&["b", "a", "c"]));
        assert_eq!(move_down(&order, &QueueItemId::new("b")), ids(&["a", "c", "b"]));
        // The first item cannot move up; the last cannot move down; unknown ids change nothing.
        assert_eq!(move_up(&order, &QueueItemId::new("a")), order);
        assert_eq!(move_down(&order, &QueueItemId::new("c")), order);
        assert_eq!(move_down(&order, &QueueItemId::new("zz")), order);
    }
}
