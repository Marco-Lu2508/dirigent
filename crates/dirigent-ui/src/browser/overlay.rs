//! Cursor overlay of the viewer (P4 PB11): a positioned marker at the agent's pointer, scaled from natural frame pixels to
//! the displayed image. Nothing is drawn when the frame has no pointer position or the position cannot be scaled.

use leptos::prelude::*;

use super::logic::marker_position;

/// CSS class of the agent's marker.
const CLASS: &str = "browser-cursor browser-cursor-agent";

/// Accessible label of the agent's marker. Fixed text.
const LABEL: &str = "Agent pointer";

/// The marker of the agent's pointer over the frame. The image is drawn at its natural size (the stylesheet never scales
/// it), so the displayed size equals the natural size and the coordinates are image pixels.
#[component]
pub fn CursorOverlay(natural: (u32, u32), cursor: Option<(f64, f64)>) -> impl IntoView {
    let displayed = (f64::from(natural.0), f64::from(natural.1));
    let place = marker_position(cursor, natural, displayed);
    view! {
        {place.map(|(x, y)| {
            let style = format!("inset-inline-start: {x}px; inset-block-start: {y}px;");
            view! { <div class=CLASS style=style role="img" aria-label=LABEL></div> }
        })}
    }
}
