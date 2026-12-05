//! The confirmation dialog every destructive git action shows before it sends `confirm: true`.
//!
//! The dialog lists the server's preview (files or commits). Escape cancels. Focus moves to the dialog when it opens,
//! and Tab wraps between its two buttons, so the confirm button is the last tab stop.

#![allow(dead_code)] // Used by the destructive actions of GIT27 to GIT30.

use leptos::prelude::*;

/// The first `max` entries, and how many entries were left out.
#[must_use]
pub fn clip_items(items: &[String], max: usize) -> (Vec<String>, usize) {
    let shown = items.iter().take(max).cloned().collect();
    (shown, items.len().saturating_sub(max))
}

/// Modal dialog listing what an action will change, with a confirm and a cancel button.
// Leptos props are owned values by design, so `items` is taken by value.
#[allow(clippy::needless_pass_by_value)]
#[component]
pub fn ConfirmDialog(
    title: String,
    items: Vec<String>,
    confirm_label: String,
    on_confirm: Callback<()>,
    on_cancel: Callback<()>,
) -> impl IntoView {
    let (shown, more) = clip_items(&items, 10);
    let has_more = more > 0;
    let label = title.clone();
    let on_key = move |ev: leptos::ev::KeyboardEvent| {
        if ev.key() == "Escape" {
            on_cancel.run(());
        }
    };
    view! {
        <div class="dialog-backdrop">
            <div class="dialog" role="dialog" aria-modal="true" aria-label=label on:keydown=on_key>
                <h3>{title}</h3>
                <ul class="git-list dialog-items">
                    {shown.into_iter().map(|item| view! { <li>{item}</li> }).collect_view()}
                </ul>
                <Show when=move || has_more>
                    <p class="muted">{format!("and {more} more")}</p>
                </Show>
                <div class="dialog-actions">
                    <button type="button" class="git-button" on:click=move |_| on_cancel.run(())>
                        "Cancel"
                    </button>
                    <button type="button" class="git-button danger" on:click=move |_| on_confirm.run(())>
                        {confirm_label}
                    </button>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::clip_items;

    #[test]
    fn clip_items_keeps_max_and_counts_the_rest() {
        let items: Vec<String> = (0..12).map(|i| format!("item {i}")).collect();
        let (shown, more) = clip_items(&items, 10);
        assert_eq!(shown.len(), 10);
        assert_eq!(more, 2);
        assert_eq!(shown[9], "item 9");
    }

    #[test]
    fn clip_items_under_the_limit_shows_everything() {
        let items = vec!["a".to_owned(), "b".to_owned()];
        assert_eq!(clip_items(&items, 10), (items, 0));
    }
}
