//! Annotation chips above the composer (P4 PB11): one chip per pending annotation of the open session. The chip text is
//! the note as typed, shown as a text node. Nothing here renders page text as HTML.

use leptos::prelude::*;

use crate::app::Ctx;

/// The annotation chips of the open session. Renders nothing when there are none.
#[component]
pub fn AnnotationChips(ctx: Ctx) -> impl IntoView {
    let chips = move || {
        ctx.state.with(|s| {
            let open = s.open.as_ref().map(|id| id.as_str().to_owned());
            s.browser
                .annotations
                .iter()
                .filter(|c| open.as_deref() == Some(c.session.as_str()))
                .map(|c| (c.id, c.note.clone()))
                .collect::<Vec<_>>()
        })
    };
    view! {
        <Show when=move || !chips().is_empty()>
            <ul class="browser-chips" aria-label="Page annotations for the next prompt">
                {move || {
                    chips()
                        .into_iter()
                        .map(|(id, note)| view! { <li class="browser-chip" data-id=id.to_string()>{note}</li> })
                        .collect_view()
                }}
            </ul>
        </Show>
    }
}
