//! Pure state of the ask-user dialog (CO11): the questions agents asked, keyed by `QuestionId`. `apply` folds
//! `QuestionAsked` and `QuestionResolved` into it. There is no timer: a question stays open until the server says it
//! is resolved, and a local click (answer, decline, dismiss) only marks the request as "sending", never as closed.
#![allow(dead_code)] // Some accessors are read by the dialog only on wasm32 builds.

use std::collections::HashMap;
use std::fmt::Write;

use dirigent_protocol::api::QuestionAnswerRequest;
use dirigent_protocol::routes;
use dirigent_types::{
    OrchEvent, QuestionId, QuestionKind, QuestionRequest, QuestionResolution, SessionId, TaskId,
    TranscriptItem,
};

/// Most requests one dialog shows; further requests of the session wait for the next dialog.
pub const MAX_REQUESTS: usize = 4;
/// Most options one request shows (the server enforces the same limit).
pub const MAX_OPTIONS: usize = 6;
/// Resolved requests kept so a repeated `QuestionAsked` is not reopened.
const KEEP_RESOLVED: usize = 32;
/// Resolutions that arrived before their `QuestionAsked`.
const KEEP_EARLY: usize = 64;

/// Which route answers a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerRoute {
    /// The interactive-session route.
    Session,
    /// `POST /api/v1/tasks/{id}/answer` of a task-owned session.
    Task(TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    session: SessionId,
    request: QuestionRequest,
    group: u64,
    resolved: Option<QuestionResolution>,
    sending: bool,
}

/// One request of the dialog as the view shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestView {
    /// The question.
    pub id: QuestionId,
    /// The question text (untrusted: render as a text node).
    pub prompt: String,
    /// The expected answer.
    pub kind: QuestionKind,
    /// Options as `(id, label)`, at most [`MAX_OPTIONS`]. Empty for a free-text question.
    pub options: Vec<(String, String)>,
    /// Several options may be picked.
    pub multi: bool,
    /// Still waiting for the server's `QuestionResolved`.
    pub open: bool,
    /// An answer was sent and the server has not confirmed yet.
    pub sending: bool,
    /// How it was resolved, once the server said so.
    pub outcome: Option<QuestionResolution>,
}

/// The dialog of one session: 1 to [`MAX_REQUESTS`] requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogView {
    /// The session that asked.
    pub session: SessionId,
    /// The requests, in the order they were asked.
    pub requests: Vec<RequestView>,
}

impl DialogView {
    /// Drops the requests the transcript already renders as its own question item (no double dialog).
    pub fn without_transcript_questions(&mut self, items: &[TranscriptItem]) {
        self.requests
            .retain(|r| !items.iter().any(|i| matches!(i, TranscriptItem::Question(q) if q.id == r.id)));
    }
}

/// The ask-user state of the whole UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AskState {
    entries: Vec<Entry>,
    early: Vec<(QuestionId, QuestionResolution)>,
    tasks: HashMap<SessionId, TaskId>,
}

impl AskState {
    /// Folds one orchestration event; events of other kinds are ignored.
    pub fn apply(&mut self, event: &OrchEvent) {
        match event {
            OrchEvent::QuestionAsked { session, request } => self.asked(session, request),
            OrchEvent::QuestionResolved { request, resolution, .. } => self.resolved(request, resolution),
            _ => {}
        }
    }

    fn asked(&mut self, session: &SessionId, request: &QuestionRequest) {
        if self.entries.iter().any(|e| e.request.id == request.id) {
            return;
        }
        let group = self.group_for(session);
        let early = self.early.iter().position(|(id, _)| *id == request.id).map(|p| self.early.remove(p).1);
        let resolved = early.or_else(|| request.resolution.clone());
        self.entries.push(Entry {
            session: session.clone(),
            request: request.clone(),
            group,
            resolved,
            sending: false,
        });
        self.trim();
    }

