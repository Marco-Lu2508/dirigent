//! The command palette: an overlay that lists the registry, filters it by fuzzy match and runs the chosen command.
//!
//! The pure parts (`filter`, `route_key`, `Dispatch`) are native-testable. The component mounts the overlay and the
//! root key listener; it compiles under wasm32 and its DOM behaviour was not executed (no browser on this host).

pub mod commands;
pub mod focus;

#[cfg(test)]
mod tests;

use leptos::ev::{KeyboardEvent, keydown};
use leptos::prelude::*;

use crate::app::Ctx;
use crate::layout::{self, state::LayoutCommand};
use crate::terminal::commands::TermCommand;
use commands::{COMMANDS, CommandId, label_en, lookup_chord, spec_of};
use focus::{Focus, Region, is_app_chord};

/// What a key press means for the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyRoute {
    /// Run this command.
    App(CommandId),
    /// Leave the key to the focused region (the terminal grid, an input, the editor).
    Region,
}

/// Fuzzy-matches `query` against `label`: every character of the query must appear in order, ignoring case.
/// Returns a penalty (lower is better) or `None` when the query does not match. Gaps and a late start cost more.
#[must_use]
pub fn fuzzy_penalty(query: &str, label: &str) -> Option<usize> {
    let mut label_chars = label.chars().enumerate().map(|(i, c)| (i, c.to_ascii_lowercase()));
    let mut first: Option<usize> = None;
    let mut last = 0usize;
    for wanted in query.chars().map(|c| c.to_ascii_lowercase()) {
        let (pos, _) = label_chars.find(|(_, c)| *c == wanted)?;
        first.get_or_insert(pos);
        last = pos;
    }
    let first = first.unwrap_or(0);
    let span = last.saturating_sub(first);
    let gaps = span.saturating_sub(query.chars().count().saturating_sub(1));
    Some(first + gaps * 2)
}

/// Commands matching `query`, best match first. An empty query returns every command in registry order.
#[must_use]
pub fn filter(query: &str) -> Vec<CommandId> {
    let query = query.trim();
    if query.is_empty() {
        return COMMANDS.iter().map(|spec| spec.id).collect();
    }
    let mut scored: Vec<(usize, usize, CommandId)> = COMMANDS
        .iter()
        .enumerate()
        .filter_map(|(index, spec)| {
            let label = label_en(spec.label_key);
            fuzzy_penalty(query, label).map(|penalty| (penalty, index, spec.id))
        })
        .collect();
    // Best penalty first; ties keep registry order.
    scored.sort_by_key(|&(penalty, index, _)| (penalty, index));
    scored.into_iter().map(|(_, _, id)| id).collect()
}

/// Decides what a canonical chord means. Palette open: every key stays in the palette. Otherwise an app chord runs its
/// command; anything else goes to the focused region.
#[must_use]
pub fn route_key(canonical_chord: &str, focus: &Focus) -> KeyRoute {
    if focus.current() == Region::Palette {
        return KeyRoute::Region;
    }
    if is_app_chord(canonical_chord)
        && let Some(id) = lookup_chord(canonical_chord)
    {
        return KeyRoute::App(id);
    }
    KeyRoute::Region
}

/// What running a command does to the app. The glue applies it; the mapping is pure and tested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatch {
    /// Open the palette.
    OpenPalette,
    /// Show the settings panel.
    ShowSettings,
    /// Restore the TERM0 default layout and save it.
    ResetLayout,
    /// Show or hide a dock panel; only an active layout host can do it, else the palette says so.
    TogglePanel(dirigent_types::PanelId),
    /// A terminal tab command: new, close, next, previous.
    Terminal(TermCommand),
    /// The command's target is not in the merged code yet; the palette says so.
    NotWired(CommandId),
}

/// Maps a command to its effect. Panels that do not exist in the merged code are `NotWired` and are never faked.
#[must_use]
pub fn dispatch(id: CommandId) -> Dispatch {
    match id {
        CommandId::OpenPalette => Dispatch::OpenPalette,
        CommandId::TogglePanel(dirigent_types::PanelId::Settings) => Dispatch::ShowSettings,
        CommandId::TogglePanel(panel) => Dispatch::TogglePanel(panel),
        CommandId::ResetLayout => Dispatch::ResetLayout,
        CommandId::NewTerminal => Dispatch::Terminal(TermCommand::New),
        CommandId::CloseTerminal => Dispatch::Terminal(TermCommand::Close),
        CommandId::NextTerminal => Dispatch::Terminal(TermCommand::Next),
        CommandId::PrevTerminal => Dispatch::Terminal(TermCommand::Prev),
        other => Dispatch::NotWired(other),
    }
}

