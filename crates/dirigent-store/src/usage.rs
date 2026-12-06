//! Daily usage aggregate (P4, USE-01): the `usage_daily` table and the idempotent upsert that fills it.
//!
//! Every count is an integer. A value that does not fit the stored `INTEGER` range is refused, never clamped.
//! Reads live in the [`query`] submodule and are re-exported here.

mod query;

pub use query::{query_breakdown, query_heatmap, query_summary};

use rusqlite::{Transaction, params};

use crate::error::StoreError;

/// One aggregated row of `usage_daily`: the tokens of one session on one local day, for one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageRow {
    /// Local calendar day, `YYYY-MM-DD`.
    pub day: String,
    /// Project the session belongs to.
    pub project: String,
    /// Agent that ran the session.
    pub agent: String,
    /// Model the session used.
    pub model: String,
    /// Session identifier.
    pub session: String,
    /// Input tokens that were not read from a cache.
    pub input: u64,
    /// Generated tokens.
    pub output: u64,
    /// Prompt tokens read from the prompt cache.
    pub cache_read: u64,
    /// Prompt tokens written to the prompt cache.
    pub cache_write: u64,
    /// Number of turns recorded for the session on this day.
    pub sessions_turns: u64,
}

/// Insert-or-replace for every row of `rows`, keyed by `(day, project, agent, model, session)`.
///
/// Re-importing the same key replaces its values, so totals never double count. The caller runs this inside its own
/// transaction; a failing row aborts the whole batch when the transaction is dropped without commit.
///
/// # Errors
///
/// [`StoreError::Rejected`] when a day is not `YYYY-MM-DD` or a value exceeds the stored `INTEGER` range;
/// [`StoreError::Sqlite`] on a database failure.
pub fn upsert_day(tx: &Transaction<'_>, rows: &[UsageRow]) -> Result<(), StoreError> {
    let mut stmt = tx.prepare_cached(UPSERT_SQL)?;
    for row in rows {
        check_day(&row.day)?;
        stmt.execute(params![
            row.day,
            row.project,
            row.agent,
            row.model,
            row.session,
            to_i64(row.input)?,
            to_i64(row.output)?,
            to_i64(row.cache_read)?,
            to_i64(row.cache_write)?,
            to_i64(row.sessions_turns)?,
        ])?;
    }
    Ok(())
}

/// The upsert. The conflict clause is what makes a re-import replace instead of failing or double counting.
const UPSERT_SQL: &str = "INSERT INTO usage_daily \
    (day, project, agent, model, session, input, output, cache_read, cache_write, sessions_turns) \
    VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) \
    ON CONFLICT (day, project, agent, model, session) DO UPDATE SET \
    input = excluded.input, output = excluded.output, cache_read = excluded.cache_read, \
    cache_write = excluded.cache_write, sessions_turns = excluded.sessions_turns";

/// Converts a count to the stored `INTEGER`, refusing values above `i64::MAX`.
pub(crate) fn to_i64(value: u64) -> Result<i64, StoreError> {
    i64::try_from(value)
        .map_err(|_| StoreError::Rejected(format!("usage value {value} exceeds the stored range")))
}

/// Accepts only `YYYY-MM-DD` with a real month (01 to 12) and day (01 to 31). Days are compared as text, so the shape
/// is what makes string ordering match calendar ordering.
pub(crate) fn check_day(day: &str) -> Result<(), StoreError> {
    let bytes = day.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 { *byte == b'-' } else { byte.is_ascii_digit() }
        });
    let month = day.get(5..7).and_then(|text| text.parse::<u32>().ok());
    let dom = day.get(8..10).and_then(|text| text.parse::<u32>().ok());
    match (shaped, month, dom) {
        (true, Some(1..=12), Some(1..=31)) => Ok(()),
        _ => Err(StoreError::Rejected(format!("day `{day}` is not YYYY-MM-DD"))),
    }
}
