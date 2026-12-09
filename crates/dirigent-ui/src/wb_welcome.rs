//! Codeg-style welcome stage when no conversation is open: hero headline, category tabs,
//! starter cards, workflow skill chips, compact agent bar and rotating workspace tips.

use leptos::prelude::*;
use wasm_bindgen::JsCast;

use crate::app::Ctx;
use crate::state::Panel;
use crate::wb_icons as ico;
use crate::wb_state::{
    WELCOME_TIPS, WelcomeCategory, WorkbenchState, agent_monogram, quick_cards, resolved_draft_agent,
    skill_chips,
};

fn focus_prompt() {
    if let Some(el) =
        document().get_element_by_id("prompt").and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
    {
        let _ = el.focus();
    }
}

fn card_icon(cat: WelcomeCategory) -> &'static str {
    match cat {
        WelcomeCategory::Code => ico::SPARK,
        WelcomeCategory::Workspace => ico::GIT_BRANCH,
        WelcomeCategory::Research => ico::DETAILS,
    }
}

/// Welcome screen shown in the transcript area whenever no session is selected (`s.open.is_none()`).
#[component]
pub fn WelcomeStage(ctx: Ctx) -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let cat = move || wb.with(|w| w.welcome_cat);

    let cat_btn = move |c: WelcomeCategory, label: &'static str| {
        view! {
            <button
                type="button"
                class="wb-cat-pill"
                aria-pressed=move || (cat() == c).to_string()
                on:click=move |_| wb.update(|w| w.welcome_cat = c)
            >
                {label}
            </button>
        }
    };

    view! {
        <div class="wb-welcome">
            <div class="wb-welcome-inner">
                <h1 class="wb-welcome-title">
                    "What would you like to do "
                    <span class="wb-welcome-accent">"today?"</span>
                </h1>

                <div class="wb-cat-tabs" role="group" aria-label="Quick start categories">
                    {cat_btn(WelcomeCategory::Code, "Code Development")}
                    {cat_btn(WelcomeCategory::Workspace, "Workspace & Git")}
                    {cat_btn(WelcomeCategory::Research, "Research & Docs")}
                </div>

                <div class="wb-quick-grid">
                    {move || {
                        let icon_svg = card_icon(cat());
                        quick_cards(cat())
                            .iter()
                            .map(|card| {
                                let prompt = card.prompt;
                                view! {
                                    <button
                                        type="button"
                                        class="wb-quick-card"
                                        on:click=move |_| {
                                            ctx.state.update(|s| s.prefill = Some(prompt.to_owned()));
                                            focus_prompt();
                                        }
                                    >
                                        <span class="wb-quick-ico">{ico::icon(icon_svg, 15)}</span>
                                        <span class="wb-quick-title">{card.title}</span>
                                        <span class="wb-quick-sub">{card.subtitle}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                </div>

                <div class="wb-skill-chips" role="group" aria-label="Workflow templates">
                    {move || {
                        skill_chips(cat())
                            .iter()
                            .map(|chip| {
                                let prompt = chip.prompt;
                                view! {
                                    <button
                                        type="button"
                                        class="wb-skill-chip"
                                        on:click=move |_| {
                                            ctx.state.update(|s| s.prefill = Some(prompt.to_owned()));
                                            focus_prompt();
                                        }
                                    >
                                        {ico::icon(ico::ZAP, 12)}
                                        <span>{chip.label}</span>
                                    </button>
                                }
                            })
                            .collect_view()
                    }}
                </div>

                <WelcomeAgentBar ctx=ctx wb=wb />
            </div>
        </div>
    }
}

#[component]
fn WelcomeAgentBar(ctx: Ctx, wb: RwSignal<WorkbenchState>) -> impl IntoView {
    let more_open = RwSignal::new(false);
    let agents =
        move || ctx.state.with(|s| s.agents.iter().filter(|a| a.available).cloned().collect::<Vec<_>>());
    let top_agents = move || agents().into_iter().take(7).collect::<Vec<_>>();
    let extra_agents = move || agents().into_iter().skip(7).collect::<Vec<_>>();
    let selected_agent = move || wb.with(|w| ctx.state.with(|s| resolved_draft_agent(w, s)));

    view! {
        <div class="wb-agent-bar" role="group" aria-label="Choose agent for new conversation">
            <For
                each=top_agents
                key=|a| a.id.clone()
                children=move |agent| {
                    let id = agent.id.clone();
                    let id_click = agent.id.clone();
                    let id_active = agent.id.clone();
                    let mono = agent_monogram(&agent.name);
                    let name_tip = agent.name.clone();
                    let name_aria = agent.name.clone();
                    let name_show = agent.name.clone();
                    let is_sel = move || selected_agent().is_some_and(|sel| sel.id == id);
                    view! {
                        <button
                            type="button"
                            class="wb-agent-pill"
                            title=name_tip
                            aria-label=name_aria
                            aria-pressed=move || is_sel().to_string()
                            on:click=move |_| {
                                wb.update(|w| w.draft_agent = Some(id_click.clone()));
                                focus_prompt();
                            }
                        >
                            <span class="wb-agent-mono" aria-hidden="true">{mono}</span>
                            <Show when=move || selected_agent().is_some_and(|sel| sel.id == id_active)>
                                <span class="wb-agent-name">{name_show.clone()}</span>
                            </Show>
                        </button>
                    }
                }
            />
            <Show when=move || { agents().len() > 7 }>
                <div class="wb-more-agents">
                    <button
                        type="button"
                        class="wb-agent-pill wb-agent-more-btn"
                        title="More agents"
                        aria-expanded=move || more_open.get().to_string()
                        on:click=move |_| more_open.update(|v| *v = !*v)
                    >
                        {move || format!("+{}", agents().len().saturating_sub(7))}
                    </button>
                    <Show when=move || more_open.get()>
                        <div class="wb-agent-popover" role="menu">
                            <For
                                each=extra_agents
                                key=|a| a.id.clone()
                                children=move |agent| {
                                    let id = agent.id.clone();
                                    view! {
                                        <button
                                            type="button"
                                            role="menuitem"
                                            on:click=move |_| {
                                                wb.update(|w| w.draft_agent = Some(id.clone()));
                                                more_open.set(false);
                                                focus_prompt();
                                            }
                                        >
                                            {agent.name}
                                        </button>
                                    }
                                }
                            />
                            <button
                                type="button"
                                role="menuitem"
                                on:click=move |_| {
                                    more_open.set(false);
                                    ctx.state.update(|s| s.panel = Panel::Agents);
                                }
                            >
                                "Manage all agents…"
                            </button>
                        </div>
                    </Show>
                </div>
            </Show>
        </div>
    }
}

/// Compact rotating tip pill rendered beneath the welcome composer.
#[component]
pub fn WelcomeTipBar() -> impl IntoView {
    let wb = expect_context::<RwSignal<WorkbenchState>>();
    let tip = move || {
        let idx = wb.with(|w| w.welcome_tip_idx) % WELCOME_TIPS.len();
        WELCOME_TIPS[idx]
    };
    view! {
        <button
            type="button"
            class="wb-tip-pill"
            title="Click for next tip"
            on:click=move |_| wb.update(|w| w.welcome_tip_idx = (w.welcome_tip_idx + 1) % WELCOME_TIPS.len())
        >
            {ico::icon(ico::LIGHTBULB, 13)}
            <span>{tip}</span>
        </button>
    }
}
