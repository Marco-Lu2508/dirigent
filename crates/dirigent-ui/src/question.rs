//! Agent questions: a prompt that waits for the user's answer. The dialog controls (HM-H8b) build on this view model.

use dirigent_protocol::api::{Ack, QuestionAnswerRequest};
use dirigent_protocol::routes;
use std::collections::HashMap;

use dirigent_types::{QuestionId, QuestionKind, QuestionRequest, QuestionResolution, SessionId};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post;
use crate::app::Ctx;
use crate::ask_state::{DialogView, RequestView};

/// What the user has entered in the dialog so far. Pure data, so the answer rules are tested natively.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// Choice ids picked, in pick order.
    pub selected: Vec<String>,
    /// Text typed for a free-text question.
    pub text: String,
}

/// Records a click on choice `id`. A single-choice question keeps only the latest pick; a multi-choice question
/// toggles the choice.
pub fn pick(draft: &mut Draft, id: &str, multi: bool) {
    if !multi {
        draft.selected = vec![id.to_owned()];
    } else if let Some(pos) = draft.selected.iter().position(|picked| picked == id) {
        draft.selected.remove(pos);
    } else {
        draft.selected.push(id.to_owned());
    }
}

/// Turns the draft into an answer, or returns the reason it cannot be sent yet. Whitespace-only text is empty.
///
/// # Errors
///
/// Returns a message for the user when a text answer is empty, a choice answer has nothing picked, or a
/// single-choice answer has more than one pick.
pub fn build_answer(kind: &QuestionKind, draft: &Draft) -> Result<QuestionResolution, String> {
    match kind {
        QuestionKind::Text => {
            let text = draft.text.trim();
            if text.is_empty() {
                return Err("Type an answer first.".to_owned());
            }
            Ok(QuestionResolution::Answered { answers: vec![text.to_owned()] })
        }
        QuestionKind::Choice { multi, .. } => {
            if draft.selected.is_empty() {
                return Err("Pick at least one choice.".to_owned());
            }
            if !multi && draft.selected.len() > 1 {
                return Err("Pick one choice.".to_owned());
            }
            Ok(QuestionResolution::Answered { answers: draft.selected.clone() })
        }
    }
}

/// Turns the draft of one request of the extended dialog into an answer. A choice request accepts picked options,
/// free text, or both (the text is appended as the last answer).
///
/// # Errors
///
/// Returns a message for the user when nothing is picked or typed, or the single-choice rule is broken.
pub fn build_request_answer(kind: &QuestionKind, draft: &Draft) -> Result<QuestionResolution, String> {
    let QuestionKind::Choice { .. } = kind else { return build_answer(kind, draft) };
    let text = draft.text.trim();
    if draft.selected.is_empty() {
        if text.is_empty() {
            return Err("Pick a choice or type an answer.".to_owned());
        }
        return Ok(QuestionResolution::Answered { answers: vec![text.to_owned()] });
    }
    let picked = Draft { selected: draft.selected.clone(), text: String::new() };
    let mut answer = build_answer(kind, &picked)?;
    if let (QuestionResolution::Answered { answers }, false) = (&mut answer, text.is_empty()) {
        answers.push(text.to_owned());
    }
    Ok(answer)
}

/// Sends a resolution for the open session's question. Failures go to the error banner.
fn send(ctx: Ctx, request_id: QuestionId, answer: QuestionResolution) {
    let Some(session_id) = ctx.state.with_untracked(|s| s.open.clone()) else {
        return;
    };
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = QuestionAnswerRequest { session_id, request_id, answer };
        if let Err(err) = post::<_, Ack>(routes::ANSWER_QUESTION, Some(token.as_str()), &body).await {
            ctx.error.set(Some(err.message.clone()));
        }
    });
}

/// What a question row shows, computed without the DOM so it can be tested natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    /// The question text.
    pub prompt: String,
    /// Choices as `(id, label)`. Empty for a free-text question.
    pub options: Vec<(String, String)>,
    /// Whether several choices may be picked.
    pub multi: bool,
    /// Status line once answered, declined or cancelled; `None` while waiting.
    pub outcome: Option<String>,
}

