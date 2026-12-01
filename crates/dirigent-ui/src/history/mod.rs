//! The history browser: indexed sessions from earlier runs, listed, searched and read.
//!
//! `state` holds the pure decisions (revisions, debounce, filter chips, grouping), `api` the HI-H22 requests and
//! `view` the page and its view models.

pub mod api;
pub mod state;
pub mod view;
