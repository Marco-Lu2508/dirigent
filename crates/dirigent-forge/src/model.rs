//! The forge model shared by the adapters: the wire types of P4 (re-exported from `dirigent-types`) and the page of a
//! list call.

pub use dirigent_types::{
    CheckRun, CheckState, ForgeConfig, ForgeId, ForgeItemKind, ForgeKind, ForgeRef, IssueSummary, ItemState,
    MergeMethod, MergeOutcome, PullSummary,
};

/// One page of items from a list call.
///
/// `truncated` is true when the list stopped at the configured page limit while the forge still had more items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    /// The items fetched, in the forge's order.
    pub items: Vec<T>,
    /// True when more items exist than were fetched.
    pub truncated: bool,
}
