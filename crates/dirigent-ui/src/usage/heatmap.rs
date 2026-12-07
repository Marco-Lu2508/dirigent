//! Heatmap of daily tokens (P4 PI25): maps the days of a range to cells, fills days without usage with zero, and buckets
//! each cell into one of five intensity levels. Pure: no DOM, tested natively. Days are calendar days `YYYY-MM-DD`.

use std::collections::HashMap;

use dirigent_types::HeatmapCell;

/// Largest range the heatmap accepts, in days. Bounds the allocation a bad request could cause.
pub const MAX_DAYS: i64 = 4_000;

/// One day of the heatmap, zero days included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    /// The day, `YYYY-MM-DD`.
    pub day: String,
    /// Input plus output tokens of the day.
    pub tokens: u64,
    /// Intensity 0 (no usage) to 4 (the busiest day of the range).
    pub level: u8,
}

/// Why a heatmap could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeatmapError {
    /// A bound is not a valid `YYYY-MM-DD` day.
    BadDay,
    /// The last day is before the first.
    Reversed,
    /// The range is longer than [`MAX_DAYS`].
    TooLong,
    /// Two server cells of one day, or the total of the range, do not fit in `u64`.
    Overflow,
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> Option<i64> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Days since 1970-01-01 of a `YYYY-MM-DD` day (proleptic Gregorian, valid for years 0000 to 9999).
#[must_use]
pub fn parse_day(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let digits = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        if part.bytes().all(|b| b.is_ascii_digit()) { part.parse::<i64>().ok() } else { None }
    };
    let year = digits(0..4)?;
    let month = digits(5..7)?;
    let day = digits(8..10)?;
    if day < 1 || day > days_in_month(year, month)? {
        return None;
    }
    // Howard Hinnant's days_from_civil, with checked arithmetic on the final sum.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era.checked_mul(146_097)?.checked_add(doe)?.checked_sub(719_468)
}

/// The `YYYY-MM-DD` text of a day number (inverse of [`parse_day`]).
#[must_use]
pub fn format_day(days: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Intensity level of a day: 0 without usage, otherwise 1 to 4 by the share of the busiest day (quarters).
/// Integer arithmetic in `u128`, so no product overflows.
#[must_use]
pub fn level_for(tokens: u64, max: u64) -> u8 {
    if tokens == 0 || max == 0 {
        return 0;
    }
    let quarter = (u128::from(tokens) * 4) / u128::from(max);
    1 + u8::try_from(quarter.min(3)).unwrap_or(3)
}

/// Every day of `from..=to`, oldest first, with the server's tokens (zero where the server sent no cell).
///
/// # Errors
///
/// Returns [`HeatmapError`] for a bad day, a reversed or too long range, or an overflowing sum.
pub fn cells(from: &str, to: &str, usage: &[HeatmapCell]) -> Result<Vec<Cell>, HeatmapError> {
    let first = parse_day(from).ok_or(HeatmapError::BadDay)?;
    let last = parse_day(to).ok_or(HeatmapError::BadDay)?;
    if last < first {
        return Err(HeatmapError::Reversed);
    }
    let count = last - first + 1;
    if count > MAX_DAYS {
        return Err(HeatmapError::TooLong);
    }
    let mut by_day: HashMap<&str, u64> = HashMap::new();
    for cell in usage {
        let entry = by_day.entry(cell.day.as_str()).or_insert(0);
        *entry = entry.checked_add(cell.tokens).ok_or(HeatmapError::Overflow)?;
    }
    let mut out = Vec::new();
    for offset in 0..count {
        let day = format_day(first + offset);
        let tokens = by_day.get(day.as_str()).copied().unwrap_or(0);
        out.push(Cell { day, tokens, level: 0 });
    }
    let max = out.iter().map(|c| c.tokens).max().unwrap_or(0);
    for cell in &mut out {
        cell.level = level_for(cell.tokens, max);
    }
    Ok(out)
}

/// Text alternative of a cell: the day, the tokens and the level, so the cell never relies on colour alone.
#[must_use]
pub fn alt_text(cell: &Cell) -> String {
    format!("{}: {} tokens, activity level {} of 4", cell.day, cell.tokens, cell.level)
}
