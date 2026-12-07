//! Usage pane (P4 PI25): heatmap, trend lines, cache hit rate and breakdown tables. The logic lives in the submodules and is
//! tested natively; this file fetches the views and renders them. Every cost cell carries the list-price label once per
//! view; unknown costs show `unknown`. Server text (model and agent names) reaches the DOM only as text nodes.

pub mod breakdown;
pub mod heatmap;
pub mod state;
pub mod table;
pub mod trend;
pub mod view;

pub use state::{UsageState, apply};

use dirigent_protocol::api::UsageBreakdownResponse;
use dirigent_protocol::routes;
use dirigent_types::{UsageGroup, UsageQuery, UsageSummary};
use leptos::prelude::*;
use leptos::task::spawn_local;

use self::state::REQUEST_FAILED;
use crate::api::post;
use crate::app::Ctx;

/// Days shown by the heatmap and the trend lines (a year, 366 days).
pub const RANGE_DAYS: i64 = 366;

/// Builds the query of the range that ends `today` (days since 1970-01-01) and reaches back `RANGE_DAYS`.
#[must_use]
pub fn range_query(today: i64, group: Option<UsageGroup>) -> Option<UsageQuery> {
    let from = today.checked_sub(RANGE_DAYS - 1)?;
    Some(UsageQuery { from_day: heatmap::format_day(from), to_day: heatmap::format_day(today), group })
}

/// Loads the summary and the heatmap of the range, then stores them and the revision they were fetched at.
pub fn load(ctx: Ctx, today: i64) {
    let Some(query) = range_query(today, None) else { return };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        let summary = post::<_, UsageSummary>(routes::USAGE_SUMMARY, Some(csrf.as_str()), &query).await;
        let heat = post::<_, dirigent_protocol::api::UsageHeatmapResponse>(
            routes::USAGE_HEATMAP,
            Some(csrf.as_str()),
            &query,
        )
        .await;
        match (summary, heat) {
            (Ok(summary), Ok(heat)) => ctx.state.update(|s| {
                s.usage.summary = Some(summary);
                s.usage.heatmap = heat.cells;
                s.usage.fetched_revision = s.usage.revision;
                s.usage.notice = None;
            }),
            _ => ctx.state.update(|s| s.usage.notice = Some(REQUEST_FAILED)),
        }
    });
}

/// The groups the pane breaks usage down by.
pub const GROUPS: [UsageGroup; 4] =
    [UsageGroup::Project, UsageGroup::Agent, UsageGroup::Model, UsageGroup::Session];

/// Loads the breakdown of the range by one group.
pub fn load_breakdown(ctx: Ctx, today: i64, group: UsageGroup) {
    let Some(query) = range_query(today, Some(group)) else { return };
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match post::<_, UsageBreakdownResponse>(routes::USAGE_BREAKDOWN, Some(csrf.as_str()), &query).await {
            Ok(resp) => ctx.state.update(|s| s.usage.set_breakdown(group, resp.groups)),
            Err(_) => ctx.state.update(|s| s.usage.notice = Some(REQUEST_FAILED)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_is_366_days_inclusive() {
        let today = heatmap::parse_day("2026-12-07").expect("valid day");
        let q = range_query(today, None).expect("range");
        assert_eq!(q.to_day, "2026-12-07");
        let cells = heatmap::cells(&q.from_day, &q.to_day, &[]).expect("cells");
        assert_eq!(cells.len(), 366);
    }
}
