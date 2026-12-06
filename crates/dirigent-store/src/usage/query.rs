//! Read side of the usage aggregate: summary totals, the per-day heatmap and the breakdown by group.
//!
//! Sums are accumulated with `checked_add`; an overflow is an error, never a wrapped or clamped total. Cost is not
//! computed here: `cost_micros` stays `None` (unknown) until the price table (PI22) fills it.

use std::collections::{BTreeMap, BTreeSet};

use dirigent_types::{HeatmapCell, UsageBucket, UsageGroup, UsageQuery, UsageSummary};
use rusqlite::{Connection, params};

use super::check_day;
use crate::error::StoreError;

/// Longest range a query may cover, in days. Bounds the work of one request.
const MAX_RANGE_DAYS: i64 = 3660;

/// One stored row as read back for aggregation.
struct Row {
    day: String,
    project: String,
    agent: String,
    model: String,
    session: String,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
}

/// Running totals of one group.
#[derive(Default)]
struct Acc {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    sessions: BTreeSet<String>,
}

impl Acc {
    fn add(&mut self, row: &Row) -> Result<(), StoreError> {
        self.input = checked(self.input, row.input)?;
        self.output = checked(self.output, row.output)?;
        self.cache_read = checked(self.cache_read, row.cache_read)?;
        self.cache_write = checked(self.cache_write, row.cache_write)?;
        self.sessions.insert(row.session.clone());
        Ok(())
    }

    fn bucket(&self, key: &str, label: &str) -> UsageBucket {
        UsageBucket {
            key: key.to_owned(),
            label: label.to_owned(),
            input: self.input,
            output: self.output,
            cache_read: self.cache_read,
            cache_write: self.cache_write,
            cost_micros: None,
            sessions: u32::try_from(self.sessions.len()).unwrap_or(u32::MAX),
        }
    }
}

/// Adds two counts, refusing the sum if it does not fit `u64`.
fn checked(total: u64, add: u64) -> Result<u64, StoreError> {
    total.checked_add(add).ok_or_else(|| StoreError::Rejected("usage total overflows u64".to_owned()))
}

/// Refuses malformed days, a reversed range and a range longer than [`MAX_RANGE_DAYS`].
fn check_range(conn: &Connection, from: &str, to: &str) -> Result<(), StoreError> {
    check_day(from)?;
    check_day(to)?;
    if from > to {
        return Err(StoreError::Rejected(format!("from_day {from} is after to_day {to}")));
    }
    let span: i64 =
        conn.query_row("SELECT CAST(julianday(?2) - julianday(?1) AS INTEGER)", params![from, to], |r| {
            r.get(0)
        })?;
    if span + 1 > MAX_RANGE_DAYS {
        return Err(StoreError::Rejected(format!("range covers more than {MAX_RANGE_DAYS} days")));
    }
    Ok(())
}

