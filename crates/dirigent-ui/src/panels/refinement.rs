//! The refinement panel: the last refinement run (status, summary, applied edits) and a button to start one.

use dirigent_types::{ExtensionCommand, RefinementInfo, RefinementStatus};
use leptos::prelude::*;

use crate::app::Ctx;
use crate::panels::{send_extension, with_detail};

/// What the refinement panel shows, computed without the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefinementView {
    /// Status in words.
    pub status: &'static str,
    /// The agent's summary of the run.
    pub summary: Option<String>,
    /// The edits it applied.
    pub edits: Vec<String>,
    /// Why it failed.
    pub error: Option<String>,
    /// A run is in progress, so starting another is not offered.
    pub running: bool,
}

/// The view model of a refinement report.
#[must_use]
pub fn refinement_view(info: &RefinementInfo) -> RefinementView {
    let (status, running) = match info.status {
        RefinementStatus::Running => ("running", true),
        RefinementStatus::Complete => ("complete", false),
        RefinementStatus::Failed => ("failed", false),
        RefinementStatus::Other => ("unknown", false),
    };
    RefinementView {
        status,
        summary: info.summary.clone().filter(|s| !s.is_empty()),
        edits: info.applied_edits.clone(),
        error: info.error.clone().filter(|e| !e.is_empty()),
        running,
    }
}

/// The instructions to send with a refine request, or `None` for the agent's defaults.
#[must_use]
pub fn refine_instructions(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Refinement of the open session.
#[component]
pub fn RefinementPanel(ctx: Ctx) -> impl IntoView {
    let info = move || with_detail(ctx, |d| d.refinement.as_ref().map(refinement_view)).flatten();
    let instructions = RwSignal::new(String::new());
    let running = move || info().is_some_and(|v| v.running);
    let start = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let text = refine_instructions(&instructions.get_untracked());
        send_extension(ctx, ExtensionCommand::Refine { instructions: text });
        instructions.set(String::new());
    };
    let report = move || {
        info().map(|v| {
            let edits = v.edits.into_iter().map(|edit| view! { <li>{edit}</li> }).collect_view();
            view! {
                <p>{format!("Status: {}", v.status)}</p>
                {v.summary.map(|s| view! { <p>{s}</p> })}
                <ul class="refinement-edits" aria-label="Applied edits">{edits}</ul>
                {v.error.map(|e| view! { <p class="field-error" role="alert">{e}</p> })}
            }
        })
    };
    view! {
        <section class="prime-panel refinement" aria-label="Refinement">
            <h3>"Refinement"</h3>
            {move || (info().is_none()).then(|| view! { <p class="muted empty">"No refinement run yet."</p> }.into_any())}
            {report}
            <form on:submit=start>
                <label for="refine-instructions">"Instructions (optional)"</label>
                <input id="refine-instructions" type="text" autocomplete="off"
                    prop:value=move || instructions.get() on:input=move |ev| instructions.set(event_target_value(&ev)) />
                <button type="submit" disabled=running>"Refine"</button>
            </form>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(status: RefinementStatus) -> RefinementInfo {
        RefinementInfo {
            status,
            summary: Some(String::new()),
            applied_edits: vec!["a.md".into()],
            error: None,
        }
    }

    #[test]
    fn only_a_running_refinement_blocks_a_new_one() {
        assert!(refinement_view(&info(RefinementStatus::Running)).running);
        assert!(!refinement_view(&info(RefinementStatus::Complete)).running);
        assert!(!refinement_view(&info(RefinementStatus::Failed)).running);
    }

    #[test]
    fn blank_summary_is_dropped_and_edits_are_kept() {
        let view = refinement_view(&info(RefinementStatus::Complete));
        assert_eq!(view.summary, None);
        assert_eq!(view.edits, ["a.md"]);
        assert_eq!(view.status, "complete");
    }

    #[test]
    fn blank_instructions_mean_defaults() {
        assert_eq!(refine_instructions("  "), None);
        assert_eq!(refine_instructions(" tighten "), Some("tighten".into()));
    }
}
