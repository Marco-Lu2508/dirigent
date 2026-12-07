//! Usage view components (P4 PI25): the heatmap grid, the trend line, the cache hit rate and the breakdown tables. Every
//! value comes from the pure modules; server text (model and agent names) is rendered as text nodes only.

use dirigent_types::UsageGroup;
use leptos::prelude::*;

use super::breakdown::{self, LIST_PRICE_LABEL, NOT_PRICED, SortBy};
use super::heatmap;
use super::trend;
use super::{GROUPS, load, load_breakdown};
use crate::app::Ctx;

/// Milliseconds in a day, for the day number of the current time.
const DAY_MS: i64 = 86_400_000;

/// Today as days since 1970-01-01, from the browser clock.
#[allow(clippy::cast_possible_truncation)] // Date::now is whole milliseconds well inside i64.
fn today_days() -> i64 {
    web_sys::js_sys::Date::now() as i64 / DAY_MS
}

/// Heading of a breakdown group.
const fn group_title(group: UsageGroup) -> &'static str {
    match group {
        UsageGroup::Project => "By project",
        UsageGroup::Agent => "By agent",
        UsageGroup::Model => "By model",
        UsageGroup::Session => "By session",
    }
}

/// The usage pane: loads the summary, the heatmap and the breakdowns when mounted.
#[component]
pub fn UsagePane(ctx: Ctx) -> impl IntoView {
    let today = today_days();
    load(ctx, today);
    for group in GROUPS {
        load_breakdown(ctx, today, group);
    }
    view! {
        <section class="usage" aria-labelledby="usage-title">
            <h3 id="usage-title">"Usage"</h3>
            {move || ctx.state.with(|s| s.usage.notice).map(|text| view! { <p role="alert">{text}</p> })}
            <UsageTotals ctx=ctx />
            <Heatmap ctx=ctx />
            <Trend ctx=ctx />
            {GROUPS.iter().map(|group| view! { <BreakdownTable ctx=ctx group=*group /> }).collect_view()}
        </section>
    }
}

/// Totals, cache hit rate and the list-price label, shown once for the view.
#[component]
fn UsageTotals(ctx: Ctx) -> impl IntoView {
    move || {
        let summary = ctx.state.with(|s| s.usage.summary.clone());
        match summary {
            None => view! { <p>"Loading usage."</p> }.into_any(),
            Some(summary) => {
                let cache = breakdown::cost_text(summary.totals.cost_micros);
                let hit = super::trend::cache_hit_percent(summary.totals.cache_read, summary.totals.input);
                let hit_text = hit.map_or_else(|| "no input yet".to_owned(), |p| format!("{p}%"));
                let unpriced = summary.unpriced_models.clone();
                view! {
                    <div class="usage-totals">
                        <p>{format!("Total cost: {cache}")} <span class="usage-note">{LIST_PRICE_LABEL}</span></p>
                        <p>{format!("Cache hit rate: {hit_text}")}</p>
                        <p>{format!("Price list as of {}", summary.price_list_as_of)}</p>
                        {(!unpriced.is_empty()).then(|| view! {
                            <ul>
                                {unpriced.into_iter().map(|model| view! {
                                    <li>{format!("{model}: {NOT_PRICED}")}</li>
                                }).collect_view()}
                            </ul>
                        })}
                    </div>
                }
                .into_any()
            }
        }
    }
}

/// The heatmap grid. Each cell is a focusable element with a text alternative; colour is not the only signal.
#[component]
fn Heatmap(ctx: Ctx) -> impl IntoView {
    move || {
        let cells = ctx.state.with(|s| s.usage.heatmap.clone());
        if cells.is_empty() {
            return view! { <p>"No usage in this range."</p> }.into_any();
        }
        // The grid covers the requested range, not the days the server sent usage for.
        let Some(query) = super::range_query(today_days(), None) else {
            return view! { <p role="alert">"Usage could not be shown."</p> }.into_any();
        };
        let range = heatmap::cells(&query.from_day, &query.to_day, &cells);
        match range {
            Err(_) => view! { <p role="alert">"Usage could not be shown."</p> }.into_any(),
            Ok(cells) => view! {
                <div class="usage-heatmap" role="group" aria-label="Tokens per day">
                    {cells.iter().map(|cell| {
                        let label = heatmap::alt_text(cell);
                        let aria = label.clone();
                        let level = format!("usage-level-{}", cell.level);
                        view! { <span class=format!("usage-cell {level}") role="img" aria-label=aria>
                            <span class="visually-hidden">{label}</span>
                        </span> }
                    }).collect_view()}
                </div>
            }
            .into_any(),
        }
    }
}

/// Trend line of the daily tokens, drawn as an SVG polyline of integer coordinates, with a text summary.
#[component]
fn Trend(ctx: Ctx) -> impl IntoView {
    move || {
        let heat = ctx.state.with(|s| s.usage.heatmap.clone());
        if heat.is_empty() {
            return view! { <p>"No trend in this range."</p> }.into_any();
        }
        let points = trend::plot(
            &trend::series(
                &heat
                    .iter()
                    .map(|c| heatmap::Cell { day: c.day.clone(), tokens: c.tokens, level: 0 })
                    .collect::<Vec<_>>(),
            ),
            600,
            120,
        );
        let path = points.iter().map(|p| format!("{},{}", p.x, p.y)).collect::<Vec<_>>().join(" ");
        view! {
            <figure class="usage-trend">
                <svg width="600" height="120" aria-hidden="true">
                    <polyline fill="none" stroke="currentColor" points=path />
                </svg>
                <figcaption>{format!("Daily tokens over {} days", heat.len())}</figcaption>
            </figure>
        }
        .into_any()
    }
}

/// One breakdown table, sorted by cost with unknown costs last. Rows of unpriced models carry the note, never a value.
#[component]
fn BreakdownTable(ctx: Ctx, group: UsageGroup) -> impl IntoView {
    move || {
        let buckets = ctx.state.with(|s| s.usage.breakdown(group).to_vec());
        let mut rows = breakdown::rows(&buckets);
        breakdown::sort_rows(&mut rows, SortBy::Cost, true);
        let empty = breakdown::empty_text(!rows.is_empty());
        view! {
            <div class="usage-breakdown">
                <h4>{group_title(group)}</h4>
                {empty.map(|text| view! { <p>{text}</p> })}
                <table>
                    <thead>
                        <tr><th scope="col">"Name"</th><th scope="col">"Tokens"</th><th scope="col">"Cost"</th><th scope="col">"Sessions"</th></tr>
                    </thead>
                    <tbody>
                        {rows.into_iter().map(|row| {
                            let cost = breakdown::cost_text(row.cost);
                            view! {
                                <tr>
                                    <td>{row.label}</td>
                                    <td>{row.tokens.to_string()}</td>
                                    <td>{cost}</td>
                                    <td>{row.sessions.to_string()}</td>
                                </tr>
                            }
                        }).collect_view()}
                    </tbody>
                </table>
            </div>
        }
    }
}
