//! The layer of the board (P4 PB14, UIW1): one `div` holds the visible items, positioned by the layer's `transform`. Items are
//! `div`s with text nodes only; a click selects the item. Compiles for wasm32; the behaviour is in the pure modules.

use dirigent_types::CanvasItem;
use leptos::prelude::*;

use super::item::{kind_class, label};

/// The layer with the visible items. `transform` is the CSS transform of the layer; `items` are the culled items; `select`
/// receives the id of an item the user clicks.
#[component]
pub fn CanvasLayer(
    /// CSS transform of the layer, read reactively.
    transform: impl Fn() -> String + Send + Sync + 'static,
    /// The visible items, read reactively.
    items: impl Fn() -> Vec<CanvasItem> + Send + Sync + 'static,
    /// Called with the id of a clicked item.
    select: Callback<u64>,
) -> impl IntoView {
    view! {
        <div class="canvas-layer" style=move || format!("transform: {}", transform())>
            <For
                each=items
                key=|item| item.id
                children=move |item: CanvasItem| {
                    // Physical left/top: board coordinates do not mirror under RTL, so the layer transform and the items stay in step.
                    let style = format!("left: {}px; top: {}px; width: {}px; height: {}px; z-index: {};", item.x, item.y, item.w, item.h, item.z);
                    let class = format!("canvas-item {}", kind_class(item.kind));
                    let text = label(&item);
                    let id = item.id;
                    view! {
                        <div class=class style=style on:click=move |_| select.run(id)>
                            {text}
                        </div>
                    }
                }
            />
        </div>
    }
}
