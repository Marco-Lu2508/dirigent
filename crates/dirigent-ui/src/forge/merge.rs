//! Merge section of the forge pane: the dialog with the method choice, the confirm box and the title of the pull request.
//! Merge is sent only from the confirm-gated button; one click on the dialog's Merge sends nothing unless the box is set.

use dirigent_types::MergeMethod;
use leptos::prelude::*;

use super::logic::{MergeDialog, item_chip};
use super::send_merge;
use crate::app::Ctx;

/// Text of a merge method for its option.
fn method_text(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "Merge commit",
        MergeMethod::Squash => "Squash",
        MergeMethod::Rebase => "Rebase",
    }
}

/// Wire value of a merge method.
fn method_value(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "merge",
        MergeMethod::Squash => "squash",
        MergeMethod::Rebase => "rebase",
    }
}

/// The merge dialog. It renders only while a pull request is selected for merge.
#[component]
pub fn MergeSection(ctx: Ctx) -> impl IntoView {
    let dialog = move || ctx.state.with(|s| s.forge.merge.clone());
    view! {
        {move || {
            let d: MergeDialog = dialog();
            d.item.is_some().then(|| view! {
                <div class="forge-merge" role="dialog" aria-modal="true" aria-labelledby="forge-merge-title">
                    <h4 id="forge-merge-title">"Merge pull request"</h4>
                    <p class="forge-chip">{d.item.as_ref().map_or_else(String::new, item_chip)}</p>
                    <p>{d.title.clone()}</p>
                    <label>
                        "Method"
                        <select on:change=move |ev| {
                            let value = event_target_value(&ev);
                            let method = [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase]
                                .into_iter()
                                .find(|m| method_value(*m) == value);
                            if let Some(method) = method {
                                ctx.state.update(|s| s.forge.merge.method = method);
                            }
                        }>
                            {[MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase].into_iter().map(|m| view! {
                                <option value=method_value(m) selected=d.method == m>{method_text(m)}</option>
                            }).collect_view()}
                        </select>
                    </label>
                    <label>
                        <input type="checkbox" prop:checked=move || ctx.state.with(|s| s.forge.merge.confirmed)
                            on:change=move |ev| {
                                let checked = event_target_checked(&ev);
                                ctx.state.update(|s| s.forge.merge.confirmed = checked);
                            } />
                        "I confirm this merge"
                    </label>
                    <button type="button" disabled=move || ctx.state.with(|s| s.forge.merge.body().is_none())
                        on:click=move |_| send_merge(ctx)>"Merge"</button>
                    <button type="button" on:click=move |_| ctx.state.update(|s| s.forge.merge.close())>"Cancel"</button>
                </div>
            })
        }}
    }
}
