//! The dock layout: pure tree operations (`tree`), splitter maths (`split`), tab drops (`dock`), the host state
//! (`state`) and the host component (`host`, `host_pane`, `host_panels`) with its persistence (`persist`).
//!
//! The tab shell stays the default view. The host is the "Layout" tab of the navigation bar: it renders the stored
//! `Settings.layout` tree and mounts the same panel components the tab shell uses.

pub mod bus;
pub mod dock;
pub mod host;
pub mod host_pane;
pub mod host_panels;
pub mod persist;
pub mod split;
pub mod state;
pub mod tree;

pub use host::LayoutHost;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_host;
