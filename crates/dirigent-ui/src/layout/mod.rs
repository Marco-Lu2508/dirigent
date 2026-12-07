//! The dock layout: pure tree operations (`tree`) and splitter keyboard steps (`split`).
//!
//! The layout host component that renders the tree is not built yet (TERM15 remainder); until it is mounted,
//! the current tab shell stays the only view.

pub mod split;
pub mod tree;

#[cfg(test)]
mod tests;