/// Reads every stored row of the inclusive day range.
fn read_rows(conn: &Connection, from: &str, to: &str) -> Result<Vec<Row>, StoreError> {
    let mut stmt = conn.prepare_cached(
        "SELECT day, project, agent, model, session, input, output, cache_read, cache_write \
         FROM usage_daily WHERE day BETWEEN ?1 AND ?2",
    )?;
    let rows = stmt
        .query_map(params![from, to], |r| {
            let count = |index: usize| -> rusqlite::Result<u64> {
                let value: i64 = r.get(index)?;
                u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
            };
            Ok(Row {
                day: r.get(0)?,
                project: r.get(1)?,
                agent: r.get(2)?,
                model: r.get(3)?,
                session: r.get(4)?,
                input: count(5)?,
                output: count(6)?,
                cache_read: count(7)?,
                cache_write: count(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Every day of the inclusive range, in order, computed by SQLite so zero days are listed too.
fn list_days(conn: &Connection, from: &str, to: &str) -> Result<Vec<String>, StoreError> {
    let mut stmt = conn.prepare_cached(
        "WITH RECURSIVE days(d) AS (SELECT ?1 UNION ALL SELECT date(d, '+1 day') FROM days WHERE d < ?2) \
         SELECT d FROM days ORDER BY d",
    )?;
    let days =
        stmt.query_map(params![from, to], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(days)
}

/// The group key of a row.
fn group_key(row: &Row, group: UsageGroup) -> &str {
    match group {
        UsageGroup::Project => &row.project,
        UsageGroup::Agent => &row.agent,
        UsageGroup::Model => &row.model,
        UsageGroup::Session => &row.session,
    }
}

/// Totals per group key, sorted by key.
fn grouped(rows: &[Row], group: UsageGroup) -> Result<Vec<UsageBucket>, StoreError> {
    let mut map: BTreeMap<&str, Acc> = BTreeMap::new();
    for row in rows {
        map.entry(group_key(row, group)).or_default().add(row)?;
    }
    Ok(map.iter().map(|(key, acc)| acc.bucket(key, key)).collect())
}

/// Cache reads over all input tokens (reads plus input), in per mille. Zero when there is no input at all.
fn cache_hit_rate(acc: &Acc) -> Result<u32, StoreError> {
    let denominator = checked(acc.input, acc.cache_read)?;
    if denominator == 0 {
        return Ok(0);
    }
    let permille = u128::from(acc.cache_read) * 1000 / u128::from(denominator);
    Ok(u32::try_from(permille).unwrap_or(1000))
}

/// Totals of the range, the cache hit rate and, when `query.group` is set, the breakdown by that group.
///
/// `price_list_as_of` is left empty and `unpriced_models` empty: PI21 stores tokens only; PI22 fills the cost.
///
/// # Errors
///
/// [`StoreError::Rejected`] for a malformed or reversed range, a range over the limit, or an overflowing total.
pub fn query_summary(conn: &Connection, query: &UsageQuery) -> Result<UsageSummary, StoreError> {
    check_range(conn, &query.from_day, &query.to_day)?;
    let rows = read_rows(conn, &query.from_day, &query.to_day)?;
    let mut totals = Acc::default();
    for row in &rows {
        totals.add(row)?;
    }
    let groups = match query.group {
        Some(group) => grouped(&rows, group)?,
        None => Vec::new(),
    };
    Ok(UsageSummary {
        from_day: query.from_day.clone(),
        to_day: query.to_day.clone(),
        totals: totals.bucket("total", "Total"),
        cache_hit_rate_permille: cache_hit_rate(&totals)?,
        price_list_as_of: String::new(),
        unpriced_models: Vec::new(),
        groups,
    })
}

/// Breakdown of the range by `group`, sorted by key.
///
/// # Errors
///
/// [`StoreError::Rejected`] when `query.group` is `None`, or for the same range errors as [`query_summary`].
pub fn query_breakdown(conn: &Connection, query: &UsageQuery) -> Result<Vec<UsageBucket>, StoreError> {
    let group = query.group.ok_or_else(|| StoreError::Rejected("breakdown needs a group".to_owned()))?;
    check_range(conn, &query.from_day, &query.to_day)?;
    let rows = read_rows(conn, &query.from_day, &query.to_day)?;
    grouped(&rows, group)
}

/// One cell per day of the inclusive range, in day order, zeros included. `tokens` is input plus output.
///
/// # Errors
///
/// [`StoreError::Rejected`] for the same range errors as [`query_summary`], or an overflowing day total.
pub fn query_heatmap(
    conn: &Connection,
    from_day: &str,
    to_day: &str,
) -> Result<Vec<HeatmapCell>, StoreError> {
    check_range(conn, from_day, to_day)?;
    let rows = read_rows(conn, from_day, to_day)?;
    let mut per_day: BTreeMap<String, u64> = BTreeMap::new();
    for row in &rows {
        let total = per_day.entry(row.day.clone()).or_insert(0);
        let with_input = checked(*total, row.input)?;
        *total = checked(with_input, row.output)?;
    }
    let cells = list_days(conn, from_day, to_day)?
        .into_iter()
        .map(|day| HeatmapCell { tokens: per_day.get(&day).copied().unwrap_or(0), day })
        .collect();
    Ok(cells)
}
