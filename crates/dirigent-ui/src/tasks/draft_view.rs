//! The new-task form and its `sandbox off` confirmation dialog (P3, CO10). The rules are in `draft`; this file renders
//! them. Text the user types is stored in the form and shown back as text nodes only.
//! DOM parts were compiled for wasm32 and NOT executed (no browser on this host).

use dirigent_types::{AskPolicy, SandboxPolicy};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::draft::{self, DraftForm, Submit};
use super::net;
use super::state::KeyGen;
use crate::app::Ctx;

/// Validates the form. Sends the create request, or opens the sandbox-off dialog first.
fn submit_form(
    ctx: Ctx,
    form: RwSignal<DraftForm>,
    confirm: RwSignal<bool>,
    keys: StoredValue<KeyGen>,
    notice: RwSignal<Option<String>>,
) {
    let project = ctx.state.with_untracked(|s| s.projects.first().map(|p| p.id.clone()));
    let Some(project) = project else {
        notice.set(Some("Add a project first.".to_owned()));
        return;
    };
    match form.with_untracked(|f| draft::submit(f, &project)) {
        Submit::Invalid(text) => notice.set(Some(text.to_owned())),
        Submit::ConfirmSandboxOff => confirm.set(true),
        Submit::Send(body) => {
            let key = keys.try_update_value(KeyGen::next_key).unwrap_or_default();
            let csrf = ctx.csrf.get_untracked();
            spawn_local(async move {
                match net::create_task(&csrf, &key, &body).await {
                    Ok(_) => {
                        notice.set(None);
                        form.set(DraftForm::default());
                        super::load(ctx);
                    }
                    Err(err) => notice.set(Some(err.message)),
                }
            });
        }
    }
}

/// The new-task form. Sandbox `off` is sent only after the confirmation dialog is accepted.
#[component]
pub fn DraftPanel(ctx: Ctx, keys: StoredValue<KeyGen>) -> impl IntoView {
    let form = RwSignal::new(DraftForm::default());
    let confirm = RwSignal::new(false);
    let notice = RwSignal::new(None::<String>);
    view! {
        <form class="task-draft" on:submit=move |ev| {
            ev.prevent_default();
            submit_form(ctx, form, confirm, keys, notice);
        }>
            <label>"Title"
                <input type="text" prop:value=move || form.with(|f| f.title.clone())
                    on:input=move |ev| form.update(|f| f.title = event_target_value(&ev)) />
            </label>
            <label>"Prompt"
                <textarea prop:value=move || form.with(|f| f.prompt.clone())
                    on:input=move |ev| form.update(|f| f.prompt = event_target_value(&ev))></textarea>
            </label>
            <label>"Base branch"
                <input type="text" prop:value=move || form.with(|f| f.base_branch.clone())
                    on:input=move |ev| form.update(|f| f.base_branch = event_target_value(&ev)) />
            </label>
            <label>"Max turns"
                <input type="number" min="1" prop:value=move || form.with(|f| f.max_turns.to_string())
                    on:input=move |ev| {
                        if let Ok(turns) = event_target_value(&ev).parse::<u32>() {
                            form.update(|f| f.max_turns = turns);
                        }
                    } />
            </label>
            <label>"Ask"
                <select on:change=move |ev| {
                    let ask = if event_target_value(&ev) == "auto_default" {
                        AskPolicy::AutoDefault
                    } else {
                        AskPolicy::FailClosed
                    };
                    form.update(|f| f.ask = ask);
                }>
                    <option value="fail_closed">"Fail closed (no answer)"</option>
                    <option value="auto_default">"Auto default"</option>
                </select>
            </label>
            <label>"Sandbox"
                <select on:change=move |ev| {
                    let sandbox = if event_target_value(&ev) == "off" {
                        SandboxPolicy::Off
                    } else {
                        SandboxPolicy::Required
                    };
                    form.update(|f| draft::set_sandbox(f, sandbox));
                }>
                    <option value="required">"Required (container)"</option>
                    <option value="off">"Off (host, audited)"</option>
                </select>
            </label>
            {move || form.with(|f| draft::cost_stop_note(f.max_cost_micro)).map(|text| view! { <p class="muted">{text}</p> })}
            {move || notice.get().map(|text| view! { <p role="alert">{text}</p> })}
            <button type="submit">"Create task"</button>
            <Show when=move || confirm.get()>
                <div role="alertdialog" aria-modal="true" aria-labelledby="sandbox-title" class="task-confirm">
                    <h4 id="sandbox-title">"Run without the sandbox?"</h4>
                    <p>{draft::SANDBOX_OFF_CONSEQUENCE}</p>
                    <button type="button" on:click=move |_| {
                        form.update(draft::confirm_sandbox_off);
                        confirm.set(false);
                        submit_form(ctx, form, confirm, keys, notice);
                    }>"Confirm sandbox off"</button>
                    <button type="button" on:click=move |_| {
                        form.update(draft::cancel_sandbox_off);
                        confirm.set(false);
                    }>"Cancel"</button>
                </div>
            </Show>
        </form>
    }
}
