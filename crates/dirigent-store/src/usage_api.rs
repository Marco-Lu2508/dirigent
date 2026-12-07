//! Public usage API of [`Store`]: the query and upsert functions of [`crate::usage`], run on the store's connection.
//! The functions here only wrap the connection; the SQL and the checks live in [`crate::usage`].

use dirigent_types::{HeatmapCell, UsageBucket, UsageQuery, UsageSummary};
use rusqlite::params;

use crate::error::StoreError;
use crate::store::Store;
use crate::usage::{self, UsageRow};

impl Store {
    /// Totals, cache hit rate and, when `query.group` is set, the breakdown of the range.
    ///
    /// # Errors
    ///
    /// The errors of [`usage::query_summary`].
    pub fn usage_summary(&self, query: &UsageQuery) -> Result<UsageSummary, StoreError> {
        let conn = self.conn()?;
        usage::query_summary(&conn, query)
    }

    /// Totals per group of the range. `query.group` must be set.
    ///
    /// # Errors
    ///
    /// The errors of [`usage::query_breakdown`].
    pub fn usage_breakdown(&self, query: &UsageQuery) -> Result<Vec<UsageBucket>, StoreError> {
        let conn = self.conn()?;
        usage::query_breakdown(&conn, query)
    }

    /// Tokens per calendar day of the inclusive range, zero days included.
    ///
    /// # Errors
    ///
    /// The errors of [`usage::query_heatmap`].
    pub fn usage_heatmap(&self, from_day: &str, to_day: &str) -> Result<Vec<HeatmapCell>, StoreError> {
        let conn = self.conn()?;
        usage::query_heatmap(&conn, from_day, to_day)
    }

    /// Every stored row of the inclusive day range, ordered by day and key. The range is checked by the caller.
    ///
    /// # Errors
    ///
    /// [`StoreError::Rejected`] when a day is not `YYYY-MM-DD`, [`StoreError::Sqlite`] on a database failure.
    pub fn usage_rows(&self, from_day: &str, to_day: &str) -> Result<Vec<UsageRow>, StoreError> {
        crate::usage::check_day(from_day)?;
        crate::usage::check_day(to_day)?;
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT day, project, agent, model, session, input, output, cache_read, cache_write, sessions_turns \
             FROM usage_daily WHERE day BETWEEN ?1 AND ?2 ORDER BY day, project, agent, model, session",
        )?;
        let rows = stmt
            .query_map(params![from_day, to_day], |r| {
                let count = |index: usize| -> rusqlite::Result<u64> {
                    let value: i64 = r.get(index)?;
                    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(index, value))
                };
                Ok(UsageRow {
                    day: r.get(0)?,
                    project: r.get(1)?,
                    agent: r.get(2)?,
                    model: r.get(3)?,
                    session: r.get(4)?,
                    input: count(5)?,
                    output: count(6)?,
                    cache_read: count(7)?,
                    cache_write: count(8)?,
                    sessions_turns: count(9)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Inserts or replaces the rows in one transaction; a failing row leaves the table unchanged.
    ///
    /// # Errors
    ///
    /// The errors of [`usage::upsert_day`], or [`StoreError::Sqlite`] when the commit fails.
    pub fn usage_upsert_day(&self, rows: &[UsageRow]) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        usage::upsert_day(&tx, rows)?;
        tx.commit()?;
        Ok(())
    }
}
