//! Acceptance tests of the protobuf wire-format reader (H1): hand-encoded messages decode to their fields, every
//! prefix and pseudo-random byte string decodes or fails without panicking, and an over-long varint is an error.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use dirigent_history::proto::{ProtoError, Reader, Value, all_bytes, first_bytes, first_str, first_varint};

/// Test encoder: appends a varint.
fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn put_key(out: &mut Vec<u8>, field: u32, wire_type: u64) {
    put_varint(out, (u64::from(field) << 3) | wire_type);
}

fn put_varint_field(out: &mut Vec<u8>, field: u32, value: u64) {
    put_key(out, field, 0);
    put_varint(out, value);
}

fn put_bytes_field(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    put_key(out, field, 2);
    put_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// A message that uses every wire type, a nested message, and a repeated field.
fn sample_message() -> Vec<u8> {
    let mut inner = Vec::new();
    put_bytes_field(&mut inner, 1, b"nested title");
    put_varint_field(&mut inner, 2, 300);

    let mut out = Vec::new();
    put_varint_field(&mut out, 1, 42);
    put_bytes_field(&mut out, 2, &inner);
    put_bytes_field(&mut out, 3, b"first");
    put_bytes_field(&mut out, 3, b"second");
    put_key(&mut out, 4, 1);
    out.extend_from_slice(&7u64.to_le_bytes());
    put_key(&mut out, 5, 5);
    out.extend_from_slice(&9u32.to_le_bytes());
    out
}

/// Test 4: nested, repeated and every-wire-type fields decode to the expected values.
#[test]
fn hand_encoded_messages_decode_to_their_fields() {
    let message = sample_message();

    assert_eq!(first_varint(&message, 1), Some(42));
    let nested = first_bytes(&message, 2).expect("field 2 is a message");
    assert_eq!(first_str(nested, 1), Some("nested title"));
    assert_eq!(first_varint(nested, 2), Some(300));

    let repeated: Vec<&[u8]> = all_bytes(&message, 3).collect();
    assert_eq!(repeated, vec![b"first".as_slice(), b"second".as_slice()]);

    let mut reader = Reader::new(&message);
    let mut seen = Vec::new();
    while let Some(item) = reader.next_field() {
        seen.push(item.unwrap().1);
    }
    // Fields in order: 1 varint, 2 message, 3 string, 3 string, 4 fixed64, 5 fixed32.
    assert_eq!(seen.len(), 6);
    assert!(matches!(seen[4], Value::Fixed64(7)));
    assert!(matches!(seen[5], Value::Fixed32(9)));
}

/// Test 5a: every prefix of a valid message decodes or fails, never panics.
#[test]
fn every_prefix_decodes_or_fails_without_panicking() {
    let message = sample_message();
    for end in 0..=message.len() {
        let mut reader = Reader::new(&message[..end]);
        while let Some(item) = reader.next_field() {
            if item.is_err() {
                break;
            }
        }
    }
}

/// Test 5b: 10,000 pseudo-random byte strings decode or fail without panicking. A fixed-seed LCG keeps the
/// run reproducible without a dependency.
#[test]
fn random_byte_strings_decode_or_fail_without_panicking() {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u32
    };
    for _ in 0..10_000 {
        let len = (next() % 64) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| u8::try_from(next() & 0xff).unwrap_or(0)).collect();
        let mut reader = Reader::new(&bytes);
        while let Some(item) = reader.next_field() {
            if item.is_err() {
                break;
            }
        }
        // Helpers must also tolerate the same input.
        let _ = first_str(&bytes, 1);
        let _ = first_varint(&bytes, 2);
    }
}

/// Test 6: a varint longer than ten bytes is an error.
#[test]
fn a_varint_longer_than_ten_bytes_is_an_error() {
    // Key for field 1, varint wire type, then eleven continuation bytes.
    let mut bytes = vec![0x08];
    bytes.extend(std::iter::repeat_n(0x80, 10));
    bytes.push(0x01);
    let mut reader = Reader::new(&bytes);
    assert_eq!(reader.next_field(), Some(Err(ProtoError::VarintTooLong)));
    assert_eq!(reader.next_field(), None, "the reader stops after an error");
}

/// Groups (wire types 3 and 4) are rejected rather than skipped.
#[test]
fn group_wire_types_are_errors() {
    let mut reader = Reader::new(&[0x0B]);
    assert_eq!(reader.next_field(), Some(Err(ProtoError::UnsupportedWireType(3))));
}