/// Builds the view model of a question from the transcript.
#[must_use]
pub fn question_view(request: &QuestionRequest) -> QuestionView {
    let (options, multi) = match &request.kind {
        QuestionKind::Text => (Vec::new(), false),
        QuestionKind::Choice { options, multi } => {
            (options.iter().map(|opt| (opt.id.clone(), opt.name.clone())).collect(), *multi)
        }
    };
    let outcome = request.resolution.as_ref().map(|resolution| match resolution {
        QuestionResolution::Answered { answers } => format!("Answered: {}", answers.join(", ")),
        QuestionResolution::Declined => "Declined".to_owned(),
        QuestionResolution::Cancelled => "Cancelled".to_owned(),
    });
    QuestionView { prompt: request.message.clone(), options, multi, outcome }
}

/// Renders a question. Choices are shown read-only here; answering is done by the dialog.
#[must_use]
pub fn question(request: &QuestionRequest) -> impl IntoView {
    let view_model = question_view(request);
    let choices =
        view_model.options.iter().map(|(_, label)| view! { <li>{label.clone()}</li> }).collect_view();
    let status = match view_model.outcome {
        Some(text) => view! { <p class="muted">{text}</p> }.into_any(),
        None => view! { <p class="muted">"Waiting for your answer."</p> }.into_any(),
    };
    view! {
        <section class="question" aria-label="Question from the agent">
            <p class="question-prompt">{view_model.prompt}</p>
            <ul class="question-options">{choices}</ul>
            {status}
        </section>
    }
}

/// The dialog that answers a waiting question: choice buttons or a text box, with Submit, Decline and Cancel.
/// Once the question is resolved it shows the outcome instead.
#[must_use]
pub fn question_dialog(request: &QuestionRequest, ctx: Ctx) -> impl IntoView {
    if request.resolution.is_some() {
        return question(request).into_any();
    }
    let view_model = question_view(request);
    let kind = request.kind.clone();
    let id = request.id.clone();
    let multi = view_model.multi;
    let draft = RwSignal::new(Draft::default());
    let error = RwSignal::new(None::<String>);

    let controls = if view_model.options.is_empty() {
        view! {
            <textarea class="question-text" aria-label="Your answer"
                prop:value=move || draft.with(|d| d.text.clone())
                on:input=move |ev| draft.update(|d| d.text = event_target_value(&ev))></textarea>
        }
        .into_any()
    } else {
        let buttons = view_model
            .options
            .iter()
            .map(|(opt_id, label)| {
                let (pick_id, state_id) = (opt_id.clone(), opt_id.clone());
                view! {
                    <li><button type="button" class="question-choice"
                        aria-pressed=move || draft.with(|d| d.selected.contains(&state_id)).to_string()
                        on:click=move |_| draft.update(|d| pick(d, &pick_id, multi))>{label.clone()}</button></li>
                }
            })
            .collect_view();
        view! { <ul class="question-options">{buttons}</ul> }.into_any()
    };

    let (submit_kind, submit_id) = (kind, id.clone());
    let submit = move |_| match build_answer(&submit_kind, &draft.get_untracked()) {
        Ok(answer) => {
            error.set(None);
            send(ctx, submit_id.clone(), answer);
        }
        Err(message) => error.set(Some(message)),
    };
    let decline_id = id.clone();
    let cancel_id = id.clone();

    view! {
        <section class="question question-dialog" aria-label="Question from the agent">
            <p class="question-prompt">{view_model.prompt}</p>
            {controls}
            {move || error.get().map(|text| view! { <p class="question-error" role="alert">{text}</p> })}
            <div class="question-actions">
                <button type="button" class="question-submit" on:click=submit>"Submit"</button>
                <button type="button" class="question-decline"
                    on:click=move |_| send(ctx, decline_id.clone(), QuestionResolution::Declined)>"Decline"</button>
                <button type="button" class="question-cancel"
                    on:click=move |_| send(ctx, cancel_id.clone(), QuestionResolution::Cancelled)>"Cancel"</button>
            </div>
        </section>
    }
    .into_any()
}