    fn resolved(&mut self, id: &QuestionId, resolution: &QuestionResolution) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.request.id == *id) {
            entry.resolved.get_or_insert_with(|| resolution.clone());
            entry.sending = false;
        } else {
            self.early.push((id.clone(), resolution.clone()));
            if self.early.len() > KEEP_EARLY {
                self.early.remove(0);
            }
        }
    }

    /// The dialog group a new request of `session` joins: the newest group while it still has an open request and room.
    fn group_for(&self, session: &SessionId) -> u64 {
        let mine = || self.entries.iter().filter(|e| &e.session == session);
        let Some(last) = mine().map(|e| e.group).max() else { return 0 };
        let in_group = || mine().filter(|e| e.group == last);
        if in_group().any(|e| e.resolved.is_none()) && in_group().count() < MAX_REQUESTS {
            last
        } else {
            last + 1
        }
    }

    fn trim(&mut self) {
        while self.entries.iter().filter(|e| e.resolved.is_some()).count() > KEEP_RESOLVED {
            let closed = |e: &Entry| {
                e.resolved.is_some()
                    && !self
                        .entries
                        .iter()
                        .any(|o| o.session == e.session && o.group == e.group && o.resolved.is_none())
            };
            match self.entries.iter().position(closed) {
                Some(pos) => {
                    self.entries.remove(pos);
                }
                None => break,
            }
        }
    }

    /// The dialog of `session`: its oldest group that still has an open request. `None` when nothing is open, so the
    /// dialog closes exactly when the server resolved every request of the group.
    #[must_use]
    pub fn dialog_for(&self, session: &SessionId) -> Option<DialogView> {
        let mine = || self.entries.iter().filter(|e| &e.session == session);
        let group = mine().filter(|e| e.resolved.is_none()).map(|e| e.group).min()?;
        let requests = mine().filter(|e| e.group == group).map(request_view).collect();
        Some(DialogView { session: session.clone(), requests })
    }

    /// Sessions that have an open request, in the order they first asked.
    #[must_use]
    pub fn open_sessions(&self) -> Vec<SessionId> {
        let mut out: Vec<SessionId> = Vec::new();
        for entry in self.entries.iter().filter(|e| e.resolved.is_none()) {
            if !out.contains(&entry.session) {
                out.push(entry.session.clone());
            }
        }
        out
    }

    /// Marks a request as being answered. `false` when it is unknown, already resolved or already being answered, so
    /// the caller must not send a second answer.
    pub fn begin_send(&mut self, id: &QuestionId) -> bool {
        match self.entries.iter_mut().find(|e| e.request.id == *id && e.resolved.is_none() && !e.sending) {
            Some(entry) => {
                entry.sending = true;
                true
            }
            None => false,
        }
    }

    /// The send failed: the request can be answered again.
    pub fn send_failed(&mut self, id: &QuestionId) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.request.id == *id) {
            entry.sending = false;
        }
    }

    /// The user clicked Dismiss: returns the requests to send, each with the `Cancelled` resolution (the wire's
    /// "dismissed"). Nothing is closed here; the dialog closes when `QuestionResolved` arrives.
    pub fn dismiss(&mut self, session: &SessionId) -> Vec<(QuestionId, QuestionResolution)> {
        let ids: Vec<QuestionId> = self
            .dialog_for(session)
            .map_or_else(Vec::new, |d| d.requests.into_iter().filter(|r| r.open).map(|r| r.id).collect());
        ids.into_iter()
            .filter(|id| self.begin_send(id))
            .map(|id| (id, QuestionResolution::Cancelled))
            .collect()
    }

    /// Records that `session` belongs to `task`, so its answers go to the task route.
    pub fn link_task(&mut self, session: SessionId, task: TaskId) {
        self.tasks.insert(session, task);
    }

    /// Forgets the link of `session` (used when the task route refused the guessed link with 404).
    pub fn unlink_task(&mut self, session: &SessionId) {
        self.tasks.remove(session);
    }

    /// Whether a request with `id` is known at all (open, sending or resolved). The transcript question
    /// dialog answers from the transcript item, which can precede the folded `QuestionAsked` event.
    #[must_use]
    pub fn has_entry(&self, id: &QuestionId) -> bool {
        self.entries.iter().any(|e| &e.request.id == id)
    }

    /// Links `session` to the task whose run directory its `cwd` is, when that task is among `known`
    /// (or `known` is empty because the board was never loaded — the server validates the link at answer
    /// time and the caller falls back to the session route on a 404). Returns whether a link was made.
    pub fn link_from_cwd(&mut self, session: SessionId, cwd: &str, known: &[TaskId]) -> bool {
        let Some(task) = task_id_from_cwd(cwd) else { return false };
        if !known.is_empty() && !known.contains(&task) {
            return false;
        }
        self.link_task(session, task);
        true
    }

    /// The route that answers questions of `session`.
    #[must_use]
    pub fn route_for(&self, session: &SessionId) -> AnswerRoute {
        self.tasks.get(session).map_or(AnswerRoute::Session, |task| AnswerRoute::Task(task.clone()))
    }
}

fn request_view(entry: &Entry) -> RequestView {
    let (options, multi) = match &entry.request.kind {
        QuestionKind::Text => (Vec::new(), false),
        QuestionKind::Choice { options, multi } => {
            (options.iter().take(MAX_OPTIONS).map(|o| (o.id.clone(), o.name.clone())).collect(), *multi)
        }
    };
    RequestView {
        id: entry.request.id.clone(),
        prompt: entry.request.message.clone(),
        kind: entry.request.kind.clone(),
        options,
        multi,
        open: entry.resolved.is_none(),
        sending: entry.sending && entry.resolved.is_none(),
        outcome: entry.resolved.clone(),
    }
}

/// The path and body of an answer on `route`.
#[must_use]
pub fn answer_request(
    route: &AnswerRoute,
    session: &SessionId,
    request: &QuestionId,
    answer: QuestionResolution,
) -> (String, QuestionAnswerRequest) {
    let body = QuestionAnswerRequest { session_id: session.clone(), request_id: request.clone(), answer };
    match route {
        AnswerRoute::Session => (routes::ANSWER_QUESTION.to_owned(), body),
        AnswerRoute::Task(task) => (routes::TASK_ANSWER.replace("{id}", &path_segment(task.as_str())), body),
    }
}

/// The task of a task-run session's working directory. The server runs each task session in
/// `<home>/tasks/<task_id>/<run_id>` (see `task_worktree_path` in the scheduler), so the segment after
/// `tasks` is the task id. Both following segments must be plain id components; anything else is not a
/// task directory.
#[must_use]
pub fn task_id_from_cwd(cwd: &str) -> Option<TaskId> {
    let segments: Vec<&str> = cwd.split('/').collect();
    let at = segments.iter().position(|segment| *segment == "tasks")?;
    let task = segments.get(at + 1)?;
    let run = segments.get(at + 2)?;
    let component = |text: &str| {
        !text.is_empty()
            && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    (component(task) && component(run)).then(|| TaskId::new(*task))
}

/// Percent-encodes everything but unreserved characters, so an id cannot change the path.
fn path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// The `Idempotency-Key` of one click: unique per click, visible ASCII, well under the server's 128 byte limit.
#[must_use]
pub fn idempotency_key(now_ms: i64, counter: u64) -> String {
    format!("dirigent-ui-{now_ms}-{counter}")
}
