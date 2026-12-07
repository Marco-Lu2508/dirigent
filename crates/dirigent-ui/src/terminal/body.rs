//! Paths and bodies of the terminal pane's requests, as pure functions. The browser calls are in `net.rs`.

use dirigent_protocol::api::TermInput;
use dirigent_protocol::routes::{TERM_ATTACH_CLEAR, TERM_CLOSE, TERM_EXTRACT, TERM_INPUT, TERM_RESIZE};
use dirigent_types::{SessionId, TerminalId};

/// Path of `TERM_INPUT` for a terminal.
#[must_use]
pub fn input_path(id: &TerminalId) -> String {
    TERM_INPUT.replace("{id}", id.as_str())
}

/// Path of `TERM_RESIZE` for a terminal.
#[must_use]
pub fn resize_path(id: &TerminalId) -> String {
    TERM_RESIZE.replace("{id}", id.as_str())
}

/// Path of `TERM_CLOSE` for a terminal.
#[must_use]
pub fn close_path(id: &TerminalId) -> String {
    TERM_CLOSE.replace("{id}", id.as_str())
}

/// Path of `TERM_EXTRACT` for a terminal.
#[must_use]
pub fn extract_path(id: &TerminalId) -> String {
    TERM_EXTRACT.replace("{id}", id.as_str())
}

/// Path of `TERM_ATTACH_CLEAR` for a chat session.
#[must_use]
pub fn attach_clear_path(session: &SessionId) -> String {
    TERM_ATTACH_CLEAR.replace("{session}", session.as_str())
}

/// Body of `TERM_INPUT` for some bytes.
#[must_use]
pub fn input_body(bytes: &[u8]) -> TermInput {
    TermInput { data_b64: base64_standard(bytes) }
}

/// Standard base64 with padding (RFC 4648 section 4), the encoding `TermInput` documents. Written here because the
/// browser crate has no base64 dependency and the encoder is a dozen lines.
#[must_use]
pub fn base64_standard(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        let sextet = |shift: u32| char::from(ALPHABET[((n >> shift) & 0x3f) as usize]);
        out.push(sextet(18));
        out.push(sextet(12));
        out.push(if chunk.len() > 1 { sextet(6) } else { '=' });
        out.push(if chunk.len() > 2 { sextet(0) } else { '=' });
    }
    out
}
