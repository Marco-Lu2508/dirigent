//! Usage mapping (PI24): the per-turn samples of a session (PI23) become the daily rows of the store, and the embedded
//! list-price table (PI22) is loaded once at startup.
//!
//! Money rules: a sample without a time is refused, never filed under an invented day. A sample without a model is
//! filed under [`UNKNOWN_MODEL`], which no price list has, so its cost stays unknown. Sums are checked.

use std::collections::{BTreeMap, BTreeSet};

use dirigent_history::prices::{self, PriceTable};
use dirigent_history::usage::UsageSample;
use dirigent_store::Store;
use dirigent_store::usage::UsageRow;

/// Model key of a sample that names no model. No price list has this key, so its cost is unknown.
pub const UNKNOWN_MODEL: &str = "unknown";

/// The embedded list-price file (PI22), read from the repository root at compile time.
const PRICE_LIST: &str = include_str!("../../../data/prices/list-prices-2026-12-05.toml");

/// Milliseconds in one day.
const DAY_MS: i64 = 86_400_000;

/// The project, agent and session key the rows of one session are stored under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUsageContext {
    /// Project the session belongs to.
    pub project: String,
    /// Agent that ran the session.
    pub agent: String,
    /// Dirigent session id.
    pub session: String,
}

/// Why the usage of a session could not be mapped or written.
#[derive(Debug, thiserror::Error)]
pub enum UsageMapError {
    /// A sample has no time (`timestamp_ms` is 0), so no day can be given to it.
    #[error("usage of turn {turn} has no timestamp")]
    UnknownTime {
        /// The turn of the sample.
        turn: u32,
    },
    /// A sum does not fit in `u64`.
    #[error("usage sum overflows u64")]
    Overflow,
    /// The store refused or failed the write.
    #[error(transparent)]
    Store(#[from] dirigent_store::StoreError),
}

/// Loads the embedded list-price table. `None` when the file does not parse; every cost is then unknown.
#[must_use]
pub fn load_prices() -> Option<PriceTable> {
    match prices::parse(PRICE_LIST) {
        Ok(table) => Some(table),
        Err(err) => {
            tracing::error!(error = %err, "embedded price list does not load; all costs are unknown");
            None
        }
    }
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` calendar day; `None` for any other text or an impossible date.
#[must_use]
pub fn day_number(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| {
            if index == 4 || index == 7 { *byte == b'-' } else { byte.is_ascii_digit() }
        });
    if !shaped {
        return None;
    }
    let year: i64 = text.get(0..4)?.parse().ok()?;
    let month: i64 = text.get(5..7)?.parse().ok()?;
    let day: i64 = text.get(8..10)?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// Milliseconds since the Unix epoch at 00:00 UTC of a `YYYY-MM-DD` day.
#[must_use]
pub fn day_start_ms(text: &str) -> Option<i64> {
    day_number(text)?.checked_mul(DAY_MS)
}

/// The UTC calendar day `YYYY-MM-DD` that contains `timestamp_ms`.
#[must_use]
pub fn utc_day(timestamp_ms: i64) -> String {
    let (year, month, day) = civil_from_days(timestamp_ms.div_euclid(DAY_MS));
    format!("{year:04}-{month:02}-{day:02}")
}

/// One row per (day, model) of the samples, with checked sums and the number of distinct turns in each row.
///
/// # Errors
///
/// [`UsageMapError::UnknownTime`] for a sample with `timestamp_ms` 0, [`UsageMapError::Overflow`] for a sum above
/// `u64::MAX`.
pub fn daily_rows(
    ctx: &SessionUsageContext,
    samples: &[UsageSample],
) -> Result<Vec<UsageRow>, UsageMapError> {
    let mut groups: BTreeMap<(String, String), (UsageRow, BTreeSet<u32>)> = BTreeMap::new();
    for sample in samples {
        if sample.timestamp_ms == 0 {
            return Err(UsageMapError::UnknownTime { turn: sample.turn });
        }
        let day = utc_day(sample.timestamp_ms);
        let model = sample.model.as_deref().unwrap_or(UNKNOWN_MODEL).to_owned();
        let key = (day.clone(), model.clone());
        let (row, turns) = groups.entry(key).or_insert_with(|| {
            let row = UsageRow {
                day,
                project: ctx.project.clone(),
                agent: ctx.agent.clone(),
                model,
                session: ctx.session.clone(),
                input: 0,
                output: 0,
                cache_read: 0,
                cache_write: 0,
                sessions_turns: 0,
            };
            (row, BTreeSet::new())
        });
        row.input = checked(row.input, sample.input_tokens)?;
        row.output = checked(row.output, sample.output_tokens)?;
        row.cache_read = checked(row.cache_read, sample.cache_read_tokens)?;
        row.cache_write = checked(row.cache_write, sample.cache_write_tokens)?;
        turns.insert(sample.turn);
    }
    Ok(groups
        .into_values()
        .map(|(mut row, turns)| {
            row.sessions_turns = u64::try_from(turns.len()).unwrap_or(u64::MAX);
            row
        })
        .collect())
}

/// Writes the daily rows of one session through the store API, in one transaction. The caller passes every sample of
/// the session: rows already stored for days or models that no longer have samples are not removed.
///
/// # Errors
///
/// The errors of [`daily_rows`] and of the store write.
pub fn write_session_usage(
    store: &Store,
    ctx: &SessionUsageContext,
    samples: &[UsageSample],
) -> Result<usize, UsageMapError> {
    let rows = daily_rows(ctx, samples)?;
    store.usage_upsert_day(&rows)?;
    Ok(rows.len())
}

/// Adds two counts, refusing the sum when it does not fit `u64`.
fn checked(total: u64, add: u64) -> Result<u64, UsageMapError> {
    total.checked_add(add).ok_or(UsageMapError::Overflow)
}

/// Number of days in `month` (1 to 12) of `year`.
fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Gregorian leap year.
fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days since 1970-01-01 of a civil date (proleptic Gregorian calendar).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date (year, month, day) of a day number since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}
