//! Bodies of the checkpoint routes (`routes/conversation.rs`): undo snapshots of a session workspace.

use dirigent_types::SessionId;
use serde::{Deserialize, Serialize};

/// Body of [`crate::routes::CHECKPOINTS`]. Response: [`CheckpointList`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointListRequest {
    /// The session whose workspace checkpoints are listed.
    pub session_id: SessionId,
}

/// One workspace checkpoint: a snapshot taken before a mutating agent turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointInfo {
    /// Checkpoint identifier (a snapshot directory name).
    pub id: String,
    /// Session the checkpoint belongs to.
    pub session_id: SessionId,
    /// Which turn (prompt text) the snapshot was taken before.
    pub label: String,
    /// When the snapshot was taken, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Number of files in the snapshot.
    pub file_count: u64,
}

/// Response of [`crate::routes::CHECKPOINTS`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointList {
    /// Checkpoints of the session, oldest first.
    pub checkpoints: Vec<CheckpointInfo>,
}

/// Body of [`crate::routes::CHECKPOINT_ROLLBACK`]. Response: [`CheckpointRollbackResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRollbackRequest {
    /// The session.
    pub session_id: SessionId,
    /// Checkpoint to restore.
    pub checkpoint_id: String,
}

/// Response of [`crate::routes::CHECKPOINT_ROLLBACK`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointRollbackResponse {
    /// Checkpoint that was restored.
    pub checkpoint_id: String,
    /// Files written back into the workspace.
    pub restored_files: u64,
    /// Files deleted because they were created after the snapshot.
    pub removed_files: u64,
}
