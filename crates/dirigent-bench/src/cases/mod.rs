//! Benchmark cases of the platform tasks (P5 PFP8). A case runs natively on generated fixtures and reports its own
//! budgets; the full P0 suite stays in `main.rs`. Run one case with `cargo run -p dirigent-bench -- <case>`.

pub mod browser_budget;
pub mod docs_preview;
pub mod sched;
