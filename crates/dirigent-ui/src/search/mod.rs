//! Workspace search in the browser (P2 ED25): the file finder overlay (`Ctrl/Cmd+P`) and the content search panel
//! (`Ctrl/Cmd+Shift+F`). The pure state lives in `finder` and `content` and is tested natively in `tests/search_ui.rs`;
//! `view` and `view_content` are the Leptos glue and compile for wasm32 only.

pub mod content;
pub mod finder;
pub mod view;
pub mod view_content;

use dirigent_types::SearchEvent;
use leptos::prelude::*;

pub use content::ContentSearch;

use crate::app::Ctx;

/// Applies one `GlobalEvent::Search` to the content search of the app state. Returns whether the event was taken.
pub fn apply_event(search: &mut ContentSearch, search_id: &str, event: &SearchEvent) -> bool {
    search.apply(search_id, event.clone())
}

/// Mounts both search surfaces. The finder is always mounted and shows itself on `Ctrl/Cmd+P`; the content panel
/// shows on `Ctrl/Cmd+Shift+F`.
#[component]
pub fn SearchLayer(ctx: Ctx) -> impl IntoView {
    let content_open = RwSignal::new(false);
    let key = window_event_listener(leptos::ev::keydown, move |ev| {
        if (ev.ctrl_key() || ev.meta_key()) && ev.shift_key() && ev.key().eq_ignore_ascii_case("f") {
            ev.prevent_default();
            content_open.set(true);
        }
    });
    on_cleanup(move || key.remove());
    view! {
        <view::FinderOverlay ctx=ctx />
        <Show when=move || content_open.get()>
            <view_content::ContentPanel ctx=ctx />
        </Show>
    }
}
