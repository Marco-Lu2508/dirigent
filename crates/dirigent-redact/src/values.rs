//! Secret-shaped value patterns: bearer tokens, provider prefixes, URL userinfo, PEM blocks, JWTs.
//!
//! One left-to-right pass over the bytes. Each pattern checks a bounded prefix at the current
//! position and consumes its match, so the pass is linear. A failed JWT start skips the rest of
//! its first segment: a later start inside that segment would fail for the same tail.

use crate::REDACTED;
use crate::scan::Span;

/// Shortest body accepted after a prefix, `Bearer` or `Basic`. Shorter words are ordinary prose.
const MIN_BODY: usize = 8;

/// Provider token prefixes (case-sensitive), each followed by a body of letters, digits, `_` and `-`.
const PREFIXES: &[&[u8]] =
    &[b"sk-", b"sk_live_", b"ghp_", b"gho_", b"ghu_", b"ghs_", b"github_pat_", b"xoxb-", b"xoxp-"];

/// Replacement for URL userinfo: the scheme and host stay, the user and password go.
const USERINFO_MASK: &str = "***";

/// Result of trying the patterns at one byte position.
enum Step {
    /// A match over `start..end`, replaced by `with`.
    Hit { start: usize, end: usize, with: &'static str },
    /// No match at this position; the next candidate is at `resume` or later.
    Skip { resume: usize },
    /// No match at this position.
    Miss,
}

/// Finds every secret-shaped value span in `input`, in order of start position.
pub(crate) fn find(input: &str) -> Vec<Span> {
    let bytes = input.as_bytes();
    let mut spans = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        i = match step(bytes, i) {
            Step::Hit { start, end, with } => {
                spans.push(Span { start, end, with });
                end.max(i + 1)
            }
            Step::Skip { resume } => resume.max(i + 1),
            Step::Miss => i + 1,
        };
    }
    spans
}

/// Tries every pattern at byte `i`. `i` is always below `bytes.len()`.
fn step(bytes: &[u8], i: usize) -> Step {
    let rest = &bytes[i..];
    if rest.starts_with(b"-----BEGIN ") {
        return pem(bytes, i);
    }
    if rest.starts_with(b"://") {
        return userinfo(bytes, i + 3);
    }
    if !word_start(bytes, i) {
        return Step::Miss;
    }
    if let Some(end) = bearer(bytes, i)
        .or_else(|| basic(bytes, i))
        .or_else(|| prefixed(bytes, i))
        .or_else(|| key_shape(bytes, i))
    {
        return Step::Hit { start: i, end, with: REDACTED };
    }
    jwt(bytes, i)
}

/// Whether `i` is not glued to a preceding token character, so `task-sk-...` does not match.
fn word_start(bytes: &[u8], i: usize) -> bool {
    i == 0 || !is_token_char(bytes[i - 1])
}

/// `Bearer <token>` (ASCII case-insensitive), returning the end of the token.
fn bearer(bytes: &[u8], i: usize) -> Option<usize> {
    let rest = &bytes[i..];
    if rest.len() < 7 || !rest[..7].eq_ignore_ascii_case(b"Bearer ") {
        return None;
    }
    token_end(bytes, i + 7, is_bearer_char)
}

/// `Basic <base64>` (ASCII case-insensitive), returning the end of the credential.
fn basic(bytes: &[u8], i: usize) -> Option<usize> {
    let rest = &bytes[i..];
    if rest.len() < 6 || !rest[..6].eq_ignore_ascii_case(b"Basic ") {
        return None;
    }
    token_end(bytes, i + 6, is_base64_char)
}

/// A provider prefix followed by a body, returning the end of the body.
fn prefixed(bytes: &[u8], i: usize) -> Option<usize> {
    let rest = &bytes[i..];
    PREFIXES
        .iter()
        .copied()
        .find(|prefix| rest.starts_with(prefix))
        .and_then(|prefix| token_end(bytes, i + prefix.len(), is_token_char))
}

