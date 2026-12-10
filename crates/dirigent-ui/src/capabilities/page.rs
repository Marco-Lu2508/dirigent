//! The capabilities page (P4 PB16, extended Dir8): an agent picker, a refresh button and the table of the chosen
//! agent, followed by the MCP servers and skill packs sections. The listing requests go through
//! `GET capabilities/{agent}` and `POST capabilities/{agent}/refresh`; the agent id comes from the agent list
//! the page already holds, never typed as a path. DOM code only compiles for wasm32; it was not executed here.

use dirigent_protocol::api::CapabilitiesResponse;
use dirigent_protocol::{CSRF_HEADER, routes};
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::mcp_section::McpSection;
use super::model::{ErrorBody, View, error_view, view_of};
use super::skills_section::SkillsSection;
use super::table::CapabilityTable;
use crate::app::Ctx;

/// Loads (or, with `refresh`, re-probes) the listing of `agent` into `out`. Failures become an error view.
fn fetch(agent: String, refresh: bool, csrf: String, out: RwSignal<Option<View>>) {
    spawn_local(async move {
        let next = if refresh {
            let url = routes::CAPABILITIES_REFRESH.replace("{agent}", &agent);
            let request = gloo_net::http::Request::post(&url).header(CSRF_HEADER, &csrf);
            send_listing(request).await
        } else {
            let url = routes::CAPABILITIES_LIST.replace("{agent}", &agent);
            send_listing(gloo_net::http::Request::get(&url)).await
        };
        out.set(Some(next));
    });
}

/// Sends one listing request and decodes its answer into a view.
async fn send_listing(request: gloo_net::http::RequestBuilder) -> View {
    let response = request.credentials(web_sys::RequestCredentials::Include).send().await;
    match response {
        Ok(reply) if reply.ok() => match reply.json::<CapabilitiesResponse>().await {
            Ok(body) => view_of(&body.inventory),
            Err(_) => error_view(&ErrorBody {
                code: "decode".to_owned(),
                message: "the response was not understood".to_owned(),
                stderr: None,
            }),
        },
        Ok(reply) => match reply.json::<ErrorBody>().await {
            Ok(body) => error_view(&body),
            Err(_) => error_view(&ErrorBody {
                code: "http".to_owned(),
                message: "the request failed".to_owned(),
                stderr: None,
            }),
        },
        Err(_) => error_view(&ErrorBody {
            code: "network".to_owned(),
            message: "the server did not answer".to_owned(),
            stderr: None,
        }),
    }
}

/// The capabilities page. Shows nothing until an agent is picked.
#[component]
pub fn CapabilitiesPanel(ctx: Ctx) -> impl IntoView {
    let agents =
        move || ctx.state.with(|s| s.agents.iter().map(|a| a.id.as_str().to_owned()).collect::<Vec<_>>());
    let selected = RwSignal::new(String::new());
    let listing: RwSignal<Option<View>> = RwSignal::new(None);
    view! {
        <section class="capabilities" aria-labelledby="capabilities-title">
            <h2 id="capabilities-title">"Capabilities"</h2>
            <label>
                "Agent "
                <select on:change=move |ev| {
                    let agent = event_target_value(&ev);
                    selected.set(agent.clone());
                    if !agent.is_empty() {
                        fetch(agent, false, ctx.csrf.get_untracked(), listing);
                    }
                }>
                    <option value="">"Choose an agent"</option>
                    {move || agents().into_iter().map(|id| {
                        let label = id.clone();
                        view! { <option value=id>{label}</option> }
                    }).collect_view()}
                </select>
            </label>
            <button type="button" disabled=move || selected.get().is_empty() on:click=move |_| {
                let agent = selected.get_untracked();
                if !agent.is_empty() {
                    fetch(agent, true, ctx.csrf.get_untracked(), listing);
                }
            }>
                "Refresh"
            </button>
            {move || listing.get().map(|view| view! { <CapabilityTable view=view /> })}
            <McpSection ctx=ctx />
            <SkillsSection ctx=ctx />
        </section>
    }
}
