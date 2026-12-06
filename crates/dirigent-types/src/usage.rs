//! Wire types of the usage service (P4): token and cost totals per group, the per-day heatmap and the query that selects
//! them. Costs are integer micro-dollars; no float is ever sent. Days are calendar days written `YYYY-MM-DD`.

use serde::{Deserialize, Serialize};

/// What a usage breakdown groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageGroup {
    /// The project a session belongs to.
    Project,
    /// The agent of the session.
    Agent,
    /// The model the session ran.
    Model,
    /// The session itself.
    Session,
}

/// Token and cost totals of one group (or of the whole range, as `totals`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageBucket {
    /// Stable key of the group (a project, agent, model or session identifier; `total` for the whole range).
    pub key: String,
    /// Label to show for the group.
    pub label: String,
    /// Input tokens.
    pub input: u64,
    /// Output tokens.
    pub output: u64,
    /// Input tokens served from the prompt cache.
    pub cache_read: u64,
    /// Input tokens written to the prompt cache.
    pub cache_write: u64,
    /// Cost in micro-dollars; `None` when a model of the group has no price.
    pub cost_micros: Option<i64>,
    /// Number of sessions in the group.
    pub sessions: u32,
}

/// Usage of a day range: the totals, the cache hit rate, the price list version and the breakdown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageSummary {
    /// First day of the range, inclusive.
    pub from_day: String,
    /// Last day of the range, inclusive.
    pub to_day: String,
    /// Totals over the whole range.
    pub totals: UsageBucket,
    /// Cache reads over all input tokens (cache reads plus input), in per mille.
    pub cache_hit_rate_permille: u32,
    /// Date the built-in price list was last checked, `YYYY-MM-DD`.
    pub price_list_as_of: String,
    /// Models that appear in the range but have no price; their tokens count, their cost does not.
    pub unpriced_models: Vec<String>,
    /// Breakdown by the requested group; empty when the query had none.
    pub groups: Vec<UsageBucket>,
}

/// Tokens used on one calendar day, for the heatmap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeatmapCell {
    /// The day, `YYYY-MM-DD`.
    pub day: String,
    /// Input plus output tokens of the day.
    pub tokens: u64,
}

/// Selects a day range and, optionally, a grouping. Used as the body of the usage routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageQuery {
    /// First day, inclusive, `YYYY-MM-DD`.
    pub from_day: String,
    /// Last day, inclusive, `YYYY-MM-DD`.
    pub to_day: String,
    /// Grouping; required by the breakdown route, optional elsewhere.
    pub group: Option<UsageGroup>,
}

/// An event of the usage service. JSON: `{"type": "changed", "data": {"revision": 3}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum UsageEvent {
    /// Usage was recorded; clients refetch the views they show when `revision` grew.
    Changed {
        /// The new revision.
        revision: u64,
    },
}
