//! Task service: state machine, runner and review of kanban tasks (CO4 to CO7). The state machine lives in `state`;
//! `paths` builds and removes worktree paths, `git_port` is the seam to git, `meter` counts the budget of a run,
//! `service` holds the service with `create`, `cancel`, `cleanup` and `diff`, `runner` starts a run, `watch` follows
//! it to its end and `repair` reconciles runs a crash left behind.

pub mod git_port;
pub mod meter;
pub mod paths;
mod repair;
mod runner;
pub mod service;
pub mod state;
mod watch;

pub use git_port::{GitPort, RealGit};
pub use meter::{LedgerMeter, TaskMeter};
pub use repair::RunRepair;
pub use service::{Cleanup, SandboxProbe, StaticProbe, TaskConfig, TaskService};
