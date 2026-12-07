//! Fixture inventory source of the capabilities route tests: a fixed answer, no agent process.
#![allow(dead_code)]

use dirigent_drivers::capabilities::{CapabilityError, InventorySource};
use dirigent_types::Capability;
use futures::future::BoxFuture;

/// Answers every listing with the same result.
pub struct FixtureSource {
    /// The inventory, or the error, every listing returns.
    pub result: Result<Vec<Capability>, CapabilityError>,
}

impl InventorySource for FixtureSource {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Capability>, CapabilityError>> {
        let result = self.result.clone();
        Box::pin(async move { result })
    }
}
