//! Session header controls for Prime: model and other controls, compact, autonomy and export. Every control is shown
//! only when the agent supports it.

use std::time::Duration;

use dirigent_protocol::api::{CompactRequest, ExportRequest, ExportResponse, SetControlRequest};
use dirigent_protocol::routes;
use dirigent_types::{ControlValue, ExportFormat, SessionControls as Controls};
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use crate::app::Ctx;
use crate::panels::goal::AutonomyDialog;
use crate::panels::{PrimePanels, call, fire, open_id, open_panel_set, with_detail};
use crate::sidebar_sessions::next_menu_index;

/// One control of the session as the header shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ControlRow {
    /// Control id, sent back when it changes.
    pub id: String,
    /// Accessible name.
    pub label: String,
    /// What the control holds.
    pub input: ControlInput,
}

/// The input a control needs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ControlInput {
    /// A choice among named values; `selected` is the current value.
    Select {
        /// (value, name) pairs.
        choices: Vec<(String, String)>,
        /// The current value.
        selected: String,
    },
    /// An on/off switch.
    Toggle(bool),
}

/// The controls to render. A select without choices is dropped, since nothing can be picked.
#[must_use]
pub fn control_rows(controls: &Controls) -> Vec<ControlRow> {
    controls
        .options
        .iter()
        .filter_map(|option| {
            let input = match &option.value {
                ControlValue::Toggle(on) => ControlInput::Toggle(*on),
                ControlValue::Select(selected) if !option.choices.is_empty() => ControlInput::Select {
                    choices: option.choices.iter().map(|c| (c.value.clone(), c.name.clone())).collect(),
                    selected: selected.clone(),
                },
                ControlValue::Select(_) => return None,
            };
            Some(ControlRow { id: option.id.clone(), label: option.name.clone(), input })
        })
        .collect()
}

/// The export formats the menu offers, with their labels.
pub const EXPORT_CHOICES: [(ExportFormat, &str); 2] =
    [(ExportFormat::Html, "HTML"), (ExportFormat::Jsonl, "JSON Lines")];

/// Whether a download URL from the server may be followed: a path on this origin, never another site.
#[must_use]
pub fn safe_download_url(url: &str) -> bool {
    url.starts_with('/') && !url.starts_with("//") && !url.contains('\\')
}

/// Moves keyboard focus to the element with this DOM id, if it exists.
pub fn focus_id(id: &str) {
    if let Some(el) =
        document().get_element_by_id(id).and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = el.focus();
    }
}

fn set_control(ctx: Ctx, control_id: String, value: ControlValue) {
    if let Some(session_id) = open_id(ctx) {
        fire(ctx, routes::SESSION_CONTROL, &SetControlRequest { session_id, control_id, value });
    }
}

fn export(ctx: Ctx, format: ExportFormat) {
    let Some(session_id) = open_id(ctx) else { return };
    spawn_local(async move {
        let body = ExportRequest { session_id, format };
        match call::<_, ExportResponse>(ctx, routes::SESSION_EXPORT, &body).await {
            Some(done) if safe_download_url(&done.url) => {
                let _ = window().location().set_href(&done.url);
            }
            Some(_) => ctx.error.set(Some("The server returned an unusable export link".into())),
            None => {}
        }
    });
}

fn control_view(ctx: Ctx, row: ControlRow) -> impl IntoView {
    let id = row.id.clone();
    let dom_id = format!("control-{}", row.id);
    match row.input {
        ControlInput::Toggle(on) => view! {
            <label class="control">
                <input type="checkbox" prop:checked=on
                    on:change=move |ev| set_control(ctx, id.clone(), ControlValue::Toggle(event_target_checked(&ev))) />
                {row.label}
            </label>
        }
        .into_any(),
        ControlInput::Select { choices, selected } => view! {
            <label class="control" for=dom_id.clone()>{row.label}</label>
            <select id=dom_id prop:value=selected
                on:change=move |ev| set_control(ctx, id.clone(), ControlValue::Select(event_target_value(&ev)))>
                {choices.into_iter().map(|(value, name)| view! { <option value=value>{name}</option> }).collect_view()}
            </select>
        }
        .into_any(),
    }
}

