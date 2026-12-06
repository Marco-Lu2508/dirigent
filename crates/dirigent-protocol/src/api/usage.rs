//! Response bodies of the usage routes (`routes/usage.rs`). The request body of all three routes is
//! [`dirigent_types::UsageQuery`]; the summary route answers with [`dirigent_types::UsageSummary`] directly.

use dirigent_types::{HeatmapCell, UsageBucket};
use serde::{Deserialize, Serialize};

/// Response of [`crate::routes::USAGE_HEATMAP`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageHeatmapResponse {
    /// One cell per day with usage in the range, oldest first.
    pub cells: Vec<HeatmapCell>,
}

/// Response of [`crate::routes::USAGE_BREAKDOWN`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageBreakdownResponse {
    /// One bucket per group, largest total first.
    pub groups: Vec<UsageBucket>,
}
