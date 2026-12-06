//! Session envelope writer and reader (P2 chat extras, CX6, acceptance tests 1 to 7 and a malformed-input table).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{Cursor, Read};

use dirigent_history::export::envelope::{Envelope, MAX_ENVELOPE_BYTES, read_envelope, write_envelope};
use dirigent_types::{ImportError, MessageId, NoticeLevel, Transcript, TranscriptItem};

const EXPORTED_AT_A: &str = "2026-01-01T00:00:00Z";
const EXPORTED_AT_B: &str = "2026-02-02T12:34:56Z";

fn sample_envelope(exported_at: &str) -> Envelope {
    let mut transcript = Transcript::new();
    transcript.items.push(TranscriptItem::UserMessage {
        id: MessageId("m1".to_owned()),
        text: "Summarise the README".to_owned(),
        attachments: Vec::new(),
    });
    transcript.items.push(TranscriptItem::AgentMessage {
        id: MessageId("m2".to_owned()),
        text: "The README describes the build steps.".to_owned(),
    });
    transcript
        .items
        .push(TranscriptItem::Notice { level: NoticeLevel::Info, text: "Turn complete".to_owned() });
    Envelope {
        source_agent: "fixture-agent".to_owned(),
        title: "Fixture session".to_owned(),
        exported_at: exported_at.to_owned(),
        natives: vec![Some("{\"native\":1}".to_owned()), None, None],
        transcript,
    }
}

/// Removes the header's `exported_at` line, the one field that changes between two exports of one session.
fn without_exported_at(bytes: &[u8]) -> Vec<u8> {
    let text = std::str::from_utf8(bytes).expect("utf-8 envelope");
    let mut lines = text.split_inclusive('\n');
    let header = lines.next().expect("header line");
    let mut header_value: serde_json::Value = serde_json::from_str(header.trim_end()).expect("header json");
    let object = header_value.as_object_mut().expect("header object");
    assert!(object.remove("exported_at").is_some(), "header carries exported_at");
    let mut out = serde_json::to_string(&header_value).expect("header without exported_at");
    out.push('\n');
    for line in lines {
        out.push_str(line);
    }
    out.into_bytes()
}

fn header_line(bytes: &[u8]) -> String {
    String::from_utf8(bytes.split(|&b| b == b'\n').next().unwrap_or_default().to_vec()).expect("utf-8")
}

fn lines_of(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec()).expect("utf-8").lines().map(str::to_owned).collect()
}

fn replace_line(bytes: &[u8], index: usize, replacement: &str) -> Vec<u8> {
    let mut lines = lines_of(bytes);
    replacement.clone_into(&mut lines[index - 1]);
    let mut out = lines.join("\n");
    out.push('\n');
    out.into_bytes()
}

fn read(bytes: &[u8]) -> Result<Envelope, ImportError> {
    read_envelope(Cursor::new(bytes))
}

// Test 1: a three-record transcript reads back equal.
#[test]
fn three_records_read_back_equal() {
    let envelope = sample_envelope(EXPORTED_AT_A);
    let bytes = write_envelope(&envelope).expect("write");
    let back = read(&bytes).expect("read");
    assert_eq!(back, envelope);
    assert_eq!(back.transcript.items.len(), 3);
}

// Test 2: export A, import, export B; A and B agree once exported_at is removed.
#[test]
fn round_trip_bytes_match_without_exported_at() {
    let bytes_a = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write A");
    let imported = read(&bytes_a).expect("read");
    let bytes_b =
        write_envelope(&Envelope { exported_at: EXPORTED_AT_B.to_owned(), ..imported }).expect("write B");
    assert_ne!(bytes_a, bytes_b, "the exported_at line differs between the exports");
    assert_eq!(without_exported_at(&bytes_a), without_exported_at(&bytes_b));
}

