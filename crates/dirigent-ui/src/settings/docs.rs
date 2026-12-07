//! Documents pane: whether the Office converter is on, what that means for previews, and the PDF fallback. The
//! converter switch is a server setting (`docs.converter_enabled`); the pane only reads it.

use leptos::prelude::*;

use crate::app::Ctx;

/// What a PDF preview shows.
pub const PDF_NOTE: &str =
    "PDF pages render only in the sandbox. Without it, the preview shows extracted text.";

/// What the pane shows for the converter state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocsView {
    /// Converter state line.
    pub converter: &'static str,
    /// `true` when Office previews are unavailable (the converter is off).
    pub preview_unavailable: bool,
    /// The PDF fallback note.
    pub pdf_note: &'static str,
}

/// The pane's view-model for the converter setting.
#[must_use]
pub fn docs_view(converter_enabled: bool) -> DocsView {
    DocsView {
        converter: if converter_enabled { "Office converter: on" } else { "Office converter: off" },
        preview_unavailable: !converter_enabled,
        pdf_note: PDF_NOTE,
    }
}

/// The documents pane. It reads the converter setting from the settings state the server publishes.
#[component]
pub fn DocsPane(ctx: Ctx) -> impl IntoView {
    let enabled = move || ctx.state.with(|state| state.settings.docs.converter_enabled);
    view! {
        <section class="settings-section platform-pane" aria-labelledby="settings-docs">
            <h3 id="settings-docs">"Documents"</h3>
            {move || {
                let view = docs_view(enabled());
                view! {
                    <p>{view.converter}</p>
                    {view.preview_unavailable.then(|| view! {
                        <p role="status" class="settings-note">"Office previews are unavailable until the converter is on."</p>
                    })}
                    <p class="settings-note">{view.pdf_note}</p>
                }
            }}
        </section>
    }
}
