//! The annotation form of the browser pane (P4 PB11): the box drawn by the drag, the note and submit. The draft checks are
//! [`super::annotate::validate_draft`]; the server repeats them. The note is a textarea value, never HTML.

use dirigent_protocol::api::AnnotateRequest;
use dirigent_protocol::routes;
use dirigent_types::{Annotation, Rect};
use leptos::ev::{Event, SubmitEvent};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::annotate::validate_draft;
use super::state::AnnotationChip;
use super::wire::tab_path;
use crate::api::post;
use crate::app::Ctx;

/// Form for the note of a drawn box. Submitting posts the annotation for the open agent session.
#[component]
pub fn AnnotateForm(ctx: Ctx, draft: RwSignal<Option<Rect>>) -> impl IntoView {
    let note = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let Some(rect) = draft.get_untracked() else {
            return;
        };
        let text = note.get_untracked();
        let shown = ctx.state.with_untracked(|s| {
            s.browser.shown_frame().map(|f| (f.tab.clone(), (f64::from(f.width), f64::from(f.height))))
        });
        let Some((tab, viewport)) = shown else {
            error.set(Some("No page is shown.".to_owned()));
            return;
        };
        let Some(session) = ctx.state.with_untracked(|s| s.open.clone()) else {
            error.set(Some("Open an agent session first.".to_owned()));
            return;
        };
        let pending = ctx
            .state
            .with_untracked(|s| s.browser.annotations.iter().filter(|c| c.session == session.0).count());
        if let Err(problem) = validate_draft(pending, &text, &rect, viewport) {
            error.set(Some(problem.message().to_owned()));
            return;
        }
        let Some(path) = tab_path(routes::BROWSER_ANNOTATE, &tab) else {
            return;
        };
        let csrf = ctx.csrf.get_untracked();
        let body = AnnotateRequest {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
            note: text,
            session_id: session.clone(),
        };
        error.set(None);
        spawn_local(async move {
            match post::<_, Annotation>(&path, Some(csrf.as_str()), &body).await {
                Ok(saved) => {
                    ctx.state.update(|s| {
                        s.browser.annotations.push(AnnotationChip {
                            id: saved.id,
                            tab: saved.tab.clone(),
                            session: session.0.clone(),
                            note: saved.note.clone(),
                        });
                    });
                    note.set(String::new());
                    draft.set(None);
                }
                Err(err) => error.set(Some(err.message.clone())),
            }
        });
    };

    view! {
        <form class="browser-annotate-form" on:submit=on_submit>
            <label for="browser-note">"Note for the agent"</label>
            <textarea
                id="browser-note"
                class="browser-note"
                prop:value=move || note.get()
                on:input=move |ev: Event| note.set(event_target_value(&ev))
            ></textarea>
            <p class="browser-error" role="alert">{move || error.get().unwrap_or_default()}</p>
            <div class="browser-annotate-actions">
                <button type="submit" class="btn">"Add annotation"</button>
                <button
                    type="button"
                    class="btn"
                    on:click=move |_| {
                        draft.set(None);
                        error.set(None);
                    }
                >
                    "Cancel"
                </button>
            </div>
        </form>
    }
}
