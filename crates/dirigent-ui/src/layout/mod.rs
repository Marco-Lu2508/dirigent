//! The dock layout: pure tree operations (`tree`) and splitter keyboard steps (`split`).
//!
//! The layout host component that renders the tree is not built yet (TERM15 remainder); until it is mounted,
//! the current tab shell stays the only view.

// Temporary: the layout host that calls these functions is not built yet. Remove this allow when it lands.
#![allow(dead_code)]

pub mod split;
pub mod tree;

#[cfg(test)]
mod tests;