/// The export menu: a button that opens a list of formats; arrow keys move, Escape closes and returns focus.
#[component]
fn ExportMenu(ctx: Ctx) -> impl IntoView {
    let shown = RwSignal::new(false);
    let item_id = |i: usize| format!("export-menu-{i}");
    let close = move || {
        shown.set(false);
        focus_id("export-menu-btn");
    };
    let open_first = move || {
        shown.set(true);
        set_timeout(move || focus_id("export-menu-0"), Duration::ZERO);
    };
    let on_menu_key = move |ev: KeyboardEvent| {
        let key = ev.key();
        if key == "Escape" || key == "Tab" {
            ev.prevent_default();
            close();
            return;
        }
        let current = (0..EXPORT_CHOICES.len())
            .find(|i| document().active_element().is_some_and(|el| el.id() == format!("export-menu-{i}")))
            .unwrap_or(0);
        if let Some(next) = next_menu_index(current, &key, EXPORT_CHOICES.len()) {
            ev.prevent_default();
            focus_id(&item_id(next));
        }
    };
    view! {
        <div class="export-menu">
            <button type="button" id="export-menu-btn" aria-haspopup="menu" aria-expanded=move || shown.get().to_string()
                on:click=move |_| if shown.get_untracked() { close() } else { open_first() }
                on:keydown=move |ev: KeyboardEvent| if ev.key() == "ArrowDown" { ev.prevent_default(); open_first(); }>
                "Export"
            </button>
            {move || (shown.get()).then(|| view! { <ul role="menu" aria-label="Export format" class="session-menu" on:keydown=on_menu_key>
                    {EXPORT_CHOICES.iter().enumerate().map(|(i, (format, name))| {
                        let format = *format;
                        view! {
                            <li role="none">
                                <button type="button" role="menuitem" id=item_id(i) tabindex="-1"
                                    on:click=move |_| { close(); export(ctx, format); }>{*name}</button>
                            </li>
                        }
                    }).collect_view()}
                </ul> }.into_any())}
        </div>
    }
}

/// Header of the open session: its controls, then the Prime panels its agent supports.
#[component]
pub fn SessionControls(ctx: Ctx) -> impl IntoView {
    let set = Memo::new(move |_| open_panel_set(ctx));
    let rows =
        move || with_detail(ctx, |d| d.controls.as_ref().map(control_rows)).flatten().unwrap_or_default();
    let has_session = move || ctx.state.with(|s| s.open.is_some());
    let autonomy_shown = RwSignal::new(false);
    view! {
        {move || (has_session()).then(|| view! { <div class="session-controls" role="group" aria-label="Session header controls">
                {move || rows().into_iter().map(|row| control_view(ctx, row).into_any()).collect_view()}
                {move || (set.get().compact).then(|| view! { <button type="button" on:click=move |_| {
                        if let Some(session_id) = open_id(ctx) {
                            fire(ctx, routes::COMPACT_SESSION, &CompactRequest { session_id, instructions: None });
                        }
                    }>"Compact context"</button> }.into_any())}
                {move || (set.get().autonomy).then(|| view! { <button type="button" id="autonomy-btn" aria-haspopup="dialog" on:click=move |_| {
                        autonomy_shown.set(true);
                        set_timeout(move || focus_id("autonomy-continuations"), Duration::ZERO);
                    }>"Autonomy"</button> }.into_any())}
                {move || (set.get().export).then(|| view! { <ExportMenu ctx=ctx /> }.into_any())}
            </div>
            {move || (autonomy_shown.get()).then(|| view! { <AutonomyDialog ctx=ctx shown=autonomy_shown /> }.into_any())}
            <PrimePanels ctx=ctx /> }.into_any())}
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::{ControlChoice, ControlKind, ControlOption, ControlSource};

    use super::*;

    fn option(id: &str, value: ControlValue, choices: &[(&str, &str)]) -> ControlOption {
        ControlOption {
            id: id.into(),
            name: id.to_uppercase(),
            description: None,
            kind: ControlKind::Model,
            source: ControlSource::Native,
            value,
            choices: choices
                .iter()
                .map(|(v, n)| ControlChoice {
                    value: (*v).into(),
                    name: (*n).into(),
                    description: None,
                    group: None,
                })
                .collect(),
        }
    }

    #[test]
    fn controls_become_selects_and_toggles_and_choiceless_selects_are_dropped() {
        let controls = Controls {
            options: vec![
                option("model", ControlValue::Select("a".into()), &[("a", "Alpha"), ("b", "Beta")]),
                option("fast", ControlValue::Toggle(true), &[]),
                option("empty", ControlValue::Select("x".into()), &[]),
            ],
        };
        let rows = control_rows(&controls);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0].input,
            ControlInput::Select {
                choices: vec![("a".into(), "Alpha".into()), ("b".into(), "Beta".into())],
                selected: "a".into()
            }
        );
        assert_eq!(rows[1].input, ControlInput::Toggle(true));
    }

    #[test]
    fn download_links_must_stay_on_this_origin() {
        assert!(safe_download_url("/api/v1/exports/abc"));
        assert!(!safe_download_url("https://evil.example/x"));
        assert!(!safe_download_url("//evil.example/x"));
        assert!(!safe_download_url("/\\evil.example"));
        assert!(!safe_download_url("javascript:alert(1)"));
    }
}
