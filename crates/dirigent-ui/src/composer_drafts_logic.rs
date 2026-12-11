//! Per-session composer drafts (audit 05 F06): the text, the attachment tray and the uploaded attachments of
//! the prompt box, keyed by session. The welcome composer (no session open) has its own draft, so a text typed
//! for a new conversation can never be sent to a session that was opened later — and a session's draft is
//! restored when the user comes back to it. Pure state, no DOM; the composer component mirrors the draft of
//! the open session into its signals and saves it back here on a session switch.

use std::collections::HashMap;

use dirigent_types::{AttachmentId, AttachmentMeta, SessionId};

use crate::act_attach::{Entry, Status, finish_entry, remove_entry};

/// One session's composer draft.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionDraft {
    /// The typed text of the draft.
    pub text: String,
    /// The tray rows (upload progress); the finished ones are also in [`Self::attachments`].
    pub tray: Vec<Entry>,
    /// Attachments the server accepted for this draft, in upload order.
    pub attachments: Vec<AttachmentMeta>,
}

impl SessionDraft {
    /// Marks tray entry `key` done or failed, exactly like the tray signal does.
    pub fn finish_tray(&mut self, key: u64, result: Result<AttachmentMeta, String>) {
        finish_entry(&mut self.tray, key, result);
    }

    /// Removes the tray row `key`; returns its finished attachment id, when the row was done.
    pub fn remove_tray_entry(&mut self, key: u64) -> Option<AttachmentId> {
        let removed = self.tray.iter().find(|entry| entry.key == key).and_then(|entry| match &entry.status {
            Status::Done(meta) => Some(meta.id.clone()),
            Status::Uploading | Status::Failed(_) => None,
        });
        remove_entry(&mut self.tray, key);
        removed
    }

    /// Whether the tray still lists entry `key` (an upload that finishes after the user removed the row
    /// must not join the draft).
    #[must_use]
    pub fn tray_lists(&self, key: u64) -> bool {
        self.tray.iter().any(|entry| entry.key == key)
    }
}

/// The drafts of every session, plus the welcome (no-session) draft.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DraftStore {
    by_session: HashMap<SessionId, SessionDraft>,
    welcome: SessionDraft,
}

impl DraftStore {
    /// The draft of `session`; `None` is the welcome draft. Does not create an entry.
    #[must_use]
    pub fn draft(&self, session: Option<&SessionId>) -> &SessionDraft {
        match session {
            Some(id) => self.by_session.get(id).unwrap_or(&EMPTY),
            None => &self.welcome,
        }
    }

    /// The mutable draft of `session`; `None` is the welcome draft.
    pub fn draft_mut(&mut self, session: Option<&SessionId>) -> &mut SessionDraft {
        match session {
            Some(id) => self.by_session.entry(id.clone()).or_default(),
            None => &mut self.welcome,
        }
    }

    /// The uploaded attachments of `session`'s draft.
    #[must_use]
    pub fn attachments(&self, session: Option<&SessionId>) -> &[AttachmentMeta] {
        &self.draft(session).attachments
    }

    /// The ids a prompt to `session` would carry.
    #[must_use]
    pub fn attachment_ids(&self, session: Option<&SessionId>) -> Vec<AttachmentId> {
        self.draft(session).attachments.iter().map(|meta| meta.id.clone()).collect()
    }

    /// Adds an accepted upload to `session`'s draft. A repeated id (the same upload finishing twice) is kept once.
    pub fn add_attachment(&mut self, session: Option<&SessionId>, meta: AttachmentMeta) {
        let draft = self.draft_mut(session);
        if !draft.attachments.iter().any(|known| known.id == meta.id) {
            draft.attachments.push(meta);
        }
    }

    /// Removes the attachment `id` from `session`'s draft.
    pub fn remove_attachment(&mut self, session: Option<&SessionId>, id: &AttachmentId) {
        self.draft_mut(session).attachments.retain(|meta| &meta.id != id);
    }

    /// Clears `session`'s draft completely; used after the server accepted the prompt. Other sessions and the
    /// welcome draft are untouched.
    pub fn clear(&mut self, session: Option<&SessionId>) {
        *self.draft_mut(session) = SessionDraft::default();
    }

