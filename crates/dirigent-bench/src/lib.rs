//! Benchmarks and the performance gate for the budgets in `docs/ARCHITECTURE.md` section 7.
//!
//! The binary `dirigent-bench` runs the five P0 measurements, writes `bench/results/<unix-time>.json`, compares the
//! run with `bench/baseline.json` and exits 1 on a budget failure or a regression above 10 %.

pub mod budget;
pub mod cases;
pub mod cold_start;
pub mod desktop_bench;
pub mod diff_render;
pub mod editor;
pub mod git_server;
pub mod harness;
pub mod history_search;
pub mod latency;
pub mod latency_driver;
pub mod merge_bench;
pub mod orch_bench;
pub mod report;
pub mod stats;
pub mod transcript;
pub mod wasm;