// Test 3: a first line without dirigent_export is not an envelope.
#[test]
fn first_line_without_key_is_not_envelope() {
    let bytes = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write");
    let replaced = replace_line(&bytes, 1, r#"{"source_agent":"x","title":"t","exported_at":"e"}"#);
    assert_eq!(read(&replaced), Err(ImportError::NotEnvelope));
}

// Test 4: version 2 is reported as unsupported.
#[test]
fn version_two_is_unsupported() {
    let bytes = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write");
    let header = header_line(&bytes).replacen("\"dirigent_export\":1", "\"dirigent_export\":2", 1);
    let replaced = replace_line(&bytes, 1, &header);
    assert_eq!(read(&replaced), Err(ImportError::UnsupportedVersion(2)));
}

// Test 5: a bad line 4 is reported with its number.
#[test]
fn bad_line_four_is_malformed() {
    let bytes = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write");
    let replaced = replace_line(&bytes, 4, "{bad json");
    assert_eq!(read(&replaced), Err(ImportError::Malformed { line: 4 }));
}

// Test 6: an unknown field on a record is ignored.
#[test]
fn unknown_record_field_is_ignored() {
    let envelope = sample_envelope(EXPORTED_AT_A);
    let bytes = write_envelope(&envelope).expect("write");
    let record = lines_of(&bytes)[1].clone();
    let with_extra = record.replacen('{', "{\"x\":1,", 1);
    let replaced = replace_line(&bytes, 2, &with_extra);
    assert_eq!(read(&replaced).expect("read"), envelope);
}

// Test 7: 64 MiB + 1 byte is refused as TooLarge before any parse.
#[test]
fn input_over_cap_is_too_large_before_parse() {
    // Not JSON at all: if the reader parsed first it would report NotEnvelope instead.
    let oversize = std::io::repeat(b'x').take(MAX_ENVELOPE_BYTES + 1);
    assert_eq!(read_envelope(oversize), Err(ImportError::TooLarge));
}

#[test]
fn input_at_cap_is_not_too_large() {
    // Exactly 64 MiB of non-JSON: passes the size check and fails as NotEnvelope.
    let at_cap = std::io::repeat(b'x').take(MAX_ENVELOPE_BYTES);
    assert_eq!(read_envelope(at_cap), Err(ImportError::NotEnvelope));
}

// Malformed-input table: each entry must return an error and must not panic.
#[test]
fn malformed_input_table_returns_errors() {
    let good = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write");
    let good_lines = lines_of(&good);
    let deep_nesting = format!("{}{}", "[".repeat(5000), "]".repeat(5000));
    let cases: Vec<(&str, Vec<u8>, ImportError)> = vec![
        ("empty input", Vec::new(), ImportError::NotEnvelope),
        ("only a newline", b"\n".to_vec(), ImportError::NotEnvelope),
        ("header is an array", b"[1,2]\n".to_vec(), ImportError::NotEnvelope),
        ("header is not json", b"header\n".to_vec(), ImportError::NotEnvelope),
        ("version is a string", b"{\"dirigent_export\":\"1\"}\n".to_vec(), ImportError::NotEnvelope),
        ("version is negative", b"{\"dirigent_export\":-1}\n".to_vec(), ImportError::NotEnvelope),
        (
            "header missing a field",
            b"{\"dirigent_export\":1,\"source_agent\":\"a\",\"title\":\"t\"}\n".to_vec(),
            ImportError::Malformed { line: 1 },
        ),
        ("blank line in the middle", replace_line(&good, 2, ""), ImportError::Malformed { line: 2 }),
        ("sequence out of order", replace_line(&good, 3, &good_lines[1]), ImportError::Malformed { line: 3 }),
        (
            "unknown record kind",
            replace_line(&good, 2, &good_lines[1].replacen("\"kind\":\"item\"", "\"kind\":\"other\"", 1)),
            ImportError::Malformed { line: 2 },
        ),
        (
            "record without payload",
            replace_line(&good, 2, "{\"seq\":1,\"kind\":\"item\"}"),
            ImportError::Malformed { line: 2 },
        ),
        ("record is a string", replace_line(&good, 2, "\"record\""), ImportError::Malformed { line: 2 }),
        (
            "deep nesting in a record",
            replace_line(&good, 2, &format!("{{\"seq\":1,\"kind\":\"item\",\"payload\":{deep_nesting}}}")),
            ImportError::Malformed { line: 2 },
        ),
        (
            "native is not a string",
            replace_line(&good, 2, &good_lines[1].replacen("\"native\":", "\"native\":1,\"x\":", 1)),
            ImportError::Malformed { line: 2 },
        ),
    ];
    for (name, bytes, expected) in cases {
        assert_eq!(read(&bytes), Err(expected), "case: {name}");
    }
}

// The reader consumes the input through Read; a failing reader is reported, not panicked on.
struct Failing;

impl Read for Failing {
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("broken pipe"))
    }
}

#[test]
fn failing_reader_is_malformed_not_panic() {
    assert_eq!(read_envelope(Failing), Err(ImportError::Malformed { line: 1 }));
}

// The envelope file leaves the machine: the header holds only the four documented keys.
#[test]
fn header_has_only_the_documented_keys() {
    let bytes = write_envelope(&sample_envelope(EXPORTED_AT_A)).expect("write");
    let value: serde_json::Value = serde_json::from_str(&header_line(&bytes)).expect("header json");
    let mut keys: Vec<&str> = value.as_object().expect("object").keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["dirigent_export", "exported_at", "source_agent", "title"]);
}
