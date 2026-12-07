//! Usage query routes (PI24): summary, heatmap and breakdown of the usage aggregate. Every route sits behind
//! `require_session` (merged into the guarded router in `app.rs`) and only reads the store. Costs come from the list
//! price table loaded at startup; an unknown cost is `null`, never zero.

use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use dirigent_protocol::api::{ErrorCode, UsageBreakdownResponse, UsageHeatmapResponse};
use dirigent_protocol::routes;
use dirigent_types::{UsageQuery, UsageSummary};
use serde_json::Value;

use crate::app::AppState;
use crate::error::HttpError;
use crate::sessions::blocking;
use crate::usage_cost::{group_costs, price_list_as_of, total_cost};
use crate::usage_map::day_number;

/// Longest accepted range, in calendar days, both ends included.
const MAX_RANGE_DAYS: i64 = 366;

/// Builds a 400 response with a message that is safe to show.
fn bad_request(message: impl Into<String>) -> HttpError {
    HttpError::new(ErrorCode::BadRequest, message)
}

/// Parses the request body. An unknown `group` value (not project, agent, model or session) is refused here.
fn parse_query(body: Value) -> Result<UsageQuery, HttpError> {
    serde_json::from_value::<UsageQuery>(body)
        .map_err(|err| bad_request(format!("invalid usage query: {err}")))
}

/// Checks the range: both days are `YYYY-MM-DD`, `from_day` is not after `to_day`, and at most 366 days are covered.
fn check_range(from: &str, to: &str) -> Result<(), HttpError> {
    let (Some(first), Some(last)) = (day_number(from), day_number(to)) else {
        return Err(bad_request("from_day and to_day must be YYYY-MM-DD"));
    };
    if first > last {
        return Err(bad_request("from_day is after to_day"));
    }
    if last - first + 1 > MAX_RANGE_DAYS {
        return Err(bad_request(format!("range covers more than {MAX_RANGE_DAYS} days")));
    }
    Ok(())
}

/// `POST usage/summary`: totals, cache hit rate, the price list version, the unpriced models and the optional groups.
async fn summary(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<UsageSummary>, HttpError> {
    let query = parse_query(body)?;
    check_range(&query.from_day, &query.to_day)?;
    let store = state.store.clone();
    let prices = state.prices.clone();
    let summary = blocking(move || {
        let mut summary = store.usage_summary(&query)?;
        let rows = store.usage_rows(&query.from_day, &query.to_day)?;
        let table = prices.as_deref();
        let (total, unpriced) = total_cost(&rows, table);
        summary.totals.cost_micros = total;
        summary.price_list_as_of = price_list_as_of(table);
        summary.unpriced_models = unpriced;
        if let Some(group) = query.group {
            let costs = group_costs(&rows, group, table);
            for bucket in &mut summary.groups {
                bucket.cost_micros = costs.get(&bucket.key).copied().flatten();
            }
        }
        Ok(summary)
    })
    .await?;
    Ok(Json(summary))
}

/// `POST usage/heatmap`: tokens per calendar day of the range, zero days included.
async fn heatmap(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<UsageHeatmapResponse>, HttpError> {
    let query = parse_query(body)?;
    check_range(&query.from_day, &query.to_day)?;
    let store = state.store.clone();
    let cells = blocking(move || store.usage_heatmap(&query.from_day, &query.to_day)).await?;
    Ok(Json(UsageHeatmapResponse { cells }))
}

/// `POST usage/breakdown`: totals per group. `group` is required.
async fn breakdown(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<UsageBreakdownResponse>, HttpError> {
    let query = parse_query(body)?;
    let Some(group) = query.group else {
        return Err(bad_request("breakdown needs a group: project, agent, model or session"));
    };
    check_range(&query.from_day, &query.to_day)?;
    let store = state.store.clone();
    let prices = state.prices.clone();
    let groups = blocking(move || {
        let mut groups = store.usage_breakdown(&query)?;
        let rows = store.usage_rows(&query.from_day, &query.to_day)?;
        let costs = group_costs(&rows, group, prices.as_deref());
        for bucket in &mut groups {
            bucket.cost_micros = costs.get(&bucket.key).copied().flatten();
        }
        Ok(groups)
    })
    .await?;
    Ok(Json(UsageBreakdownResponse { groups }))
}

/// The usage query routes. Merged into the guarded router, so each one requires an authenticated session.
pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route(routes::USAGE_SUMMARY, post(summary))
        .route(routes::USAGE_HEATMAP, post(heatmap))
        .route(routes::USAGE_BREAKDOWN, post(breakdown))
}
