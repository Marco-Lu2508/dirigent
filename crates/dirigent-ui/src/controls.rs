//! The composer's control bar: model, reasoning, mode and speed pickers, and a "More" list for the rest.
//!
//! The view model lives in `controls/vm.rs` and the pending-pick state in `controls/pending.rs`; both are pure and
//! tested natively in `controls/tests.rs`. This file only draws them and sends picks.

mod pending;
mod vm;

#[cfg(test)]
mod tests;

pub use pending::{PENDING_TIMEOUT, PendingPicks};
pub use vm::{ControlsVm, PickerVm, Widget, filter_choices};

use dirigent_protocol::api::SetControlRequest;
use dirigent_protocol::routes;
use dirigent_types::{ControlChoice, ControlValue, SessionControls, SessionId, SessionState};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post_empty;
use crate::app::Ctx;

/// A pick: the control id and the value the user chose. A `Callback` is `Send + Sync`, which the rendered rows need.
type Pick = Callback<(String, ControlValue)>;

/// The bar in the composer footer: the toolbar pickers, then a "More" list for the rest.
#[component]
pub fn ControlsBar(ctx: Ctx) -> impl IntoView {
    let pending = RwSignal::new(PendingPicks::default());
    let session = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            let info = s.sessions.iter().find(|info| &info.id == id)?;
            let controls = s.details.get(id).and_then(|d| d.controls.clone()).unwrap_or_default();
            Some((controls, info.state.clone()))
        })
    };
    // Confirms pending picks against the latest snapshot. Runs as an effect, so the memo below only reads.
    Effect::new(move |_| {
        if let Some((controls, _)) = session() {
            pending.update(|p| p.confirm(&controls));
        }
    });
    let vm = Memo::new(move |_| {
        let (controls, state) = session().unwrap_or((SessionControls::default(), SessionState::Closed));
        ControlsVm::from(&controls, &pending.get(), &state)
    });

    let pick: Pick = Callback::new(move |(control_id, value): (String, ControlValue)| {
        let Some(session_id) = ctx.state.with_untracked(|s| s.open.clone()) else {
            return;
        };
        let token = pending.try_update_untracked(|p| p.pick(&control_id, value.clone())).unwrap_or_default();
        send_pick(ctx, pending, session_id, control_id.clone(), value);
        // The UI has no toast component yet: a failed or unconfirmed pick reverts with a banner message instead of
        // the 10 s toast the spec describes.
        set_timeout(
            move || {
                if pending.try_update_untracked(|p| p.expire(&control_id, token)) == Some(true) {
                    ctx.error.set(Some("The setting could not be applied and was reverted.".to_owned()));
                }
            },
            PENDING_TIMEOUT,
        );
    });

    let toolbar =
        Memo::new(move |_| vm.get().items.into_iter().filter(|item| item.in_toolbar).collect::<Vec<_>>());
    let more =
        Memo::new(move |_| vm.get().items.into_iter().filter(|item| !item.in_toolbar).collect::<Vec<_>>());
    let toolbar_pick = pick;
    let more_pick = pick;

    view! {
        <div class="controls-bar" aria-label="Session controls">
            <For each=move || toolbar.get() key=|item| item.id.clone() let:item>
                {picker_view(item, toolbar_pick)}
            </For>
            <details class="controls-more">
                <summary>"More"</summary>
                <For each=move || more.get() key=|item| item.id.clone() let:item>
                    {picker_view(item, more_pick)}
                </For>
            </details>
        </div>
    }
}

/// Sends a pick. A failed request drops the pending value and shows the error.
fn send_pick(
    ctx: Ctx,
    pending: RwSignal<PendingPicks>,
    session_id: SessionId,
    control_id: String,
    value: ControlValue,
) {
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = SetControlRequest { session_id, control_id: control_id.clone(), value };
        if let Err(err) = post_empty(routes::SESSION_CONTROL, Some(token.as_str()), &body).await {
            pending.update(|p| p.remove(&control_id));
            ctx.error.set(Some(err.message.clone()));
        }
    });
}

/// Draws one picker: a switch, a searchable list, or a select.
fn picker_view(item: PickerVm, pick: Pick) -> impl IntoView {
    let id = item.id.clone();
    let disabled = !item.interactive;
    let class = if item.pending { "control control-pending" } else { "control" };
    let hint =
        item.pending.then(|| view! { <span class="control-hint">"applies from your next message"</span> });
    let label = item.name.clone();
    let body = match item.widget {
        Widget::Switch { on } => view! {
            <input type="checkbox" role="switch" aria-label=label.clone() checked=on disabled=disabled
                on:change=move |ev| pick.run((id.clone(), ControlValue::Toggle(event_target_checked(&ev))))
            />
        }
        .into_any(),
        Widget::Select { value, choices, searchable: true } => {
            searchable_list(id, label.clone(), value, choices, disabled, pick).into_any()
        }
        Widget::Select { value, choices, searchable: false } => view! {
            <select aria-label=label.clone() disabled=disabled
                on:change=move |ev| pick.run((id.clone(), ControlValue::Select(event_target_value(&ev))))
            >
                {choices.into_iter().map(|c| {
                    let selected = c.value == value;
                    view! { <option value=c.value.clone() selected=selected>{c.name}</option> }
                }).collect_view()}
            </select>
        }
        .into_any(),
    };
    view! {
        <label class=class title=item.description.unwrap_or_default()>
            <span class="control-name">{item.name}</span>
            {body}
            {hint}
        </label>
    }
}

/// A search box over a long choice list. Group headings stay; each choice is a button that picks it.
fn searchable_list(
    id: String,
    label: String,
    value: String,
    choices: Vec<ControlChoice>,
    disabled: bool,
    pick: Pick,
) -> impl IntoView {
    let query = RwSignal::new(String::new());
    let details_ref = NodeRef::<leptos::html::Details>::new();
    let current_name =
        choices.iter().find(|c| c.value == value).map_or_else(|| value.clone(), |c| c.name.clone());
    let rows = move || {
        filter_choices(&choices, &query.get())
            .into_iter()
            .map(|row| {
                if row.header {
                    view! { <li class="choice-group" role="presentation">{row.name}</li> }.into_any()
                } else {
                    let (id, value_to_pick, current) = (id.clone(), row.value.clone(), row.value == value);
                    view! {
                        <li role="presentation">
                            <button type="button" role="option" aria-selected=current disabled=disabled
                                on:click=move |_| {
                                    pick.run((id.clone(), ControlValue::Select(value_to_pick.clone())));
                                    if let Some(el) = details_ref.get_untracked() {
                                        el.set_open(false);
                                    }
                                }
                            >
                                {row.name}
                            </button>
                        </li>
                    }
                    .into_any()
                }
            })
            .collect_view()
    };
    view! {
        <details class="choice-search-pop" node_ref=details_ref>
            <summary>{current_name}</summary>
            <div class="choice-search">
                <input type="search" aria-label=format!("Search {label}") placeholder="Search…"
                    prop:value=move || query.get()
                    on:input=move |ev| query.set(event_target_value(&ev)) disabled=disabled
                />
                <ul role="listbox" aria-label=label>{rows}</ul>
            </div>
        </details>
    }
}
