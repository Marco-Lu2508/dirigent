//! Jobs and sandbox sections of the agents page (Dir8): the install jobs (`jobs/list`, `jobs/cancel`) and the
//! sandbox endpoint (`sandbox/status`, `sandbox/check`, `sandbox/stop`). Labels and the honest failure wording
//! are pure in `hub_logic` and tested natively; this file only wires signals to `api`. A server without a sandbox
//! answers `Unsupported`; that error is shown, not hidden.

use dirigent_protocol::api::SandboxStatus;
use dirigent_types::JobView;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::api;
use super::hub_logic::{cancellable, job_line, sandbox_headline, sandbox_lines};
use super::view::refetch;
use crate::app::Ctx;

/// The install jobs section: every running and recent job with a cancel button while it can still be cancelled.
#[component]
pub fn JobsSection(ctx: Ctx) -> impl IntoView {
    let jobs = RwSignal::new(Vec::<JobView>::new());
    let loading = RwSignal::new(true);
    let load_error = RwSignal::new(None::<String>);
    let status = RwSignal::new(String::new());
    let cancelling = RwSignal::new(None::<String>);

    let load = move || {
        let csrf = ctx.csrf.get_untracked();
        loading.set(true);
        load_error.set(None);
        spawn_local(async move {
            match api::jobs_list(&csrf).await {
                Ok(response) => jobs.set(response.jobs),
                Err(err) => load_error.set(Some(err.message)),
            }
            loading.set(false);
        });
    };
    load();

    let cancel = move |job_id: String| {
        cancelling.set(Some(job_id.clone()));
        status.set(String::new());
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match api::job_cancel(&csrf, &job_id).await {
                Ok(_) => {
                    status.set("Job cancelled.".to_owned());
                    load();
                    refetch(ctx);
                }
                Err(err) => status.set(format!("Could not cancel the job: {}", err.message)),
            }
            cancelling.set(None);
        });
    };

    view! {
        <section class="agents-hub-section jobs" aria-labelledby="jobs-title">
            <div class="jobs-head">
                <h3 id="jobs-title">"Install jobs"</h3>
                <button type="button" on:click=move |_| load()>"Reload jobs"</button>
            </div>
            <Show when=move || loading.get()>
                <p role="status">"Loading jobs…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Could not load jobs: {}", load_error.get().unwrap_or_default())}
                </p>
            </Show>
            <Show when=move || !loading.get() && load_error.get().is_none() && jobs.get().is_empty()>
                <p class="muted">"No install jobs yet."</p>
            </Show>
            <ul class="jobs-list">
                {move || {
                    jobs.get().into_iter().map(|job| {
                        let line = job_line(&job);
                        let job_id = job.job_id.clone();
                        let agent_label = job.agent_id.as_str().to_owned();
                        let can_cancel = cancellable(&job);
                        view! {
                            <li class="job-row">
                                <span class="job-agent">{agent_label}</span>
                                <span class="job-line muted">{line}</span>
                                <button
                                    type="button"
                                    hidden=!can_cancel
                                    disabled=move || cancelling.get().is_some()
                                    on:click=move |_| cancel(job_id.clone())
                                >
                                    "Cancel job"
                                </button>
                            </li>
                        }
                    }).collect_view()
                }}
            </ul>
            <p role="status">{move || status.get()}</p>
        </section>
    }
}

/// The sandbox section: endpoint state, the mount round-trip check and the live containers with stop buttons.
#[component]
pub fn SandboxSection(ctx: Ctx) -> impl IntoView {
    let state = RwSignal::new(Option::<SandboxStatus>::None);
    let loading = RwSignal::new(true);
    let load_error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);
    let note = RwSignal::new(String::new());

    let fetch_status = move |check: bool| {
        busy.set(true);
        note.set(String::new());
        load_error.set(None);
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let result =
                if check { api::sandbox_check(&csrf).await } else { api::sandbox_status(&csrf).await };
            match result {
                Ok(status) => {
                    state.set(Some(status));
                    loading.set(false);
                }
                Err(err) => {
                    load_error.set(Some(err.message));
                    loading.set(false);
                }
            }
            busy.set(false);
        });
    };
    // Initial load on mount.
    fetch_status(false);

    let stop = move |workspace: String| {
        busy.set(true);
        note.set(String::new());
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match api::sandbox_stop(&csrf, &workspace).await {
                Ok(_) => {
                    note.set(format!("Stopped the container for {workspace}."));
                    fetch_status(false);
                }
                Err(err) => {
                    note.set(format!("Could not stop the container: {}", err.message));
                    busy.set(false);
                }
            }
        });
    };

    view! {
        <section class="agents-hub-section sandbox" aria-labelledby="sandbox-title">
            <div class="sandbox-head">
                <h3 id="sandbox-title">"Sandbox"</h3>
                <button type="button" disabled=move || busy.get() on:click=move |_| fetch_status(false)>
                    "Reload sandbox status"
                </button>
                <button type="button" disabled=move || busy.get() on:click=move |_| fetch_status(true)>
                    "Run sandbox check"
                </button>
            </div>
            <Show when=move || loading.get()>
                <p role="status">"Loading sandbox status…"</p>
            </Show>
            <Show when=move || load_error.get().is_some()>
                <p role="alert" class="assistants-error">
                    {move || format!("Sandbox unavailable: {}", load_error.get().unwrap_or_default())}
                </p>
            </Show>
            {move || {
                state.get().map(|status| {
                    let headline = sandbox_headline(&status);
                    let lines = sandbox_lines(&status);
                    let containers = status.containers.clone();
                    let no_containers = containers.is_empty();
                    view! {
                        <div class="sandbox-body">
                            <p role="status" class="sandbox-headline">{headline}</p>
                            <ul class="sandbox-lines">
                                {lines.into_iter().map(|line| view! { <li>{line}</li> }).collect_view()}
                            </ul>
                            <Show when=move || no_containers>
                                <p class="muted">"No sandbox containers running."</p>
                            </Show>
                            <ul class="sandbox-containers">
                                {containers.into_iter().map(|container| {
                                    let detail = format!(
                                        "{} sessions · idle {} s",
                                        container.sessions, container.idle_secs
                                    );
                                    let workspace = container.workspace.clone();
                                    view! {
                                        <li class="sandbox-container">
                                            <span class="sandbox-container-name">{container.name.clone()}</span>
                                            <span class="sandbox-workspace muted">{container.workspace.clone()}</span>
                                            <span class="sandbox-detail muted">{detail}</span>
                                            <button
                                                type="button"
                                                disabled=move || busy.get()
                                                on:click=move |_| stop(workspace.clone())
                                            >
                                                "Stop container"
                                            </button>
                                        </li>
                                    }
                                }).collect_view()}
                            </ul>
                        </div>
                    }
                })
            }}
            <p role="status">{move || note.get()}</p>
        </section>
    }
}
