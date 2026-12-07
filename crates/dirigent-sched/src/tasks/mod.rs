//! Task service: state machine, runner and review of kanban tasks (CO4 to CO7). The state machine lives in `state`;
//! `paths` builds and removes worktree paths, `git_port` is the seam to git, `meter` counts the budget of a run,
//! `service` holds the service with `create`, `cancel`, `cleanup` and `diff`, `runner` starts a run, `watch` follows
//! it to its end and `repair` reconciles runs a crash left behind. `review` holds `approve` and `reject` with the
//! `MergePort` seam, `merge_port` its git implementation and `answer` the answer to a question of a task (CO9).

mod answer;
pub mod git_port;
pub mod merge_port;
pub mod meter;
pub mod paths;
mod release;
mod repair;
pub mod review;
mod runner;
pub mod service;
pub mod state;
mod voice;
mod watch;

pub use git_port::{GitPort, RealGit};
pub use merge_port::GitMerge;
pub use meter::{LedgerMeter, TaskMeter};
pub use repair::RunRepair;
pub use review::{MergeOutcome, MergePort};
pub use service::{Cleanup, SandboxProbe, StaticProbe, TaskConfig, TaskService};
