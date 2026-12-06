//! Bodies of the capability routes (P4). The inventory type is in `dirigent_types`.

use dirigent_types::{CapabilityInventory, CapabilityKind};
use serde::{Deserialize, Serialize};

/// Query of [`crate::routes::CAPABILITIES_LIST`]. An empty `kinds` list means every kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CapabilitiesQuery {
    /// Kinds to return.
    pub kinds: Vec<CapabilityKind>,
}

/// Response of [`crate::routes::CAPABILITIES_LIST`] and [`crate::routes::CAPABILITIES_REFRESH`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilitiesResponse {
    /// The snapshot of the agent.
    pub inventory: CapabilityInventory,
}
