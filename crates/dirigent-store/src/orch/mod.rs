//! Orchestration storage (P3): delegations, tasks and their runs, the append-only audit log and the global halt.
//! Migration `0005_orch.sql` creates the tables and adds `parent_session_id` and `origin` to `sessions`.

mod audit;
mod create;
mod delegations;
mod rows;
mod runs;
mod task_rows;

pub use audit::{AuditAction, OrchAudit};
pub use create::{
    NewTask, insert_task, insert_task_with_prompt, task_by_source, task_count, task_source, task_state,
    task_title,
};
pub use delegations::{DelegationRow, NewDelegation};
pub use rows::{ActiveRun, HaltRecord, OrchStore};
pub use runs::{NewTaskRun, TaskRunRow};
pub use task_rows::{MAX_PROMPT_BYTES, NewDraftTask, TaskRow};

/// Current time in milliseconds since the Unix epoch; 0 if the clock is before the epoch.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX))
}
