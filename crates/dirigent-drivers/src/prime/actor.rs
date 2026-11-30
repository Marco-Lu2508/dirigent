//! The session actor: one task per Dirigent session, owning its Prime session's frames and state.

use std::ops::ControlFlow;
use std::sync::Arc;

use dirigent_prime::map::{MapState, binding, map_event};
use dirigent_prime::wire::inbound::SessionEventFrame;
use dirigent_prime::{ConnState, PrimeClient, SessionFrame};
use dirigent_types::{
    AgentBinding, AgentCapabilities, CompactionStatus, ControlKind, ControlOption, NoticeLevel, ScheduledJob,
    SessionControls, SessionEventKind, SessionState, TranscriptItem,
};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use super::attach::Opening;
use super::{Core, Launch};
use crate::SessionCommand;

/// Text of the notice shown while the driver reconnects.
pub(super) const RECONNECTING: &str = "Prime session reconnecting";

/// One Dirigent session bound to one Prime session.
pub(super) struct Actor {
    pub(super) core: Arc<Core>,
    pub(super) client: PrimeClient,
    pub(super) caps: AgentCapabilities,
    pub(super) launch: Launch,
    /// `activeSessionId` of the worker; changes on rebinding.
    pub(super) handle: String,
    pub(super) session_file: Option<String>,
    pub(super) map: MapState,
    pub(super) frames: mpsc::Receiver<SessionFrame>,
    pub(super) frames_open: bool,
    conn: watch::Receiver<ConnState>,
    conn_generation: u64,
    /// Since when the connection is gone, while the driver waits for it.
    lost: Option<Instant>,
    commands: mpsc::Receiver<SessionCommand>,
    events: mpsc::Sender<SessionEventKind>,
    /// Set when nobody reads the events any more.
    gone: bool,
    pub(super) state: SessionState,
    /// Events at or below this cursor (generation, sequence) are already folded in.
    pub(super) floor: (String, u64),
    pub(super) compacting: bool,
    pub(super) model: Option<ControlOption>,
    reasoning: Option<ControlOption>,
    last_controls: Option<SessionControls>,
    pub(super) last_heartbeat: Option<ScheduledJob>,
    last_binding: Option<AgentBinding>,
}

impl Actor {
    pub(super) fn new(
        core: Arc<Core>,
        client: PrimeClient,
        caps: AgentCapabilities,
        launch: Launch,
        commands: mpsc::Receiver<SessionCommand>,
        events: mpsc::Sender<SessionEventKind>,
    ) -> Self {
        let conn = client.state();
        let conn_generation = match *conn.borrow() {
            ConnState::Connected { generation } => generation,
            _ => 0,
        };
        let (_, frames) = mpsc::channel(1);
        Self {
            core,
            client,
            caps,
            launch,
            handle: String::new(),
            session_file: None,
            map: MapState::new(""),
            frames,
            frames_open: false,
            conn,
            conn_generation,
            lost: None,
            commands,
            events,
            gone: false,
            state: SessionState::Starting,
            floor: (String::new(), 0),
            compacting: false,
            model: None,
            reasoning: None,
            last_controls: None,
            last_heartbeat: None,
            last_binding: None,
        }
    }

