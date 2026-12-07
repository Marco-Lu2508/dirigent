//! Question dialogs on Hermes (P3, `CO2b`): a registered dialog turns the next clarify permission request into a question
//! item. The ask policy may resolve it at once; otherwise it waits for `AnswerQuestion`, a dismissal or the timeout.
//!
//! Dialogs are matched to permission requests first in, first out: Hermes' permission request ids are made by the ACP
//! client, so a dialog cannot name its request. `AnswerQuestion` finds the open dialog by its `request_id` (or by the
//! id of its question). Without a registered dialog nothing here runs and the permission request is forwarded as
//! before. Question text and choices are untrusted: they are only copied into events, never into a command, a path or
//! a log line.
//!
//! `QuestionResolution` has no field for "defaulted" and the `QuestionResolved` event has no reason field (adding
//! either would change the golden files), so a resolution nobody gave is followed by a [`TranscriptItem::Notice`] with
//! one of the fixed texts of `ask::resolve` (`TIMEOUT_NOTICE`, `POLICY_DEFAULT_NOTICE`, `POLICY_REFUSED_NOTICE`); the
//! server writes the `defaulted` audit entry from it (CO2c/CS).

use dirigent_types::transcript::{NoticeLevel, TranscriptItem};
use dirigent_types::{
    PermissionOption, PermissionRequest, PermissionRequestId, QuestionId, QuestionRequest,
    QuestionResolution, SessionEventKind, SessionState,
};

use super::Actor;
use super::clarify::permission_choice;
use crate::DriverError;
use crate::ask::policy::AskDecision;
use crate::ask::resolve::{
    POLICY_DEFAULT_NOTICE, POLICY_REFUSED_NOTICE, TIMEOUT_NOTICE, timed_out, timeout_resolution,
};
use crate::ask::{AskDialog, AskPolicyEngine, build_dialog};

/// The dialog that waits for the user.
pub(super) struct ActiveDialog {
    /// The permission request of Hermes the dialog answers.
    pub(super) permission: PermissionRequestId,
    /// The id `AnswerQuestion` names.
    request_id: QuestionId,
    /// The one question shown.
    question: QuestionRequest,
    /// The choices Hermes offered, to map an answer back to.
    options: Vec<PermissionOption>,
    /// Clock reading when the dialog opened.
    started_ms: i64,
}

impl Actor {
    /// Registers a dialog for the next clarify permission request. Hermes asks one question per request, so a dialog
    /// of several questions (or none, or over the limits) is dropped and the request stays a permission request.
    pub(super) fn register_dialog(&mut self, request_id: QuestionId, questions: Vec<QuestionRequest>) {
        match build_dialog(request_id, questions) {
            Ok(dialog) if dialog.questions.len() == 1 => self.dialogs.push_back(dialog),
            Ok(dialog) => {
                tracing::warn!(questions = dialog.questions.len(), "Hermes clarify takes one question");
            }
            Err(error) => tracing::warn!(%error, "question dialog refused"),
        }
    }

    /// A clarify permission request arrived and a dialog is registered: shows the question, then lets the policy
    /// decide. Returns whether the session continues.
    pub(super) async fn open_dialog(&mut self, request: &PermissionRequest) -> bool {
        let Some(AskDialog { request_id, mut questions }) = self.dialogs.pop_front() else {
            return true;
        };
        let Some(question) = questions.pop() else {
            return true;
        };
        if !self.emit(SessionEventKind::ItemAdded(TranscriptItem::Question(question.clone()))).await {
            return false;
        }
        let engine = AskPolicyEngine::new(self.ask.policy);
        match engine.decide(&question, self.ask.default_option.as_deref()) {
            AskDecision::Dialog => {
                self.dialog = Some(ActiveDialog {
                    permission: request.id.clone(),
                    request_id,
                    question,
                    options: request.options.clone(),
                    started_ms: self.ask.clock.now_ms(),
                });
                self.awaiting_input = true;
                self.emit(SessionEventKind::StateChanged(SessionState::AwaitingInput)).await
            }
            AskDecision::Refuse => {
                self.auto_resolve(request, &question, QuestionResolution::Declined, POLICY_REFUSED_NOTICE)
                    .await
            }
            AskDecision::Default(option) => {
                let resolution = QuestionResolution::Answered { answers: vec![option.id] };
                self.auto_resolve(request, &question, resolution, POLICY_DEFAULT_NOTICE).await
            }
        }
    }

