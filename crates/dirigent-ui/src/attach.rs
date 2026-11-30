//! Attachment controls in the composer. Drawn by CV-20.

use leptos::prelude::*;

/// Button that opens the file picker. Empty until CV-20.
#[component]
pub fn AttachButton() -> impl IntoView {
    view! { <div class="attach-button"></div> }
}

/// Row of attachments on the draft. Empty until CV-20.
#[component]
pub fn AttachmentTray() -> impl IntoView {
    view! { <div class="attachment-tray" aria-label="Attachments"></div> }
}
