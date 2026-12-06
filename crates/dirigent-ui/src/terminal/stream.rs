//! Reducer of the terminal stream connection: connect with `since`, resume after the last applied sequence number, fetch a
//! snapshot on a gap, and reconnect with backoff when the socket closes. The browser glue feeds events in and runs the
//! returned actions; no `web_sys` call lives here, so every transition is tested natively.

use std::time::Duration;

use crate::backoff::Backoff;

/// Where the connection stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// No connection requested yet.
    Idle,
    /// A socket is being opened.
    Connecting,
    /// The socket is open and frames are applied.
    Open,
    /// A gap was seen; the snapshot request is in flight and frames are not trusted until it lands.
    Resyncing,
    /// The socket closed; a reconnect is scheduled.
    Retrying,
}

/// Something that happened to the connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamEvent {
    /// The caller asks for the stream to be opened.
    Start,
    /// The socket opened.
    Opened,
    /// A frame with this sequence number arrived and was applied.
    Frame {
        /// Sequence number of the applied frame.
        seq: u64,
    },
    /// A frame did not follow the last applied one.
    Gap,
    /// A snapshot at this sequence number was applied.
    Snapshot {
        /// Sequence number of the snapshot.
        seq: u64,
    },
    /// The socket closed or failed.
    Closed,
    /// The reconnect timer fired.
    RetryTimer,
}

/// What the glue must do after an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamAction {
    /// Nothing.
    None,
    /// Open the socket on the terminal stream with `since` set to this sequence number.
    Connect {
        /// Last applied sequence number; the server resumes after it.
        since: u64,
    },
    /// Fetch the snapshot of the terminal over HTTP.
    FetchSnapshot,
    /// Call [`StreamEvent::RetryTimer`] after this delay.
    Retry(Duration),
}

/// State of one terminal connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamState {
    /// Where the connection stands.
    pub phase: Phase,
    /// Last applied sequence number; `0` before the first frame or snapshot.
    pub last_seq: u64,
    backoff: Backoff,
}

impl Default for StreamState {
    fn default() -> Self {
        Self { phase: Phase::Idle, last_seq: 0, backoff: Backoff::new() }
    }
}

impl StreamState {
    /// Applies one event and returns the action the glue must run.
    pub fn apply(&mut self, event: StreamEvent) -> StreamAction {
        match event {
            StreamEvent::Start if self.phase == Phase::Idle || self.phase == Phase::Retrying => {
                self.phase = Phase::Connecting;
                StreamAction::Connect { since: self.last_seq }
            }
            StreamEvent::Opened => {
                self.phase = Phase::Open;
                self.backoff.reset();
                StreamAction::None
            }
            StreamEvent::Frame { seq } => {
                self.last_seq = seq;
                StreamAction::None
            }
            StreamEvent::Gap => {
                self.phase = Phase::Resyncing;
                StreamAction::FetchSnapshot
            }
            StreamEvent::Snapshot { seq } => {
                self.last_seq = seq;
                if self.phase == Phase::Resyncing {
                    self.phase = Phase::Open;
                }
                StreamAction::None
            }
            StreamEvent::Closed => {
                self.phase = Phase::Retrying;
                StreamAction::Retry(self.backoff.next_delay())
            }
            StreamEvent::RetryTimer if self.phase == Phase::Retrying => {
                self.phase = Phase::Connecting;
                StreamAction::Connect { since: self.last_seq }
            }
            StreamEvent::Start | StreamEvent::RetryTimer => StreamAction::None,
        }
    }
}
