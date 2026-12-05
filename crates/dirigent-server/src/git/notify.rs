//! Change notifications of a repository: coalesces watcher and turn signals to at most one `GitEvent::Changed` per
//! root every 200 ms, and bumps the root's revision once per published event.

use std::path::Path;
use std::time::Duration;

use dirigent_git::watch::GitChange;
use dirigent_types::{GitEvent, GlobalEvent};

use super::GitService;

/// Longest a change may wait before its event is published; changes inside the window are merged.
const COALESCE: Duration = Duration::from_millis(200);

/// Every flag set: the change a turn end or an explicit touch reports.
const ALL: GitChange = GitChange { head: true, index: true, refs: true, operation: true };

/// The union of two changes.
fn or(a: GitChange, b: GitChange) -> GitChange {
    GitChange {
        head: a.head || b.head,
        index: a.index || b.index,
        refs: a.refs || b.refs,
        operation: a.operation || b.operation,
    }
}

impl GitService {
    /// Records that `root` changed in the ways `flags` says. The first change of a window starts a flush task
    /// that publishes one event after [`COALESCE`]; later changes in the window only add their flags.
    pub fn notify(&self, root: &Path, flags: GitChange) {
        let starts_flush = {
            let mut pending = super::relock(&self.pending);
            if let Some(acc) = pending.get_mut(root) {
                *acc = or(*acc, flags);
                false
            } else {
                pending.insert(root.to_path_buf(), flags);
                true
            }
        };
        if starts_flush {
            self.spawn_flush(root.to_path_buf());
        }
    }

    /// Reports that `root` changed in every way: the signal of a finished turn and of explicit refreshes.
    pub fn touch(&self, root: &Path) {
        self.notify(root, ALL);
    }

    /// Starts the flush task of one window. Needs the service's own `Arc`; a service being dropped has nothing
    /// left to report to, so the task then does nothing.
    fn spawn_flush(&self, root: std::path::PathBuf) {
        let Some(service) = self.me.upgrade() else { return };
        tokio::spawn(async move {
            tokio::time::sleep(COALESCE).await;
            service.flush(&root);
        });
    }

    /// Publishes the merged change of `root`, if any, and bumps its revision.
    fn flush(&self, root: &Path) {
        let Some(change) = super::relock(&self.pending).remove(root) else { return };
        let revision = {
            let mut revisions = super::relock(&self.revisions);
            let entry = revisions.entry(root.to_path_buf()).or_insert(0);
            *entry += 1;
            *entry
        };
        let event = GitEvent::Changed {
            root: root.display().to_string(),
            head: change.head,
            index: change.index,
            refs: change.refs,
            operation: change.operation,
            revision,
        };
        self.hub.publish_global(GlobalEvent::Git(event));
    }
}
