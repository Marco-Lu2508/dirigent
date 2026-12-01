//! The factory panel: the agent's factory runs, fetched on demand for the open session.

use dirigent_protocol::api::FactoryRequest;
use dirigent_protocol::routes;
use dirigent_types::FactoryOverview;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::app::Ctx;
use crate::panels::call;

/// What the factory panel shows, computed without the DOM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FactoryView {
    /// "3 specs, 2 runs".
    pub summary: String,
    /// One "name: status" line per run, in the agent's order.
    pub runs: Vec<(String, String)>,
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The view model of a factory overview.
#[must_use]
pub fn factory_view(overview: &FactoryOverview) -> FactoryView {
    FactoryView {
        summary: format!(
            "{}, {}",
            plural(overview.spec_count as usize, "spec", "specs"),
            plural(overview.runs.len(), "run", "runs")
        ),
        runs: overview.runs.iter().map(|run| (run.name.clone(), run.status.clone())).collect(),
    }
}

/// The request for the open session: its agent and live handle. `None` when the session has no handle yet.
fn request(ctx: Ctx) -> Option<FactoryRequest> {
    ctx.state.with_untracked(|s| {
        let info = s.sessions.iter().find(|info| Some(&info.id) == s.open.as_ref())?;
        Some(FactoryRequest { agent_id: info.agent_id.clone(), handle: info.agent_session_id.clone()? })
    })
}

fn refresh(ctx: Ctx, overview: RwSignal<Option<FactoryOverview>>) {
    let Some(body) = request(ctx) else {
        overview.set(None);
        return;
    };
    spawn_local(async move {
        if let Some(found) = call::<_, FactoryOverview>(ctx, routes::ADMIN_FACTORY, &body).await {
            overview.set(Some(found));
        }
    });
}

/// Factory overview of the open session's agent.
#[component]
pub fn FactoryPanel(ctx: Ctx) -> impl IntoView {
    let overview: RwSignal<Option<FactoryOverview>> = RwSignal::new(None);
    Effect::new(move |_| {
        // Reload when another session is opened.
        let _ = ctx.state.with(|s| s.open.clone());
        refresh(ctx, overview);
    });
    let view_model = move || overview.get().map(|o| factory_view(&o));
    view! {
        <section class="prime-panel factory" aria-label="Factory">
            <h3>"Factory"</h3>
            {move || (view_model().is_none()).then(|| view! { <p class="muted empty">"No factory overview."</p> }.into_any())}
            {move || view_model().map(|v| view! {
                <p>{v.summary.clone()}</p>
                <ul aria-label="Factory runs">
                    {v.runs.into_iter().map(|(name, status)| view! { <li>{format!("{name}: {status}")}</li> }).collect_view()}
                </ul>
            })}
            <button type="button" on:click=move |_| refresh(ctx, overview)>"Refresh factory"</button>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use dirigent_types::FactoryRun;

    use super::*;

    #[test]
    fn summary_counts_specs_and_runs_with_plurals() {
        let run = |n: &str| FactoryRun { id: n.into(), name: n.into(), status: "running".into() };
        let view = factory_view(&FactoryOverview { runs: vec![run("a"), run("b")], spec_count: 1 });
        assert_eq!(view.summary, "1 spec, 2 runs");
        assert_eq!(view.runs[0], ("a".into(), "running".into()));
        assert_eq!(factory_view(&FactoryOverview::default()).summary, "0 specs, 0 runs");
        let one = factory_view(&FactoryOverview { runs: vec![run("a")], spec_count: 3 });
        assert_eq!(one.summary, "3 specs, 1 run");
    }
}
