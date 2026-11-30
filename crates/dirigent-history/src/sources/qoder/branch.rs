// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Picks the records Qoder shows from a session file, which is a conversation graph rather than a list. Ported
//! from Codeg's `active_branch` and `reattach_parallel_tool_results` (`src-tauri/src/parsers/qoder.rs`, lines
//! 447-635), reduced to the decisions that change what is shown:
//!
//! * The leaf is the newest `active-leaf` record that names a known record, when it is newer than the last
//!   conversation record; otherwise the last conversation record. A null `leafUuid` newer than every
//!   conversation record means the branch is empty (the user rewound the first prompt).
//! * The branch is the walk from the leaf back through `parentUuid`, falling back to `logicalParentUuid` for a
//!   compaction boundary. Records off the branch are dropped.
//! * Tool results that hang off a parallel batch (`sourceToolAssistantUUID` names a record on the branch) are
//!   kept beside their siblings.
//! * Whenever the graph does not explain the file (no links, a dangling parent, a cycle, or a one-record chain
//!   chosen by the tail), every non-sidechain record is kept. Hiding a message is the only unrecoverable outcome.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// The records to fold, in file order.
pub(super) fn active_records(records: &[Value]) -> Vec<Value> {
    let keep = keep_flags(records);
    records.iter().zip(keep).filter(|(_, keep)| *keep).map(|(record, _)| record.clone()).collect()
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str).filter(|text| !text.is_empty())
}

fn is_conversation(value: &Value) -> bool {
    matches!(value.get("type").and_then(Value::as_str), Some("user" | "assistant"))
}

/// Title records are not on the graph, but the builder reads them for the session title.
fn is_title_record(value: &Value) -> bool {
    matches!(value.get("type").and_then(Value::as_str), Some("custom-title" | "ai-title" | "summary"))
}

fn is_sidechain(value: &Value) -> bool {
    value.get("isSidechain").and_then(Value::as_bool).unwrap_or(false)
}

fn keep_flags(records: &[Value]) -> Vec<bool> {
    let append_order: Vec<usize> =
        (0..records.len()).filter(|&i| is_conversation(&records[i]) && !is_sidechain(&records[i])).collect();
    let fallback = || {
        records
            .iter()
            .map(|record| (is_conversation(record) || is_title_record(record)) && !is_sidechain(record))
            .collect::<Vec<bool>>()
    };

    let mut by_uuid: HashMap<&str, usize> = HashMap::new();
    let mut has_links = false;
    for (i, record) in records.iter().enumerate() {
        if is_sidechain(record) {
            continue;
        }
        if let Some(uuid) = str_field(record, "uuid") {
            by_uuid.entry(uuid).or_insert(i);
        }
        has_links |= str_field(record, "parentUuid").is_some();
    }
    let tail = append_order.last().copied();
    let newest_marker = records
        .iter()
        .enumerate()
        .rev()
        .find(|(_, record)| record.get("type").and_then(Value::as_str) == Some("active-leaf"));

    if let Some((marker_pos, marker)) = newest_marker
        && matches!(marker.get("leafUuid"), Some(Value::Null))
        && tail.is_none_or(|tail_idx| marker_pos > tail_idx)
    {
        return vec![false; records.len()];
    }
    if !has_links {
        return fallback();
    }

    let marker = newest_marker.and_then(|(pos, record)| {
        let idx = *by_uuid.get(str_field(record, "leafUuid")?)?;
        Some((pos, idx))
    });
    let (leaf, chosen_by_marker) = match (marker, tail) {
        (Some((marker_pos, marker_idx)), Some(tail_idx)) if marker_pos > tail_idx => (marker_idx, true),
        (Some((_, marker_idx)), None) => (marker_idx, true),
        (_, Some(tail_idx)) => (tail_idx, false),
        (None, None) => return fallback(),
    };

    let Some(chain) = walk_to_root(records, &by_uuid, leaf) else { return fallback() };
    let conversation_on_chain = chain.iter().filter(|&&i| is_conversation(&records[i])).count();
    if conversation_on_chain < 2 && !chosen_by_marker && append_order.len() > 1 {
        return fallback();
    }

    let on_chain: HashSet<usize> = chain.iter().copied().collect();
    let mut keep: Vec<bool> =
        records.iter().map(|record| is_title_record(record) && !is_sidechain(record)).collect();
    for &i in &chain {
        keep[i] = true;
    }
    for (i, record) in records.iter().enumerate() {
        let from_chain = str_field(record, "sourceToolAssistantUUID")
            .and_then(|uuid| by_uuid.get(uuid))
            .is_some_and(|issuer| on_chain.contains(issuer));
        if is_conversation(record) && !is_sidechain(record) && from_chain {
            keep[i] = true;
        }
    }
    keep
}

/// Indices from the leaf back to a record with no parent, oldest first. `None` when the walk dies on a dangling
/// parent or a cycle, or the leaf is not a conversation record at all.
fn walk_to_root(records: &[Value], by_uuid: &HashMap<&str, usize>, leaf: usize) -> Option<Vec<usize>> {
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut cursor = Some(leaf);
    while let Some(index) = cursor {
        if !seen.insert(index) {
            return None;
        }
        chain.push(index);
        let record = &records[index];
        // `logicalParentUuid` carries the predecessor across a compaction boundary, whose `parentUuid` is null.
        match str_field(record, "parentUuid").or_else(|| str_field(record, "logicalParentUuid")) {
            None => return Some(chain),
            Some(parent) => cursor = Some(*by_uuid.get(parent)?),
        }
    }
    None
}