/// Drafts of the extended dialog, by request. Kept above the dialog so a re-render does not lose typed text.
pub type Drafts = RwSignal<HashMap<QuestionId, Draft>>;

fn edit(drafts: Drafts, id: &QuestionId, change: impl FnOnce(&mut Draft)) {
    drafts.update(|all| change(all.entry(id.clone()).or_default()));
}

/// One request of the extended dialog. Prompt, labels and outcome are text nodes.
fn request_row(row: RequestView, session: SessionId, ctx: Ctx, drafts: Drafts) -> impl IntoView {
    let outcome = row.outcome.as_ref().map(|resolution| match resolution {
        QuestionResolution::Answered { answers } => format!("Answered: {}", answers.join(", ")),
        QuestionResolution::Declined => "Declined".to_owned(),
        QuestionResolution::Cancelled => "Dismissed".to_owned(),
    });
    let prompt = row.prompt;
    if let Some(text) = outcome {
        return view! { <div class="ask-request"><p class="question-prompt">{prompt}</p><p class="muted">{text}</p></div> }
            .into_any();
    }
    let (id, kind, multi, sending) = (row.id, row.kind, row.multi, row.sending);
    let buttons = row
        .options
        .into_iter()
        .map(|(opt_id, label)| {
            let (pick_id, state_id, req) = (opt_id.clone(), opt_id, id.clone());
            let req_state = id.clone();
            view! {
                <li><button type="button" class="question-choice"
                    aria-pressed=move || drafts.with(|d| d.get(&req_state).is_some_and(|x| x.selected.contains(&state_id))).to_string()
                    on:click=move |_| edit(drafts, &req, |d| pick(d, &pick_id, multi))>{label}</button></li>
            }
        })
        .collect_view();
    let (text_id, input_id) = (id.clone(), id.clone());
    let (submit_id, decline_id, submit_session, decline_session) = (id.clone(), id, session.clone(), session);
    let error = RwSignal::new(None::<String>);
    let submit = move |_| {
        let draft = drafts.with_untracked(|d| d.get(&submit_id).cloned().unwrap_or_default());
        match build_request_answer(&kind, &draft) {
            Ok(answer) => {
                error.set(None);
                crate::orch_ui::submit(ctx, &submit_session, submit_id.clone(), answer);
            }
            Err(message) => error.set(Some(message)),
        }
    };
    view! {
        <div class="ask-request">
            <p class="question-prompt">{prompt}</p>
            <ul class="question-options">{buttons}</ul>
            <textarea class="question-text" aria-label="Your answer"
                prop:value=move || drafts.with(|d| d.get(&text_id).map_or_else(String::new, |x| x.text.clone()))
                on:input=move |ev| edit(drafts, &input_id, |d| d.text = event_target_value(&ev))></textarea>
            {move || error.get().map(|text| view! { <p class="question-error" role="alert">{text}</p> })}
            <div class="question-actions">
                <button type="button" class="question-submit" disabled=sending on:click=submit>"Submit"</button>
                <button type="button" class="question-decline" disabled=sending
                    on:click=move |_| crate::orch_ui::submit(ctx, &decline_session, decline_id.clone(), QuestionResolution::Declined)>"Decline"</button>
            </div>
        </div>
    }
    .into_any()
}

