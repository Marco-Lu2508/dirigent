//! Log entries of the server. Every entry is formatted, redacted (`dirigent-redact`) and only then stored in the
//! bounded ring (P2 decision D11); nothing reaches the API unredacted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Severity of a log entry, most severe first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// An operation failed.
    Error,
    /// Something unexpected happened; the operation went on.
    Warn,
    /// A normal event worth recording.
    Info,
    /// Detail for diagnosis.
    Debug,
    /// Very fine detail.
    Trace,
}

/// One redacted log entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LogEntry {
    /// Sequence number; increases by one per entry.
    pub seq: u64,
    /// Time of the event, milliseconds since the Unix epoch.
    pub time_ms: i64,
    /// Severity.
    pub level: LogLevel,
    /// Module path or subsystem that logged the entry.
    pub target: String,
    /// Redacted message text.
    pub message: String,
    /// Structured fields, redacted; keys sorted.
    pub fields: BTreeMap<String, String>,
}

/// An event about the log ring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum LogEvent {
    /// A new entry was stored.
    Appended(LogEntry),
}