    /// Opens the session, then serves commands, frames and connection changes until the session ends.
    pub(super) async fn run(mut self, opening: Opening) {
        if let Err(reason) = self.open(opening).await {
            self.fail(reason).await;
            return;
        }
        while !self.gone {
            let deadline = self.lost.map(|since| since + self.core.config.reconnect_deadline);
            let flow = tokio::select! {
                command = self.commands.recv() => {
                    if let Some(command) = command {
                        self.command(command).await
                    } else {
                        self.detach().await;
                        ControlFlow::Break(())
                    }
                },
                frame = self.frames.recv(), if self.frames_open => {
                    if let Some(frame) = frame {
                        self.frame(frame).await
                    } else {
                        self.frames_open = false;
                        ControlFlow::Continue(())
                    }
                },
                changed = self.conn.changed() => {
                    if changed.is_ok() {
                        self.conn_changed().await
                    } else {
                        self.fail("the Prime client stopped".to_owned()).await;
                        ControlFlow::Break(())
                    }
                },
                () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    let secs = self.core.config.reconnect_deadline.as_secs_f64();
                    self.fail(format!("the Prime daemon did not come back within {secs:.0} s")).await;
                    ControlFlow::Break(())
                }
            };
            if flow.is_break() {
                return;
            }
        }
        self.detach().await;
    }

    /// Stops delivery when Dirigent drops the session; the Prime session keeps running and stays resumable.
    async fn detach(&self) {
        let command = dirigent_prime::wire::Command::Detach { active_session_id: self.handle.clone() };
        let _ = self.client.request(command).await;
    }

    async fn frame(&mut self, frame: SessionFrame) -> ControlFlow<()> {
        match frame {
            SessionFrame::Event(event) => {
                self.event(*event).await;
                ControlFlow::Continue(())
            }
            SessionFrame::Binding(rebound) => {
                tracing::debug!(from = %rebound.previous_active_session_id, to = %rebound.active_session_id, "Prime session rebound");
                self.handle = rebound.active_session_id;
                if rebound.session_file.is_some() {
                    self.session_file = rebound.session_file;
                }
                self.reattach().await
            }
            SessionFrame::Closed(closed) if matches!(closed.reason.as_str(), "killed" | "completed") => {
                self.closed().await;
                ControlFlow::Break(())
            }
            SessionFrame::Closed(_) | SessionFrame::Replaced(_) | SessionFrame::Resynced(_) => {
                self.notice(NoticeLevel::Warning, RECONNECTING.to_owned()).await;
                self.reattach().await
            }
            SessionFrame::Lagged => self.reattach().await,
            _ => ControlFlow::Continue(()),
        }
    }

    /// Maps one live event, unless it is at or below what the last snapshot already holds.
    pub(super) async fn event(&mut self, frame: SessionEventFrame) {
        let cursor = &frame.meta.cursor;
        let sequence = frame.meta.sequence.max(cursor.sequence);
        if cursor.generation == self.floor.0 && sequence <= self.floor.1 {
            return;
        }
        self.floor = (cursor.generation.clone(), sequence);
        self.map.note_cursor(cursor);
        let out = map_event(&mut self.map, &frame.event);
        self.emit_all(out).await;
    }

    /// Re-attaches after a gap on a working connection. A connection loss is left to `conn_changed`.
    async fn reattach(&mut self) -> ControlFlow<()> {
        match self.attach(false).await {
            Ok(()) => ControlFlow::Continue(()),
            Err(error) if super::commands::is_lost(&error) => {
                self.mark_lost().await;
                ControlFlow::Continue(())
            }
            Err(error) => {
                self.fail(format!("cannot re-attach to the Prime session: {error}")).await;
                ControlFlow::Break(())
            }
        }
    }

    async fn conn_changed(&mut self) -> ControlFlow<()> {
        let state = *self.conn.borrow_and_update();
        match state {
            ConnState::Lost { .. } => self.mark_lost().await,
            ConnState::Connected { generation } if generation != self.conn_generation => {
                // A quick reconnect can hide the loss from the watch; report it all the same.
                self.mark_lost().await;
                self.conn_generation = generation;
                let flow = self.reattach().await;
                if flow.is_continue() && self.conn_generation == generation {
                    self.lost = None;
                }
                return flow;
            }
            _ => {}
        }
        ControlFlow::Continue(())
    }

    async fn mark_lost(&mut self) {
        if self.lost.is_none() {
            self.lost = Some(Instant::now());
            self.notice(NoticeLevel::Warning, RECONNECTING.to_owned()).await;
        }
    }

    /// `StateChanged(Closed)` and `Closed`; the event channel ends with the actor.
    pub(super) async fn closed(&mut self) {
        self.emit(SessionEventKind::StateChanged(SessionState::Closed)).await;
        self.emit(SessionEventKind::Closed).await;
    }

    /// `Notice(Error)` and `Failed`; the event channel ends with the actor.
    pub(super) async fn fail(&mut self, reason: String) {
        self.notice(NoticeLevel::Error, reason.clone()).await;
        self.emit(SessionEventKind::StateChanged(SessionState::Failed { reason })).await;
    }

    pub(super) async fn notice(&mut self, level: NoticeLevel, text: String) {
        self.emit(SessionEventKind::ItemAdded(TranscriptItem::Notice { level, text })).await;
    }

    /// The current binding, emitted when it changed.
    pub(super) async fn emit_binding(&mut self) {
        let bound = binding(&self.map, &self.handle, self.session_file.as_deref());
        if self.last_binding.as_ref() != Some(&bound) {
            self.last_binding = Some(bound.clone());
            self.emit(SessionEventKind::AgentBound(bound)).await;
        }
    }

    /// The current controls (model and reasoning), emitted when they changed.
    pub(super) async fn emit_controls(&mut self) {
        let options: Vec<ControlOption> = self.model.iter().chain(self.reasoning.iter()).cloned().collect();
        let controls = SessionControls { options };
        if controls.options.is_empty() || self.last_controls.as_ref() == Some(&controls) {
            return;
        }
        self.last_controls = Some(controls.clone());
        self.emit(SessionEventKind::ControlsChanged(controls)).await;
    }

    /// Emits mapped events with the driver's own additions: the binding before every `TurnEnded`, merged
    /// controls, and the compaction flag.
    pub(super) async fn emit_all(&mut self, events: Vec<SessionEventKind>) {
        for event in events {
            match event {
                SessionEventKind::TurnEnded { .. } => {
                    self.emit_binding().await;
                    self.emit(event).await;
                }
                SessionEventKind::ControlsChanged(controls) => {
                    if let Some(option) =
                        controls.options.into_iter().find(|o| o.kind == ControlKind::Reasoning)
                    {
                        self.reasoning = Some(option);
                    }
                    self.emit_controls().await;
                }
                SessionEventKind::ItemAdded(TranscriptItem::Compaction(ref c)) => {
                    self.compacting = c.status == CompactionStatus::InProgress;
                    self.emit(event).await;
                }
                other => self.emit(other).await,
            }
        }
    }

    /// Sends one event, tracking the state it sets.
    pub(super) async fn emit(&mut self, event: SessionEventKind) {
        if let SessionEventKind::StateChanged(state) = &event {
            self.state = state.clone();
        }
        if self.events.send(event).await.is_err() {
            self.gone = true;
        }
    }
}
