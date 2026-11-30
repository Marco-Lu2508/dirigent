// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Reads a pi-format session file and resolves its active branch. Ported from Codeg's `parse_session` (the
//! record split at `parsers/pi.rs` 587-620), `active_branch` (906-948), `parent_key` (949-980) and `has_fork`
//! (981-991). Records are read with the shared JSON Lines reader; a file that cannot be opened is an error, a
//! line that does not parse is only counted.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::Value;

use crate::error::HistoryError;
use crate::jsonl;

/// One pi session file: its header and its entries, in file order.
#[derive(Debug, Default)]
pub struct Session {
    /// The first `type: "session"` record. `None` when the file has none.
    pub header: Option<Value>,
    /// Every other record, in file order. Records of unknown kinds stay here; folding ignores them.
    pub entries: Vec<Value>,
    /// Lines that were not JSON objects, or were cut off.
    pub skipped: u32,
    /// Indices of the entries on the active branch; `None` keeps every entry (see [`active_branch`]).
    branch: Option<HashSet<usize>>,
}

impl Session {
    /// Whether the entry at `index` belongs to the conversation pi shows. An entry without an `id` always does:
    /// it has no place in the tree, so dropping it would lose it rather than prune an abandoned branch.
    #[must_use]
    pub fn is_active(&self, index: usize) -> bool {
        match &self.branch {
            None => true,
            Some(on_path) => {
                on_path.contains(&index)
                    || self.entries.get(index).is_some_and(|value| entry_id(value).is_none())
            }
        }
    }

    /// The entries of the active branch in file order, with their indices.
    pub fn active_entries(&self) -> impl Iterator<Item = (usize, &Value)> + '_ {
        self.entries.iter().enumerate().filter(move |(index, _)| self.is_active(*index))
    }

    fn push(&mut self, record: Value) {
        if record.get("type").and_then(Value::as_str) == Some("session") {
            if self.header.is_none() {
                self.header = Some(record);
            }
        } else {
            self.entries.push(record);
        }
    }
}

/// Reads the session file at `path`. Fails only when the file cannot be read at all.
pub fn read_session(path: &Path) -> Result<Session, HistoryError> {
    let mut session = Session::default();
    let stats = jsonl::read_file(path, |record| session.push(record))?;
    session.skipped = stats.skipped;
    session.branch = active_branch(&session.entries);
    Ok(session)
}

/// The `id` of an entry, when it has a non-empty one.
pub(super) fn entry_id(value: &Value) -> Option<&str> {
    value.get("id").and_then(Value::as_str).filter(|id| !id.is_empty())
}

/// pi's `buildSessionPath()`: the path from the last entry back to the root. pi branches in place (`/tree`,
/// re-asking after a rewind), so a file can hold records that are not part of the conversation; the last entry
/// is the leaf because pi appends the leaf last.
///
/// `None` ("keep every entry") in three cases, all resolving towards showing more: no entry has an `id` (a
/// linear v1 file), the last entry has no `id`, or no parent has two children. The last case matters: pruning
/// only makes sense for a branch, and a walk that misses entries without any fork is a defective `parentId`
/// chain, where dropping records would silently truncate the conversation.
fn active_branch(entries: &[Value]) -> Option<HashSet<usize>> {
    let mut by_id: HashMap<&str, usize> = HashMap::new();
    for (index, value) in entries.iter().enumerate() {
        if let Some(id) = entry_id(value) {
            by_id.insert(id, index);
        }
    }
    if by_id.is_empty() {
        return None;
    }
    let leaf = entries.len().checked_sub(1)?;
    entry_id(entries.get(leaf)?)?;

    let mut on_path: HashSet<usize> = HashSet::new();
    let mut current = Some(leaf);
    while let Some(index) = current {
        // A cycle in a corrupted file ends the walk here instead of looping.
        if !on_path.insert(index) {
            break;
        }
        current = entries
            .get(index)
            .and_then(|value| parent_index(value, &by_id))
            .filter(|&parent| parent != index);
    }
    if on_path.len() == entries.len() {
        return Some(on_path);
    }
    has_fork(entries, &by_id).then_some(on_path)
}

/// What an entry hangs off. `Root` is an explicit `"parentId": null`; two of those are siblings, because
/// re-asking the first prompt in `/tree` appends a second root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ParentKey {
    Root,
    Entry(usize),
}

/// The parent link of an entry, or `None` when it tells nothing: a dangling `parentId`, or a missing key. Real pi
/// always writes the key, so a missing one means the record did not come from pi.
fn parent_key(value: &Value, by_id: &HashMap<&str, usize>) -> Option<ParentKey> {
    match value.get("parentId")? {
        Value::Null => Some(ParentKey::Root),
        Value::String(parent) if !parent.is_empty() => {
            by_id.get(parent.as_str()).copied().map(ParentKey::Entry)
        }
        _ => None,
    }
}

fn parent_index(value: &Value, by_id: &HashMap<&str, usize>) -> Option<usize> {
    match parent_key(value, by_id)? {
        ParentKey::Entry(index) => Some(index),
        ParentKey::Root => None,
    }
}

/// Whether some parent has two or more children, the structural signature of a branch.
fn has_fork(entries: &[Value], by_id: &HashMap<&str, usize>) -> bool {
    let mut seen: HashSet<ParentKey> = HashSet::new();
    entries.iter().filter_map(|value| parent_key(value, by_id)).any(|parent| !seen.insert(parent))
}
