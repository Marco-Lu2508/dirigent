//! Path names in diff headers: git's C-style quoting, the `a/` and `b/` prefixes, and the `diff --git` line.

use std::fmt::Write as _;

/// Returns the byte index just after the closing quote of the quoted token at the start of `text`.
fn quoted_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'"' => return Some(index + 1),
            _ => index += 1,
        }
    }
    None
}

/// Undoes git's C-style quoting of a whole double-quoted path.
///
/// Returns `None` for a missing quote, an unknown escape, or a result that is not UTF-8.
pub(super) fn unquote(quoted: &str) -> Option<String> {
    let inner = quoted.strip_prefix('"')?.strip_suffix('"')?;
    let bytes = inner.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte != b'\\' {
            out.push(byte);
            index += 1;
            continue;
        }
        let next = *bytes.get(index + 1)?;
        if (b'0'..=b'3').contains(&next) {
            let mut value: u32 = 0;
            for &digit in bytes.get(index + 1..index + 4)? {
                if !(b'0'..=b'7').contains(&digit) {
                    return None;
                }
                value = value * 8 + u32::from(digit - b'0');
            }
            out.push(u8::try_from(value).ok()?);
            index += 4;
        } else {
            let mapped = match next {
                b'a' => 7,
                b'b' => 8,
                b'f' => 12,
                b'n' => b'\n',
                b'r' => b'\r',
                b't' => b'\t',
                b'v' => 11,
                b'\\' => b'\\',
                b'"' => b'"',
                _ => return None,
            };
            out.push(mapped);
            index += 2;
        }
    }
    String::from_utf8(out).ok()
}

/// Reads a path that is either plain or double-quoted.
pub(super) fn plain_or_quoted(text: &str) -> Option<String> {
    if text.starts_with('"') { unquote(text) } else { Some(text.to_owned()) }
}

/// Reads a `---`/`+++` side path and strips the one-segment `prefix` (`a/` or `b/`).
pub(super) fn side_path(text: &str, prefix: &str) -> Option<String> {
    plain_or_quoted(text)?.strip_prefix(prefix).map(str::to_owned)
}

/// Finds the unquoted `a/<old> b/<new>` pair. When several ` b/` split points exist, prefers the one whose
/// two halves are equal (a file that was not renamed); otherwise takes the first split.
fn unquoted_pair(rest: &str) -> Option<(&str, &str)> {
    let mut first = None;
    for (index, _) in rest.match_indices(" b/") {
        let old = &rest[..index];
        let new = &rest[index + 1..];
        if let (Some(old_path), Some(new_path)) = (old.strip_prefix("a/"), new.strip_prefix("b/"))
            && old_path == new_path
        {
            return Some((old, new));
        }
        first.get_or_insert((old, new));
    }
    first
}

/// Reads the two paths of a `diff --git` line (the text after `diff --git `), without their `a/` and `b/`.
///
/// Rename and copy headers and `---`/`+++` lines override these paths later, so this is the fallback.
pub(super) fn split_git_header(rest: &str) -> Option<(String, String)> {
    let (old, new) = if rest.starts_with('"') {
        let end = quoted_end(rest)?;
        let old = unquote(rest.get(..end)?)?;
        let tail = rest.get(end..)?.strip_prefix(' ')?;
        (old, plain_or_quoted(tail)?)
    } else if let Some(index) = rest.find(" \"b/") {
        // Git quotes each side on its own: only the new side may be quoted.
        (rest.get(..index)?.to_owned(), unquote(rest.get(index + 1..)?)?)
    } else {
        let (old, new) = unquoted_pair(rest)?;
        (old.to_owned(), new.to_owned())
    };
    Some((old.strip_prefix("a/")?.to_owned(), new.strip_prefix("b/")?.to_owned()))
}

/// Quotes a header token the way git does: paths with a control character, a double quote or a backslash
/// are wrapped in double quotes with C-style escapes; other paths are returned unchanged.
pub(super) fn quote_token(text: &str) -> String {
    let needs_quote = text.chars().any(|c| u32::from(c) < 0x20 || c == '\u{7f}' || c == '"' || c == '\\');
    if !needs_quote {
        return text.to_owned();
    }
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 || c == '\u{7f}' => {
                let _ = write!(out, "\\{:03o}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
