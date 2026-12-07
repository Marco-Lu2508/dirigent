//! The link between the palette and an active layout host. The palette lives outside the host, so the host marks
//! itself active and listens on a one-slot command signal. The signals are reference-counted (`ArcRwSignal`), so
//! they belong to no component and survive the host being unmounted.

use dirigent_types::PanelId;
use leptos::prelude::*;

use super::state::LayoutCommand;

#[derive(Clone)]
struct Bus {
    active: ArcRwSignal<bool>,
    command: ArcRwSignal<Option<LayoutCommand>>,
}

thread_local! {
    static BUS: Bus = Bus { active: ArcRwSignal::new(false), command: ArcRwSignal::new(None) };
}

/// The signal that is `true` while a layout host is mounted.
#[must_use]
pub fn active() -> ArcRwSignal<bool> {
    BUS.with(|bus| bus.active.clone())
}

/// The signal that carries the pending command to the host.
#[must_use]
pub fn command() -> ArcRwSignal<Option<LayoutCommand>> {
    BUS.with(|bus| bus.command.clone())
}

/// Hands `cmd` to the host. Returns `false` (and does nothing) when no host is mounted.
pub fn send(cmd: LayoutCommand) -> bool {
    if active().get_untracked() {
        command().set(Some(cmd));
        true
    } else {
        false
    }
}

/// Shows or hides `panel` in the open layout host (the palette's panel toggle). Returns `false` when no host is
/// mounted, so the caller can fall back to its own path.
pub fn toggle_panel(panel: PanelId) -> bool {
    send(LayoutCommand::Toggle(panel))
}
