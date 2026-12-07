//! Toolbar of the browser pane (P4 PB11): takeover, share, annotate and the tab strip. The components only render and call
//! back; tab ids are shown as text nodes.

use leptos::prelude::*;

use crate::app::Ctx;

/// The toolbar. Takeover and share call back into the pane; the annotate toggle is a signal the pane reads.
#[component]
pub fn Toolbar(
    ctx: Ctx,
    on_takeover: Callback<()>,
    on_share: Callback<()>,
    annotate: RwSignal<bool>,
) -> impl IntoView {
    let takeover_on = move || ctx.state.with(|s| s.browser.takeover_on());
    let tabs = move || ctx.state.with(|s| (s.browser.tabs.clone(), s.browser.active.clone()));
    view! {
        <div class="browser-toolbar">
            <button
                type="button"
                class="btn browser-takeover"
                aria-pressed=move || takeover_on().to_string()
                on:click=move |_| on_takeover.run(())
            >
                {move || if takeover_on() { "Hand back to the agent" } else { "Take over" }}
            </button>
            <button type="button" class="btn browser-share" on:click=move |_| on_share.run(())>
                "Share page with the agent"
            </button>
            <button
                type="button"
                class="btn browser-annotate"
                aria-pressed=move || annotate.get().to_string()
                on:click=move |_| annotate.update(|v| *v = !*v)
            >
                "Annotate"
            </button>
            <nav class="browser-tabs" aria-label="Browser tabs">
                {move || {
                    let (list, current) = tabs();
                    list.into_iter()
                        .map(|tab| {
                            let is_active = current.as_ref() == Some(&tab);
                            let label = tab.as_str().to_owned();
                            let id = tab.clone();
                            view! {
                                <button
                                    type="button"
                                    class="btn browser-tab"
                                    aria-current=if is_active { "page" } else { "false" }
                                    on:click=move |_| ctx.state.update(|s| s.browser.select(id.clone()))
                                >
                                    {label}
                                </button>
                            }
                        })
                        .collect_view()
                }}
            </nav>
        </div>
    }
}
