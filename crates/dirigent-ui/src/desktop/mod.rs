//! Computer-use pane (P5 PFM2): the virtual desktop's frames, the start and stop controls and the input. The state, the
//! reducers and the choice of the pane are pure and tested natively; `pane` and the drawing in `frame` are browser glue
//! that compiles for wasm32 and was not executed (no browser on this host). The pane is shown in the tab shell only when
//! the server says `enabled && sandboxed`.

pub mod frame;
pub mod pane;

use dirigent_protocol::api::DesktopStatus;
use dirigent_protocol::routes;
use dirigent_types::DesktopEvent;
use gloo_net::http::Request;
use leptos::prelude::*;
use leptos::task::spawn_local;
use web_sys::RequestCredentials;

pub use self::frame::{Frame, apply_frame};
use crate::app::Ctx;
use crate::state::Panel;

/// What the desktop pane knows: the last status the server reported and the newest frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopState {
    /// The status of the last `GET` or `POST` of the desktop routes; `None` until the first answer.
    pub status: Option<DesktopStatus>,
    /// The newest frame of the running desktop.
    pub frame: Option<Frame>,
    /// Sequence number of the newest frame; a frame with a number not above it is dropped.
    pub last_seq: u64,
}

/// Which content the pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneState {
    /// No status has arrived yet.
    Loading,
    /// Computer use is switched off in the settings: no canvas.
    Off,
    /// Computer use is on but the process is not inside the sandbox image: no canvas.
    Unavailable,
    /// Enabled and sandboxed: the start control and, while a desktop runs, the canvas.
    Live,
}

/// The pane's content for a status. Only `enabled && sandboxed` reaches the canvas.
#[must_use]
pub fn pane_state(status: Option<&DesktopStatus>) -> PaneState {
    match status {
        None => PaneState::Loading,
        Some(status) if !status.enabled => PaneState::Off,
        Some(status) if !status.sandboxed => PaneState::Unavailable,
        Some(_) => PaneState::Live,
    }
}

/// Folds one desktop event into the state. A stop clears the frame and the sequence and marks the status stopped.
pub fn apply_event(state: &mut DesktopState, event: &DesktopEvent) {
    match event {
        DesktopEvent::Frame { seq, width, height, jpeg_b64 } => {
            let _ = apply_frame(state, *seq, *width, *height, jpeg_b64);
        }
        DesktopEvent::Stopped { .. } => {
            state.frame = None;
            state.last_seq = 0;
            if let Some(status) = state.status.as_mut() {
                status.running = false;
                status.width = 0;
                status.height = 0;
            }
        }
    }
}

/// The nav tab of the desktop. It also loads the status, so the tab appears on the first load when the server
/// reports `enabled && sandboxed`.
pub fn desktop_tab(ctx: Ctx) -> impl IntoView {
    load_status(ctx);
    let selected = move || ctx.state.with(|s| s.panel) == Panel::Desktop;
    let live = move || ctx.state.with(|s| pane_state(s.desktop.status.as_ref())) == PaneState::Live;
    view! {
        <Show when=live>
            <button
                type="button"
                class="nav-tab"
                aria-current=move || if selected() { "page" } else { "false" }
                on:click=move |_| ctx.state.update(|s| s.panel = Panel::Desktop)
            >
                "Desktop"
            </button>
        </Show>
    }
}

/// Fetches the status and stores it. A failed call leaves the state as it was.
pub fn load_status(ctx: Ctx) {
    spawn_local(async move {
        let Ok(response) =
            Request::get(routes::DESKTOP_STATUS).credentials(RequestCredentials::Include).send().await
        else {
            return;
        };
        if !response.ok() {
            return;
        }
        let Ok(status) = response.json::<DesktopStatus>().await else { return };
        ctx.state.update(|s| s.desktop.status = Some(status));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(enabled: bool, sandboxed: bool) -> DesktopStatus {
        DesktopStatus { enabled, sandboxed, running: false, width: 0, height: 0 }
    }

    /// The four combinations of `enabled` and `sandboxed`: only the enabled and sandboxed one reaches the canvas.
    #[test]
    fn pane_state_covers_all_four_status_combinations() {
        assert_eq!(pane_state(Some(&status(false, false))), PaneState::Off);
        assert_eq!(pane_state(Some(&status(false, true))), PaneState::Off);
        assert_eq!(pane_state(Some(&status(true, false))), PaneState::Unavailable);
        assert_eq!(pane_state(Some(&status(true, true))), PaneState::Live);
        assert_eq!(pane_state(None), PaneState::Loading);
    }

    #[test]
    fn stop_clears_the_frame_and_the_sequence() {
        let mut running = status(true, true);
        running.running = true;
        let mut state = DesktopState { status: Some(running), ..DesktopState::default() };
        apply_event(
            &mut state,
            &DesktopEvent::Frame { seq: 4, width: 8, height: 8, jpeg_b64: "AAAA".into() },
        );
        assert!(state.frame.is_some());
        apply_event(&mut state, &DesktopEvent::Stopped { reason: "gone".into() });
        assert_eq!(state.frame, None);
        assert_eq!(state.last_seq, 0);
        assert!(state.status.is_some_and(|s| !s.running));
    }
}
