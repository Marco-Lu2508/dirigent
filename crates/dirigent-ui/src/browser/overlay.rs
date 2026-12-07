//! Cursor overlay of the viewer: a positioned marker at the pointer of the page, scaled from natural frame pixels to the
//! displayed image. The owner's pointer and the agent's pointer are drawn with different classes. The scaling is
//! [`super::viewer::scale_cursor`]; a position that cannot be scaled draws nothing.

use leptos::prelude::*;

use super::viewer::scale_cursor;

/// Which pointer a marker stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    /// The pointer of the user who took over the browser.
    Owner,
    /// The pointer of the agent.
    Agent,
}

impl Pointer {
    /// CSS class of the marker.
    #[must_use]
    pub fn class(self) -> &'static str {
        match self {
            Self::Owner => "browser-cursor browser-cursor-owner",
            Self::Agent => "browser-cursor browser-cursor-agent",
        }
    }

    /// Accessible label of the marker. Fixed text.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Owner => "Your pointer",
            Self::Agent => "Agent pointer",
        }
    }
}

/// Position of a marker in displayed CSS pixels, or `None` when the position cannot be placed.
#[must_use]
pub fn marker_position(
    cursor: Option<(f64, f64)>,
    natural: (u32, u32),
    displayed: (f64, f64),
) -> Option<(f64, f64)> {
    scale_cursor(cursor?, natural, displayed)
}

/// The marker of the agent's pointer over the frame. Nothing is drawn when the frame has no pointer position.
#[component]
pub fn CursorOverlay(natural: (u32, u32), cursor: Option<(f64, f64)>) -> impl IntoView {
    // The displayed size is the natural size here: the image is rendered at its frame size and CSS scales it with the
    // same ratio, so the overlay coordinates are CSS pixels of the image box.
    let displayed = (f64::from(natural.0), f64::from(natural.1));
    let place = marker_position(cursor, natural, displayed);
    view! {
        {place.map(|(x, y)| {
            let style = format!("inset-inline-start: {x}px; inset-block-start: {y}px;");
            let pointer = Pointer::Agent;
            view! {
                <div class=pointer.class() style=style role="img" aria-label=pointer.label()></div>
            }
        })}
    }
}