    /// Forgets the draft of a session the server deleted.
    pub fn forget_session(&mut self, session: &SessionId) {
        self.by_session.remove(session);
    }
}

/// The shared empty draft returned for sessions that have none yet.
static EMPTY: SessionDraft = SessionDraft { text: String::new(), tray: Vec::new(), attachments: Vec::new() };

#[cfg(test)]
mod tests {
    use dirigent_types::{AttachmentId, AttachmentKind, AttachmentMeta};

    use super::{DraftStore, SessionDraft};
    use crate::act_attach::{Entry, Status};

    fn session(id: &str) -> dirigent_types::SessionId {
        dirigent_types::SessionId::new(id)
    }

    fn meta(id: &str) -> AttachmentMeta {
        AttachmentMeta {
            id: AttachmentId::new(id),
            name: format!("{id}.txt"),
            mime: "text/plain".into(),
            kind: AttachmentKind::Text,
            size: 3,
        }
    }

    #[test]
    fn drafts_are_isolated_per_session() {
        let mut store = DraftStore::default();
        let (a, b) = (session("a"), session("b"));
        store.draft_mut(Some(&a)).text = "for a".into();
        // Switching to b shows b's own (empty) draft, never a's text.
        assert_eq!(store.draft(Some(&b)).text, "");
        assert_eq!(store.draft(None).text, "");
        store.draft_mut(Some(&b)).text = "for b".into();
        store.draft_mut(None).text = "welcome".into();
        // Coming back restores each draft unchanged.
        assert_eq!(store.draft(Some(&a)).text, "for a");
        assert_eq!(store.draft(Some(&b)).text, "for b");
        assert_eq!(store.draft(None).text, "welcome");
    }

    #[test]
    fn attachments_never_leak_between_sessions() {
        let mut store = DraftStore::default();
        let (a, b) = (session("a"), session("b"));
        store.add_attachment(Some(&a), meta("a1"));
        store.add_attachment(None, meta("w1"));
        assert_eq!(store.attachment_ids(Some(&a)), vec![AttachmentId::new("a1")]);
        assert_eq!(store.attachment_ids(Some(&b)), Vec::<AttachmentId>::new());
        assert_eq!(store.attachment_ids(None), vec![AttachmentId::new("w1")]);
        store.remove_attachment(Some(&a), &AttachmentId::new("a1"));
        assert_eq!(store.attachment_ids(Some(&a)), Vec::<AttachmentId>::new());
        assert_eq!(store.attachment_ids(None), vec![AttachmentId::new("w1")]);
    }

    #[test]
    fn clearing_one_draft_keeps_the_others() {
        let mut store = DraftStore::default();
        let (a, b) = (session("a"), session("b"));
        store.draft_mut(Some(&a)).text = "for a".into();
        store.add_attachment(Some(&a), meta("a1"));
        store.draft_mut(Some(&b)).text = "for b".into();
        store.clear(Some(&a));
        assert_eq!(store.draft(Some(&a)), &SessionDraft::default());
        assert_eq!(store.draft(Some(&b)).text, "for b");
    }

    #[test]
    fn a_repeated_upload_is_kept_once() {
        let mut store = DraftStore::default();
        let a = session("a");
        store.add_attachment(Some(&a), meta("x"));
        store.add_attachment(Some(&a), meta("x"));
        assert_eq!(store.attachments(Some(&a)).len(), 1);
    }

    #[test]
    fn tray_finish_and_remove_follow_the_composer_rules() {
        let mut store = DraftStore::default();
        let a = session("a");
        store.draft_mut(Some(&a)).tray.push(Entry {
            key: 1,
            name: "x.txt".into(),
            size: 3,
            status: Status::Uploading,
        });
        assert!(store.draft(Some(&a)).tray_lists(1));
        store.draft_mut(Some(&a)).finish_tray(1, Ok(meta("x")));
        assert_eq!(store.draft_mut(Some(&a)).remove_tray_entry(1), Some(AttachmentId::new("x")));
        assert!(!store.draft(Some(&a)).tray_lists(1));
    }
}