/// AWS access key ids (`AKIA` plus 16 uppercase letters or digits) and Google API keys
/// (`AIza` plus 35 token characters).
fn key_shape(bytes: &[u8], i: usize) -> Option<usize> {
    let rest = &bytes[i..];
    if rest.starts_with(b"AKIA")
        && rest.len() >= 20
        && rest[4..20].iter().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
    {
        return Some(i + 20);
    }
    if rest.starts_with(b"AIza") && rest.len() >= 39 && rest[4..39].iter().all(|&b| is_token_char(b)) {
        return Some(i + 39);
    }
    None
}

/// A three-segment base64url token starting with `eyJ` (a JWT header). Returns `Skip` on failure.
fn jwt(bytes: &[u8], i: usize) -> Step {
    if !bytes[i..].starts_with(b"eyJ") {
        return Step::Miss;
    }
    let first_end = run_end(bytes, i, is_token_char);
    match jwt_tail(bytes, first_end) {
        Some(end) => Step::Hit { start: i, end, with: REDACTED },
        None => Step::Skip { resume: first_end },
    }
}

/// Checks `.segment.segment` starting at the dot at `dot`, returning the end of the token.
fn jwt_tail(bytes: &[u8], dot: usize) -> Option<usize> {
    if bytes.get(dot) != Some(&b'.') {
        return None;
    }
    let second_end = run_end(bytes, dot + 1, is_token_char);
    if second_end == dot + 1 || bytes.get(second_end) != Some(&b'.') {
        return None;
    }
    let third_end = run_end(bytes, second_end + 1, is_token_char);
    (third_end > second_end + 1).then_some(third_end)
}

/// URL userinfo after `://`: `start` is the first byte after the scheme separator. When the
/// authority holds `user:password@`, the span covers `user:password` and becomes `***`.
fn userinfo(bytes: &[u8], start: usize) -> Step {
    let mut j = start;
    while let Some(&b) = bytes.get(j) {
        match b {
            b'@' => break,
            b'/' | b'?' | b'#' => return Step::Miss,
            _ if b.is_ascii_whitespace() => return Step::Miss,
            _ => j += 1,
        }
    }
    if bytes.get(j) == Some(&b'@') && bytes[start..j].contains(&b':') {
        Step::Hit { start, end: j, with: USERINFO_MASK }
    } else {
        Step::Miss
    }
}

/// A PEM private key block, from `-----BEGIN ... PRIVATE KEY-----` through the closing dashes of
/// the matching `-----END` line. An unterminated block runs to the end of the input.
fn pem(bytes: &[u8], i: usize) -> Step {
    let window = &bytes[i + 11..bytes.len().min(i + 11 + 64)];
    let label = position_of(window, b"-----").map_or(window, |p| &window[..p]);
    if position_of(label, b"PRIVATE KEY").is_none() {
        return Step::Miss;
    }
    let end = match position_of(&bytes[i..], b"-----END ") {
        Some(p) => {
            let after = i + p + 9;
            position_of(&bytes[after..], b"-----").map_or(bytes.len(), |q| after + q + 5)
        }
        None => bytes.len(),
    };
    Step::Hit { start: i, end, with: REDACTED }
}

/// `body` must be at least [`MIN_BODY`] bytes of `keep` characters starting at `from`.
fn token_end(bytes: &[u8], from: usize, keep: fn(u8) -> bool) -> Option<usize> {
    let end = run_end(bytes, from, keep);
    (end - from >= MIN_BODY).then_some(end)
}

/// End of the run of `keep` bytes starting at `from` (the first byte that is not kept, or the length).
fn run_end(bytes: &[u8], from: usize, keep: fn(u8) -> bool) -> usize {
    bytes[from..].iter().position(|&b| !keep(b)).map_or(bytes.len(), |p| from + p)
}

/// Byte offset of the first occurrence of `needle` in `hay`.
fn position_of(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Letters, digits, `_` and `-`: provider token bodies, `AIza` keys, JWT segments.
fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

/// Characters of a bearer token: token characters plus `.`, `~`, `+`, `/`, `=`.
fn is_bearer_char(b: u8) -> bool {
    is_token_char(b) || matches!(b, b'.' | b'~' | b'+' | b'/' | b'=')
}

/// Standard base64 alphabet with padding.
fn is_base64_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
}
