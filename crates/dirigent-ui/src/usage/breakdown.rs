//! Cost formatting and breakdown tables (P4 PI25). Costs are integer micro-dollars and are formatted without floats.
//! An unknown cost is shown as `unknown`, never as zero; a total that mixes known and unknown costs shows the known sum
//! and a marker. Pure: no DOM, tested natively.
#![allow(dead_code)] // the sort and total helpers are used by the pane once the table lands (UI wiring follow-up)

use dirigent_types::UsageBucket;

/// Label shown once per view with every cost, as the spec requires.
pub const LIST_PRICE_LABEL: &str = "list price, not your bill";
/// Text for a cost that is not known.
pub const UNKNOWN: &str = "unknown";
/// Marker appended to a total when some of its costs are unknown.
pub const SOME_UNKNOWN: &str = "(some costs unknown)";
/// Text for a model that has no price.
pub const NOT_PRICED: &str = "not priced";

/// Formats micro-dollars as `$D.CCCCCC` with six decimals, without a float. Negative values are refused.
#[must_use]
pub fn format_micros(micros: i64) -> Option<String> {
    if micros < 0 {
        return None;
    }
    let whole = micros / 1_000_000;
    let frac = micros % 1_000_000;
    Some(format!("${whole}.{frac:06}"))
}

/// Cost cell text: the formatted amount, or `unknown`. Never `$0` for an unknown cost.
#[must_use]
pub fn cost_text(cost: Option<i64>) -> String {
    match cost.and_then(format_micros) {
        Some(text) => text,
        None => UNKNOWN.to_owned(),
    }
}

/// Total of several costs. Returns the sum of the known costs and whether some are unknown. The sum uses checked
/// arithmetic; an overflow or a negative cost makes the total unknown instead of wrapping.
#[must_use]
pub fn total_of(costs: &[Option<i64>]) -> (Option<i64>, bool) {
    let mut sum: i64 = 0;
    let mut known = 0_usize;
    let mut some_unknown = false;
    for cost in costs {
        match cost {
            Some(value) if *value >= 0 => match sum.checked_add(*value) {
                Some(next) => {
                    sum = next;
                    known += 1;
                }
                None => return (None, true),
            },
            Some(_) => return (None, true),
            None => some_unknown = true,
        }
    }
    // No known cost at all is an unknown total, never a zero: an empty price must not read as free.
    if known == 0 && !costs.is_empty() { (None, true) } else { (Some(sum), some_unknown) }
}

/// Total text with the marker when some costs are unknown.
#[must_use]
pub fn total_text(costs: &[Option<i64>]) -> String {
    let (sum, some_unknown) = total_of(costs);
    let amount = cost_text(sum);
    if some_unknown && sum.is_some() { format!("{amount} {SOME_UNKNOWN}") } else { amount }
}

/// The column a breakdown table sorts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    /// Group label, alphabetical.
    Label,
    /// Input plus output tokens.
    Tokens,
    /// Cost; unknown costs sort last.
    Cost,
    /// Number of sessions.
    Sessions,
}

/// One row of a breakdown table, as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Label of the group.
    pub label: String,
    /// Input plus output tokens.
    pub tokens: u64,
    /// Cost in micro-dollars, `None` when unknown.
    pub cost: Option<i64>,
    /// Sessions in the group.
    pub sessions: u32,
}

/// Rows of a breakdown, from its buckets.
#[must_use]
pub fn rows(buckets: &[UsageBucket]) -> Vec<Row> {
    buckets
        .iter()
        .map(|b| Row {
            label: b.label.clone(),
            tokens: b.input.saturating_add(b.output),
            cost: b.cost_micros,
            sessions: b.sessions,
        })
        .collect()
}

/// Sorts rows by a column. Ties keep the label order; unknown costs go after every known cost.
pub fn sort_rows(rows: &mut [Row], by: SortBy, descending: bool) {
    rows.sort_by(|a, b| {
        let ord = match by {
            SortBy::Label => a.label.cmp(&b.label),
            SortBy::Tokens => a.tokens.cmp(&b.tokens),
            SortBy::Sessions => a.sessions.cmp(&b.sessions),
            SortBy::Cost => match (a.cost, b.cost) {
                (Some(x), Some(y)) => x.cmp(&y),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            },
        };
        // Unknown costs stay last in both directions: reversing the order must not move them to the front.
        if by == SortBy::Cost
            && (a.cost.is_none() || b.cost.is_none())
            && a.cost.is_some() != b.cost.is_some()
        {
            return ord;
        }
        let ord = if descending { ord.reverse() } else { ord };
        ord.then_with(|| a.label.cmp(&b.label))
    });
}

/// Empty-state text of a table without rows.
#[must_use]
pub fn empty_text(has_rows: bool) -> Option<&'static str> {
    if has_rows { None } else { Some("No usage in this range.") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(label: &str, tokens: u64, cost: Option<i64>) -> Row {
        Row { label: label.to_owned(), tokens, cost, sessions: 1 }
    }

    #[test]
    fn micros_boundaries() {
        assert_eq!(format_micros(0).as_deref(), Some("$0.000000"));
        assert_eq!(format_micros(1).as_deref(), Some("$0.000001"));
        assert_eq!(format_micros(999_999).as_deref(), Some("$0.999999"));
        assert_eq!(format_micros(1_000_000).as_deref(), Some("$1.000000"));
        assert_eq!(format_micros(i64::MAX).as_deref(), Some("$9223372036854.775807"));
    }

    #[test]
    fn negative_is_refused() {
        assert_eq!(format_micros(-1), None);
        assert_eq!(cost_text(Some(-1)), UNKNOWN);
    }

    #[test]
    fn unknown_cost_is_never_zero() {
        assert_eq!(cost_text(None), UNKNOWN);
        assert_ne!(cost_text(None), "$0.000000");
    }

    #[test]
    fn total_mixing_known_and_unknown_marks_it() {
        assert_eq!(total_text(&[Some(1_500_000), None]), "$1.500000 (some costs unknown)");
        assert_eq!(total_text(&[Some(1), Some(2)]), "$0.000003");
        assert_eq!(total_text(&[None, None]), UNKNOWN);
    }

    #[test]
    fn total_overflow_is_unknown_not_wrapped() {
        let (sum, _) = total_of(&[Some(i64::MAX), Some(1)]);
        assert_eq!(sum, None);
    }

    #[test]
    fn unknown_sorts_last_by_cost() {
        let mut rows = vec![row("a", 1, None), row("b", 1, Some(5)), row("c", 1, Some(9))];
        sort_rows(&mut rows, SortBy::Cost, true);
        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, ["c", "b", "a"]);
    }

    #[test]
    fn sort_by_tokens_and_label() {
        let mut rows = vec![row("b", 5, Some(1)), row("a", 9, Some(1))];
        sort_rows(&mut rows, SortBy::Tokens, false);
        assert_eq!(rows[0].label, "b");
        sort_rows(&mut rows, SortBy::Label, false);
        assert_eq!(rows[0].label, "a");
    }

    #[test]
    fn empty_state() {
        assert_eq!(empty_text(false), Some("No usage in this range."));
        assert_eq!(empty_text(true), None);
    }
}
