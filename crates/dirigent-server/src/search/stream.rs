//! Open event streams per session. The guard of a stream keeps the count, and the last stream of a session to close
//! cancels every content search that session still runs (cancellation on disconnect).

use std::sync::Arc;

use super::cancel::StreamTable;

/// Holds one open event stream of a session. Dropping it closes the stream in the table.
pub struct SocketGuard {
    pub(crate) table: Arc<StreamTable>,
    pub(crate) owner: String,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        self.table.close_socket(&self.owner);
    }
}