/// Mounts the palette overlay and installs the root key listener. Keys reach it from the whole window.
#[component]
pub fn Palette(ctx: Ctx) -> impl IntoView {
    let focus = RwSignal::new(Focus::new(Region::Panel));
    let query = RwSignal::new(String::new());
    let selected = RwSignal::new(0usize);
    let message = RwSignal::new(String::new());
    let open = move || focus.with(|f| f.current() == Region::Palette);

    let _listener = window_event_listener(keydown, move |ev: KeyboardEvent| {
        let press = crate::palette::press_of(&ev);
        let chord = dirigent_types::Chord::parse(&press).ok().map(|c| c.canonical());
        let Some(chord) = chord else { return };
        if chord == "Mod+Shift+p" {
            ev.prevent_default();
            focus.update(Focus::open_palette);
            query.set(String::new());
            selected.set(0);
            return;
        }
        if open() {
            if ev.key() == "Escape" {
                ev.prevent_default();
                focus.update(Focus::close_palette);
            } else if ev.key() == "Tab" && focus.with_untracked(Focus::tab) {
                ev.prevent_default();
            }
            return;
        }
        if let KeyRoute::App(id) = focus.with_untracked(|f| route_key(&chord, f)) {
            ev.prevent_default();
            run(ctx, id, focus, message);
        }
    });

    let matches = move || filter(&query.get());
    view! {
        <Show when=open>
            <div class="palette-overlay" role="dialog" aria-modal="true" aria-label="Command palette">
                <input
                    type="text"
                    class="palette-input"
                    aria-label="Search commands"
                    prop:value=move || query.get()
                    on:input=move |ev| {
                        query.set(event_target_value(&ev));
                        selected.set(0);
                    }
                    on:keydown=move |ev: KeyboardEvent| match ev.key().as_str() {
                        "ArrowDown" => {
                            ev.prevent_default();
                            selected.update(|i| *i = (*i + 1).min(filter(&query.get_untracked()).len().saturating_sub(1)));
                        }
                        "ArrowUp" => {
                            ev.prevent_default();
                            selected.update(|i| *i = i.saturating_sub(1));
                        }
                        "Enter" => {
                            ev.prevent_default();
                            let list = filter(&query.get_untracked());
                            if let Some(id) = list.get(selected.get_untracked()).copied() {
                                focus.update(Focus::close_palette);
                                run(ctx, id, focus, message);
                            }
                        }
                        _ => {}
                    }
                />
                <ul class="palette-list" role="listbox">
                    {move || {
                        matches()
                            .into_iter()
                            .enumerate()
                            .map(|(i, id)| {
                                let label = spec_of(id).map_or("", |s| label_en(s.label_key));
                                let class = move || if selected.get() == i { "palette-item selected" } else { "palette-item" };
                                view! {
                                    <li role="option" class=class aria-selected=move || (selected.get() == i).to_string()>
                                        {label}
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
                <p role="status" class="palette-status">{move || message.get()}</p>
            </div>
        </Show>
    }
}

/// Runs a command and applies its dispatch. Unwired targets set the status line instead of doing nothing silently.
/// While the Layout view is mounted, `TogglePanel` (any panel) and `ResetLayout` go to it; `ResetLayout` without a
/// host saves the default layout directly.
fn run(ctx: Ctx, id: CommandId, focus: RwSignal<Focus>, message: RwSignal<String>) {
    let not_wired = || message.set("That command is not available in this build yet".to_owned());
    if let CommandId::TogglePanel(panel) = id
        && layout::bus::send(LayoutCommand::Toggle(panel))
    {
        message.set(format!("{} toggled in the layout", layout::state::panel_label(panel)));
        return;
    }
    match dispatch(id) {
        Dispatch::OpenPalette => focus.update(Focus::open_palette),
        Dispatch::ShowSettings => message.set("Settings opened".to_owned()),
        Dispatch::ResetLayout => {
            if layout::bus::send(LayoutCommand::Reset) {
                message.set("Layout reset to the default".to_owned());
            } else {
                reset_layout_saved(ctx, message);
            }
        }
        Dispatch::Terminal(command) => message.set(crate::terminal::commands::run(ctx, command).to_owned()),
        Dispatch::TogglePanel(_) | Dispatch::NotWired(_) => not_wired(),
    }
}

/// Saves the TERM0 default layout when no layout host is mounted (the Layout tab reads it from the settings).
fn reset_layout_saved(ctx: Ctx, message: RwSignal<String>) {
    message.set("Resetting the layout…".to_owned());
    leptos::task::spawn_local(async move {
        match layout::persist::send_layout(ctx, layout::state::default_layout()).await {
            Ok(_) => message.set("Layout reset to the default".to_owned()),
            Err(err) => {
                message.set(String::new());
                ctx.error.set(Some(err));
            }
        }
    });
}

/// The canonical text of a key press, for the chord parser (`Mod` is Cmd on macOS, Ctrl elsewhere).
fn press_of(ev: &KeyboardEvent) -> String {
    let mac = leptos::prelude::window().navigator().platform().unwrap_or_default().contains("Mac");
    let mut parts: Vec<&str> = Vec::new();
    // On macOS `Mod` is Cmd (meta) and Ctrl stays a plain modifier; elsewhere `Mod` is Ctrl and Meta stays Meta.
    let (modkey, ctrl, meta) =
        if mac { (ev.meta_key(), ev.ctrl_key(), false) } else { (ev.ctrl_key(), false, ev.meta_key()) };
    if modkey {
        parts.push("Mod");
    }
    if ctrl {
        parts.push("Ctrl");
    }
    if ev.alt_key() {
        parts.push("Alt");
    }
    if ev.shift_key() {
        parts.push("Shift");
    }
    if meta {
        parts.push("Meta");
    }
    let key = ev.key();
    if matches!(key.as_str(), "Shift" | "Control" | "Alt" | "Meta" | "OS" | "AltGraph" | "Dead" | "") {
        return String::new();
    }
    parts.push(if key == " " { "Space" } else { key.as_str() });
    parts.join("+")
}
