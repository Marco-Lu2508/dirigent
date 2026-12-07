//! List-price costs of the usage routes (PI24, D12, money rules).
//!
//! Cost is computed per stored row (day, project, agent, model, session) at the rate of its model. A row whose model has
//! no price, or whose arithmetic overflows, has an unknown cost. A bucket with any unknown row reports `null`, never a
//! partial sum. The total reports the sum of the known rows and lists every unpriced model, so the caller can see that
//! some costs are missing. No cost is ever reported as zero when it is unknown.

use std::collections::{BTreeMap, BTreeSet};

use dirigent_history::prices::{PriceTable, cost_micros};
use dirigent_store::usage::UsageRow;
use dirigent_types::{TokenUsage, UsageGroup};

/// Cost of one row at list price, `None` when its model has no price or the arithmetic overflows.
fn row_cost(row: &UsageRow, table: Option<&PriceTable>) -> Option<i64> {
    let usage = TokenUsage {
        input_tokens: row.input,
        output_tokens: row.output,
        cache_read_tokens: row.cache_read,
        cache_write_tokens: row.cache_write,
    };
    cost_micros(&usage, table?.rates(&row.model)?)
}

/// Running sum of row costs. `known` is `None` once the sum overflowed, so the sum is never reported wrapped.
struct Sum {
    known: Option<i64>,
    any_known: bool,
    unknown: bool,
}

impl Default for Sum {
    fn default() -> Self {
        Self { known: Some(0), any_known: false, unknown: false }
    }
}

impl Sum {
    fn new() -> Self {
        Self::default()
    }

    fn fold(&mut self, cost: Option<i64>) {
        match cost {
            None => self.unknown = true,
            Some(cost) => {
                self.any_known = true;
                self.known = self.known.and_then(|sum| sum.checked_add(cost));
            }
        }
    }

    /// The cost of a bucket: the sum only when every row is known.
    fn bucket_cost(&self) -> Option<i64> {
        if self.unknown { None } else { self.known }
    }
}

/// The group key of a row, the same key the store uses for the breakdown.
fn group_key(row: &UsageRow, group: UsageGroup) -> &str {
    match group {
        UsageGroup::Project => &row.project,
        UsageGroup::Agent => &row.agent,
        UsageGroup::Model => &row.model,
        UsageGroup::Session => &row.session,
    }
}

/// Cost of each group key of `rows`. A key with any unknown row maps to `None`.
#[must_use]
pub fn group_costs(
    rows: &[UsageRow],
    group: UsageGroup,
    table: Option<&PriceTable>,
) -> BTreeMap<String, Option<i64>> {
    let mut sums: BTreeMap<String, Sum> = BTreeMap::new();
    for row in rows {
        sums.entry(group_key(row, group).to_owned()).or_default().fold(row_cost(row, table));
    }
    sums.into_iter().map(|(key, sum)| (key, sum.bucket_cost())).collect()
}

/// Cost of the whole range and the models that have no price.
///
/// The cost is the sum of the known rows. It is `None` when every row is unknown, or when the sum overflowed. The model
/// list is sorted and holds every model with at least one unknown row, which is the flag that some costs are missing.
#[must_use]
pub fn total_cost(rows: &[UsageRow], table: Option<&PriceTable>) -> (Option<i64>, Vec<String>) {
    let mut sum = Sum::new();
    let mut unpriced: BTreeSet<String> = BTreeSet::new();
    for row in rows {
        let cost = row_cost(row, table);
        if cost.is_none() {
            unpriced.insert(row.model.clone());
        }
        sum.fold(cost);
    }
    // Empty range: zero. Otherwise the known sum, but only when at least one row has a known cost.
    let cost = if rows.is_empty() || sum.any_known { sum.known } else { None };
    (cost, unpriced.into_iter().collect())
}

/// The version date of the price table, or an empty string when no table is loaded.
#[must_use]
pub fn price_list_as_of(table: Option<&PriceTable>) -> String {
    table.map_or_else(String::new, |t| t.as_of.clone())
}
