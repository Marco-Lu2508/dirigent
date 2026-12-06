//! Session envelope: the JSON Lines file that carries a transcript out of the machine (P2 chat extras, CX6).
//!
//! Line 1 is the header `{"dirigent_export":1,"source_agent":...,"title":...,"exported_at":...}`. Every following
//! line is one transcript record `{"seq":N,"kind":"item","payload":<item>,"native":"<agent record>"}`, where
//! `native` is optional and holds the agent's own record verbatim as a string.
//!
//! The writer serialises only the fields of [`Envelope`]. The reader treats its input as untrusted: it enforces
//! [`MAX_ENVELOPE_BYTES`] before parsing, checks the version first, parses each line strictly and bounds nesting by
//! `serde_json`'s recursion limit.

use std::io::Read;

use dirigent_types::{ImportError, Transcript, TranscriptItem};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Largest envelope the reader accepts, in bytes (64 MiB).
pub const MAX_ENVELOPE_BYTES: u64 = 64 * 1024 * 1024;

/// The envelope version this build writes and reads.
pub const ENVELOPE_VERSION: u32 = 1;

/// The record kind of a transcript item; the only kind version 1 defines.
const KIND_ITEM: &str = "item";

/// A session envelope: the header fields, the transcript and the agents' native records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    /// Name of the agent the session came from.
    pub source_agent: String,
    /// Title of the session.
    pub title: String,
    /// Export time, as the caller formats it. It is the only header field that changes between exports of one
    /// session.
    pub exported_at: String,
    /// The transcript items in display order.
    pub transcript: Transcript,
    /// One entry per item, same order: the agent's native record, verbatim, when the driver supplied it. Missing
    /// entries count as `None`.
    pub natives: Vec<Option<String>>,
}

/// Header line as read; the writer builds the same shape from an [`Envelope`].
#[derive(Debug, Serialize, Deserialize)]
struct Header {
    dirigent_export: u32,
    source_agent: String,
    title: String,
    exported_at: String,
}

/// Record line as read. Unknown fields are ignored.
#[derive(Debug, Deserialize)]
struct Record {
    seq: u64,
    kind: String,
    payload: TranscriptItem,
    #[serde(default)]
    native: Option<String>,
}

/// Record line as written; borrows the item so the writer does not copy the transcript.
#[derive(Serialize)]
struct RecordOut<'a> {
    seq: u64,
    kind: &'static str,
    payload: &'a TranscriptItem,
    #[serde(skip_serializing_if = "Option::is_none")]
    native: Option<&'a str>,
}

/// Writes `envelope` as JSON Lines: the header, then one record per transcript item, each line ending in `\n`.
///
/// # Errors
/// Returns the serde error when a line cannot be serialised; the types of this crate always serialise.
pub fn write_envelope(envelope: &Envelope) -> Result<Vec<u8>, serde_json::Error> {
    let header = Header {
        dirigent_export: ENVELOPE_VERSION,
        source_agent: envelope.source_agent.clone(),
        title: envelope.title.clone(),
        exported_at: envelope.exported_at.clone(),
    };
    let mut out = Vec::new();
    serde_json::to_writer(&mut out, &header)?;
    out.push(b'\n');
    for (seq, item) in (1_u64..).zip(&envelope.transcript.items) {
        let index = usize::try_from(seq - 1).unwrap_or(usize::MAX);
        let record = RecordOut {
            seq,
            kind: KIND_ITEM,
            payload: item,
            native: envelope.natives.get(index).and_then(|native| native.as_deref()),
        };
        serde_json::to_writer(&mut out, &record)?;
        out.push(b'\n');
    }
    Ok(out)
}

/// Reads an envelope from `input`.
///
/// The input is read up to [`MAX_ENVELOPE_BYTES`] + 1 bytes; a longer input returns [`ImportError::TooLarge`]
/// before any line is parsed. Read failures are reported as [`ImportError::Malformed`] at line 1, because the
/// error type has no I/O variant.
///
/// # Errors
/// - [`ImportError::TooLarge`] when the input is larger than 64 MiB.
/// - [`ImportError::NotEnvelope`] when the first line is not a JSON object with a `dirigent_export` key (also for
///   an empty input).
/// - [`ImportError::UnsupportedVersion`] when `dirigent_export` is not [`ENVELOPE_VERSION`].
/// - [`ImportError::Malformed`] with the 1-based line number of the first line that does not parse, has a wrong
///   kind or sequence number, or breaks the header or record shape.
pub fn read_envelope(input: impl Read) -> Result<Envelope, ImportError> {
    let bytes = read_bounded(input)?;
    parse_envelope(&bytes)
}

/// Reads at most one byte past the cap, so an oversize input is detected without buffering it whole.
fn read_bounded(input: impl Read) -> Result<Vec<u8>, ImportError> {
    let mut bytes = Vec::new();
    input
        .take(MAX_ENVELOPE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ImportError::Malformed { line: 1 })?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_ENVELOPE_BYTES {
        return Err(ImportError::TooLarge);
    }
    Ok(bytes)
}

fn parse_envelope(bytes: &[u8]) -> Result<Envelope, ImportError> {
    // A single trailing newline ends the last line; any other empty line is malformed.
    let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let mut lines = body.split(|&byte| byte == b'\n');
    let header_line = lines.next().ok_or(ImportError::NotEnvelope)?;
    let header = parse_header(header_line)?;

    let mut transcript = Transcript::new();
    let mut natives = Vec::new();
    for (seq, (line_no, line)) in (1_u64..).zip((2_usize..).zip(lines)) {
        let record: Record =
            serde_json::from_slice(line).map_err(|_| ImportError::Malformed { line: line_no })?;
        if record.seq != seq || record.kind != KIND_ITEM {
            return Err(ImportError::Malformed { line: line_no });
        }
        transcript.items.push(record.payload);
        natives.push(record.native);
    }

    Ok(Envelope {
        source_agent: header.source_agent,
        title: header.title,
        exported_at: header.exported_at,
        transcript,
        natives,
    })
}

/// Checks the header's key and version before its shape, so a different version reports its own error.
fn parse_header(line: &[u8]) -> Result<Header, ImportError> {
    let value: Value = serde_json::from_slice(line).map_err(|_| ImportError::NotEnvelope)?;
    let Value::Object(fields) = &value else {
        return Err(ImportError::NotEnvelope);
    };
    let version = fields.get("dirigent_export").and_then(Value::as_u64).ok_or(ImportError::NotEnvelope)?;
    if version != u64::from(ENVELOPE_VERSION) {
        return Err(ImportError::UnsupportedVersion(u32::try_from(version).unwrap_or(u32::MAX)));
    }
    serde_json::from_value(value).map_err(|_| ImportError::Malformed { line: 1 })
}