/// The extended dialog: 1 to 4 requests with up to 6 options each plus free text. Dismiss sends the dismissal for
/// every open request and changes nothing locally: the dialog closes when the server's `QuestionResolved` arrives.
#[must_use]
pub fn ask_dialog(dialog: DialogView, ctx: Ctx, drafts: Drafts) -> impl IntoView {
    let session = dialog.session;
    let dismiss_session = session.clone();
    let rows =
        dialog.requests.into_iter().map(|row| request_row(row, session.clone(), ctx, drafts)).collect_view();
    let dismiss = move |_| crate::orch_ui::dismiss(ctx, &dismiss_session);
    view! {
        <section class="question question-dialog ask-dialog" role="dialog" aria-label="Questions from the agent">
            {rows}
            <div class="question-actions">
                <button type="button" class="question-dismiss" on:click=dismiss>"Dismiss"</button>
            </div>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::{QuestionId, QuestionOption};

    fn request(kind: QuestionKind, resolution: Option<QuestionResolution>) -> QuestionRequest {
        QuestionRequest { id: QuestionId::new("q1"), message: "Which file?".into(), kind, resolution }
    }

    #[test]
    fn waiting_choice_question_lists_options() {
        let kind = QuestionKind::Choice {
            options: vec![QuestionOption { id: "a".into(), name: "a.rs".into() }],
            multi: true,
        };
        let view_model = question_view(&request(kind, None));
        assert_eq!(view_model.options, vec![("a".to_owned(), "a.rs".to_owned())]);
        assert!(view_model.multi);
        assert_eq!(view_model.outcome, None);
    }

    #[test]
    fn answered_question_shows_the_answers() {
        let resolution = QuestionResolution::Answered { answers: vec!["a".into(), "b".into()] };
        let view_model = question_view(&request(QuestionKind::Text, Some(resolution)));
        assert_eq!(view_model.options.len(), 0);
        assert_eq!(view_model.outcome.as_deref(), Some("Answered: a, b"));
    }

    #[test]
    fn declined_and_cancelled_are_labelled() {
        let declined = question_view(&request(QuestionKind::Text, Some(QuestionResolution::Declined)));
        let cancelled = question_view(&request(QuestionKind::Text, Some(QuestionResolution::Cancelled)));
        assert_eq!(declined.outcome.as_deref(), Some("Declined"));
        assert_eq!(cancelled.outcome.as_deref(), Some("Cancelled"));
    }

    fn choice(multi: bool) -> QuestionKind {
        QuestionKind::Choice {
            options: vec![
                QuestionOption { id: "a".into(), name: "a.rs".into() },
                QuestionOption { id: "b".into(), name: "b.rs".into() },
            ],
            multi,
        }
    }

    #[test]
    fn single_choice_keeps_only_the_latest_pick() {
        let mut draft = Draft::default();
        pick(&mut draft, "a", false);
        pick(&mut draft, "b", false);
        assert_eq!(draft.selected, vec!["b".to_owned()]);
    }

    #[test]
    fn multi_choice_toggles_each_pick() {
        let mut draft = Draft::default();
        pick(&mut draft, "a", true);
        pick(&mut draft, "b", true);
        pick(&mut draft, "a", true);
        assert_eq!(draft.selected, vec!["b".to_owned()]);
    }

    #[test]
    fn text_answer_is_trimmed_and_empty_text_is_refused() {
        let blank = Draft { text: "   ".into(), ..Draft::default() };
        assert!(build_answer(&QuestionKind::Text, &blank).is_err());
        let typed = Draft { text: "  yes ".into(), ..Draft::default() };
        assert_eq!(
            build_answer(&QuestionKind::Text, &typed),
            Ok(QuestionResolution::Answered { answers: vec!["yes".into()] })
        );
    }

    #[test]
    fn choice_answer_needs_a_pick_and_single_choice_allows_one() {
        let none = Draft::default();
        assert!(build_answer(&choice(false), &none).is_err());
        let two = Draft { selected: vec!["a".into(), "b".into()], ..Draft::default() };
        assert!(build_answer(&choice(false), &two).is_err());
        assert_eq!(
            build_answer(&choice(true), &two),
            Ok(QuestionResolution::Answered { answers: vec!["a".into(), "b".into()] })
        );
    }

    #[test]
    fn request_answer_takes_picks_text_or_both() {
        let none = Draft::default();
        assert!(build_request_answer(&choice(false), &none).is_err());
        let text = Draft { text: " other ".into(), ..Draft::default() };
        assert_eq!(
            build_request_answer(&choice(false), &text),
            Ok(QuestionResolution::Answered { answers: vec!["other".into()] })
        );
        let both = Draft { selected: vec!["a".into()], text: "why".into() };
        assert_eq!(
            build_request_answer(&choice(false), &both),
            Ok(QuestionResolution::Answered { answers: vec!["a".into(), "why".into()] })
        );
    }
}