    /// Resolves a question the policy decided, without the user. An answer that no Hermes choice matches falls back
    /// to a decline, which is the safe side.
    async fn auto_resolve(
        &mut self,
        request: &PermissionRequest,
        question: &QuestionRequest,
        resolution: QuestionResolution,
        notice: &str,
    ) -> bool {
        let (choice, resolution) =
            if let Ok(choice) = permission_choice(question, &request.options, &resolution) {
                (choice, resolution)
            } else {
                let declined = QuestionResolution::Declined;
                (permission_choice(question, &request.options, &declined).unwrap_or(None), declined)
            };
        if self.session.answer_permission(&request.id, choice).is_err() {
            tracing::warn!("the permission answer of a policy decision was not accepted");
        }
        self.answered.insert(request.id.clone());
        self.emit_resolution(&question.id, resolution, Some(notice)).await
    }

    /// `AnswerQuestion`: resolves the open dialog. Returns the reply and whether the session continues. A reply
    /// outside the offered set, or for an unknown dialog, changes no state.
    pub(super) async fn answer_question(
        &mut self,
        request_id: &QuestionId,
        answer: QuestionResolution,
    ) -> (Result<(), DriverError>, bool) {
        let Some(dialog) = &self.dialog else {
            // No dialog: this driver has no question dialog for the request, as before.
            return (Err(DriverError::Unsupported("questions".to_owned())), true);
        };
        if request_id != &dialog.request_id && request_id != &dialog.question.id {
            return (Err(DriverError::Rejected("no open question has this id".to_owned())), true);
        }
        let choice = match permission_choice(&dialog.question, &dialog.options, &answer) {
            Ok(choice) => choice,
            Err(error) => return (Err(error), true),
        };
        let (permission, question_id) = (dialog.permission.clone(), dialog.question.id.clone());
        if self.session.answer_permission(&permission, choice).is_err() {
            return (Err(DriverError::Protocol("the permission answer was not accepted".to_owned())), true);
        }
        self.dialog = None;
        self.answered.insert(permission);
        let keep_going = self.emit_resolution(&question_id, answer, None).await;
        (Ok(()), keep_going)
    }

    /// The timeout check: past the limit on the injected clock, the dialog resolves to `Declined` (deny).
    pub(super) async fn check_dialog_timeout(&mut self) -> bool {
        let Some(dialog) = &self.dialog else {
            return true;
        };
        if !timed_out(dialog.started_ms, self.ask.clock.now_ms(), self.ask.timeout_ms) {
            return true;
        }
        let resolution = timeout_resolution();
        let choice = permission_choice(&dialog.question, &dialog.options, &resolution).unwrap_or(None);
        let (permission, question_id) = (dialog.permission.clone(), dialog.question.id.clone());
        if self.session.answer_permission(&permission, choice).is_err() {
            tracing::warn!("the permission answer of a timed-out question was not accepted");
        }
        self.dialog = None;
        self.answered.insert(permission);
        self.emit_resolution(&question_id, resolution, Some(TIMEOUT_NOTICE)).await
    }

    /// The agent side ended the permission request of the open dialog (the turn was cancelled): the dialog is
    /// dismissed.
    pub(super) async fn dismiss_dialog(&mut self) -> bool {
        let Some(dialog) = self.dialog.take() else {
            return true;
        };
        self.emit_resolution(&dialog.question.id, QuestionResolution::Cancelled, None).await
    }

    /// Emits the resolution, the marker notice for a resolution nobody gave, and the return to `Running`.
    async fn emit_resolution(
        &mut self,
        id: &QuestionId,
        resolution: QuestionResolution,
        notice: Option<&str>,
    ) -> bool {
        if !self.emit(SessionEventKind::QuestionResolved { id: id.clone(), resolution }).await {
            return false;
        }
        if let Some(text) = notice {
            let item = TranscriptItem::Notice { level: NoticeLevel::Info, text: text.to_owned() };
            if !self.emit(SessionEventKind::ItemAdded(item)).await {
                return false;
            }
        }
        if self.awaiting_input {
            self.awaiting_input = false;
            return self.emit(SessionEventKind::StateChanged(SessionState::Running)).await;
        }
        true
    }
}
