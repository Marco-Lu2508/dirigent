//! A small JSON scanner that finds the byte range of every member of an object, so one entry can be inserted or
//! removed without re-serialising the file: every byte outside the edited member stays as it was.

use super::McpError;

/// One member of an object: where its key and its value lie, as byte offsets.
#[derive(Debug, Clone)]
pub(super) struct Member {
    pub key: String,
    pub key_start: usize,
    pub key_end: usize,
    pub value_start: usize,
    pub value_end: usize,
}

/// An object: the offsets of its braces and its members in order.
#[derive(Debug, Clone)]
pub(super) struct Object {
    pub open: usize,
    pub close: usize,
    pub members: Vec<Member>,
}

fn bad() -> McpError {
    McpError::Config("the file is not well-formed JSON")
}

fn is_ws(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(|b| is_ws(*b)) {
        at += 1;
    }
    at
}

/// Index just after the string that starts at `start` (a `"`).
fn string_end(bytes: &[u8], start: usize) -> Result<usize, McpError> {
    let mut at = start + 1;
    loop {
        match bytes.get(at) {
            None => return Err(bad()),
            Some(b'\\') => at += 2,
            Some(b'"') => return Ok(at + 1),
            Some(_) => at += 1,
        }
    }
}

/// Index just after the value that starts at `start`. Containers are skipped by depth counting, without recursion.
fn value_end(bytes: &[u8], start: usize) -> Result<usize, McpError> {
    match bytes.get(start) {
        None => Err(bad()),
        Some(b'"') => string_end(bytes, start),
        Some(b'{' | b'[') => {
            let (mut at, mut depth) = (start, 0usize);
            loop {
                match bytes.get(at) {
                    None => return Err(bad()),
                    Some(b'"') => at = string_end(bytes, at)?,
                    Some(b'{' | b'[') => {
                        depth += 1;
                        at += 1;
                    }
                    Some(b'}' | b']') => {
                        depth = depth.checked_sub(1).ok_or_else(bad)?;
                        at += 1;
                        if depth == 0 {
                            return Ok(at);
                        }
                    }
                    Some(_) => at += 1,
                }
            }
        }
        Some(_) => {
            let mut at = start;
            while bytes.get(at).is_some_and(|b| !is_ws(*b) && !matches!(b, b',' | b'}' | b']')) {
                at += 1;
            }
            if at == start { Err(bad()) } else { Ok(at) }
        }
    }
}

/// Parses the object whose `{` is at `open`.
pub(super) fn parse_object(bytes: &[u8], open: usize) -> Result<Object, McpError> {
    let mut members = Vec::new();
    let mut at = open + 1;
    loop {
        at = skip_ws(bytes, at);
        match bytes.get(at) {
            Some(b'}') => return Ok(Object { open, close: at, members }),
            Some(b'"') => {
                let key_start = at;
                let key_end = string_end(bytes, key_start)?;
                let key: String = serde_json::from_slice(&bytes[key_start..key_end]).map_err(|_| bad())?;
                at = skip_ws(bytes, key_end);
                if bytes.get(at) != Some(&b':') {
                    return Err(bad());
                }
                let value_start = skip_ws(bytes, at + 1);
                let value_end = value_end(bytes, value_start)?;
                members.push(Member { key, key_start, key_end, value_start, value_end });
                at = skip_ws(bytes, value_end);
                if bytes.get(at) == Some(&b',') {
                    at += 1;
                }
            }
            _ => return Err(bad()),
        }
    }
}

/// The top-level object and, when present, its `mcpServers` object. Fails on a second `mcpServers` key.
fn locate(bytes: &[u8]) -> Result<(Object, Option<Object>), McpError> {
    serde_json::from_slice::<serde::de::IgnoredAny>(bytes).map_err(|_| bad())?;
    let open = skip_ws(bytes, 0);
    if bytes.get(open) != Some(&b'{') {
        return Err(McpError::Config("the top level is not an object"));
    }
    let top = parse_object(bytes, open)?;
    let mut found = top.members.iter().filter(|m| m.key == "mcpServers");
    let servers = match (found.next(), found.next()) {
        (None, _) => None,
        (Some(member), None) => {
            if bytes.get(member.value_start) != Some(&b'{') {
                return Err(McpError::Config("mcpServers is not an object"));
            }
            Some(parse_object(bytes, member.value_start)?)
        }
        _ => return Err(McpError::Config("mcpServers appears twice")),
    };
    Ok((top, servers))
}

fn splice(bytes: &[u8], from: usize, to: usize, insert: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + insert.len());
    out.extend_from_slice(&bytes[..from]);
    out.extend_from_slice(insert.as_bytes());
    out.extend_from_slice(&bytes[to..]);
    out
}

/// Appends `key_json: value` to `object`, copying the separator style of its last member.
fn append_member(bytes: &[u8], object: &Object, key_json: &str, value: &str) -> Vec<u8> {
    let Some(last) = object.members.last() else {
        let at = object.open + 1;
        return splice(bytes, at, at, &format!("{key_json}:{value}"));
    };
    let mut ws_start = last.key_start;
    while ws_start > 0 && is_ws(bytes[ws_start - 1]) {
        ws_start -= 1;
    }
    let indent = String::from_utf8_lossy(&bytes[ws_start..last.key_start]);
    let colon = String::from_utf8_lossy(&bytes[last.key_end..last.value_start]);
    splice(bytes, last.value_end, last.value_end, &format!(",{indent}{key_json}{colon}{value}"))
}

/// Returns `bytes` with the member `name` (value `entry_json`) added to `mcpServers`, which is created when it is
/// missing. Only the inserted bytes are new.
pub fn insert_member(bytes: &[u8], name: &str, entry_json: &str) -> Result<Vec<u8>, McpError> {
    let (top, servers) = locate(bytes)?;
    let name_json = serde_json::to_string(name).map_err(|_| bad())?;
    let out = match servers {
        Some(object) => {
            if object.members.iter().any(|m| m.key == name) {
                return Err(McpError::Duplicate);
            }
            append_member(bytes, &object, &name_json, entry_json)
        }
        None => append_member(bytes, &top, "\"mcpServers\"", &format!("{{{name_json}:{entry_json}}}")),
    };
    serde_json::from_slice::<serde::de::IgnoredAny>(&out).map_err(|_| bad())?;
    Ok(out)
}

/// Returns `bytes` without the member `name` of `mcpServers`: the member and one adjoining comma go, every other
/// byte stays.
pub fn delete_member(bytes: &[u8], name: &str) -> Result<Vec<u8>, McpError> {
    let (_, servers) = locate(bytes)?;
    let object = servers.ok_or(McpError::NotFound)?;
    let mut matching = object.members.iter().enumerate().filter(|(_, m)| m.key == name);
    let (index, member) = matching.next().ok_or(McpError::NotFound)?;
    if matching.next().is_some() {
        return Err(McpError::Config("the entry name appears twice"));
    }
    let (from, to) = if index > 0 {
        (object.members[index - 1].value_end, member.value_end)
    } else if object.members.len() > 1 {
        (member.key_start, object.members[1].key_start)
    } else {
        (object.open + 1, object.close)
    };
    let out = splice(bytes, from, to, "");
    serde_json::from_slice::<serde::de::IgnoredAny>(&out).map_err(|_| bad())?;
    Ok(out)
}
