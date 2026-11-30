// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The record tree of one `OpenClaw` session file (Codeg `JTree`, `openclaw.rs` lines 121-345). Records are indexed by
//! id with their parent links; a file that forks (a user edited an earlier prompt) yields one branch per leaf, and
//! the newest branch is the one shown. Only the newest branch is kept, unlike Codeg, which lists every branch.

use std::collections::HashMap;

use serde_json::Value;

use crate::timestamp::value_ms;

/// One record of the file: its type, its parent and the whole JSON object.
#[derive(Debug, Clone)]
pub(super) struct Record {
    pub(super) kind: String,
    pub(super) parent: Option<String>,
    pub(super) value: Value,
}

/// The records of one file, with parent links and the session header's working directory.
#[derive(Debug, Default)]
pub(super) struct Tree {
    records: HashMap<String, Record>,
    /// Number of children per record id.
    children: HashMap<String, u32>,
    /// Record ids in file order.
    order: Vec<String>,
    /// The `cwd` of the `session` header record.
    pub(super) session_cwd: Option<String>,
}

impl Tree {
    /// Takes in one JSON object of the file. Session headers set `session_cwd`; records without an id and repeated
    /// ids (the first one wins) are dropped.
    pub(super) fn insert(&mut self, value: serde_json::Value) {
        let kind = value.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
        if kind == "session" {
            if self.session_cwd.is_none() {
                self.session_cwd = value.get("cwd").and_then(Value::as_str).map(str::to_owned);
            }
            return;
        }
        let Some(id) = value.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) else { return };
        let key = id.to_owned();
        if self.records.contains_key(&key) {
            return;
        }
        let parent = value.get("parentId").and_then(Value::as_str).map(str::to_owned);
        if let Some(parent) = &parent {
            *self.children.entry(parent.clone()).or_insert(0) += 1;
        }
        self.order.push(key.clone());
        let record = Record { kind, parent, value };
        self.records.insert(key, record);
    }

    /// The record with this id.
    pub(super) fn get(&self, id: &str) -> Option<&Record> {
        self.records.get(id)
    }

    /// The branch to show: the one whose last record is newest, as record ids from its first user prompt to its
    /// leaf. Empty when no branch has a user prompt.
    pub(super) fn newest_branch(&self) -> Vec<String> {
        let branches: Vec<Vec<String>> = if self.is_linear() {
            match self.order.iter().position(|id| self.is_user_prompt(id)) {
                Some(start) => vec![self.order[start..].to_vec()],
                None => Vec::new(),
            }
        } else {
            self.leaves().into_iter().filter_map(|leaf| self.branch_of(&leaf)).collect()
        };
        let mut best: Option<(i64, Vec<String>)> = None;
        for branch in branches {
            let Some(last) = branch.iter().rev().find_map(|id| self.timestamp(id)) else { continue };
            if best.as_ref().is_none_or(|(known, _)| last > *known) {
                best = Some((last, branch));
            }
        }
        best.map_or_else(Vec::new, |(_, branch)| branch)
    }

    /// Timestamp of a record, in milliseconds.
    pub(super) fn timestamp(&self, id: &str) -> Option<i64> {
        self.records.get(id).and_then(|record| record.value.get("timestamp")).and_then(value_ms)
    }

    /// No record has two children: the file is one chain in file order.
    fn is_linear(&self) -> bool {
        self.children.values().all(|count| *count <= 1)
    }

    /// Ids of the records without children, in file order.
    fn leaves(&self) -> Vec<String> {
        self.order.iter().filter(|id| self.children.get(*id).copied().unwrap_or(0) == 0).cloned().collect()
    }

    /// Whether the record is a user message.
    fn is_user_prompt(&self, id: &str) -> bool {
        self.records.get(id).is_some_and(|record| message_role(record) == Some("user"))
    }

    /// The root-to-leaf chain from the branch's first user prompt, or `None` when the chain has no prompt.
    fn branch_of(&self, leaf: &str) -> Option<Vec<String>> {
        let chain = self.ancestors(leaf);
        let start =
            self.fork_start(&chain).or_else(|| chain.iter().position(|id| self.is_user_prompt(id)))?;
        Some(chain[start..].to_vec())
    }

    /// The first user prompt whose parent forks, which starts this branch (Codeg `find_branch_first_user_message`).
    fn fork_start(&self, chain: &[String]) -> Option<usize> {
        chain.iter().position(|id| {
            self.is_user_prompt(id)
                && self
                    .records
                    .get(id)
                    .and_then(|record| record.parent.as_deref())
                    .is_some_and(|parent| self.children.get(parent).copied().unwrap_or(0) > 1)
        })
    }

    /// The chain from the root down to `leaf`. Stops at a missing parent, and at a cycle (every record is visited
    /// at most once).
    fn ancestors(&self, leaf: &str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = leaf.to_owned();
        while chain.len() <= self.records.len() {
            let Some(record) = self.records.get(&current) else { break };
            let parent = record.parent.clone();
            chain.push(current);
            match parent {
                Some(next) => current = next,
                None => break,
            }
        }
        chain.reverse();
        chain
    }
}

/// The `message.role` of a `message` record.
pub(super) fn message_role(record: &Record) -> Option<&str> {
    if record.kind != "message" {
        return None;
    }
    record.value.get("message").and_then(|message| message.get("role")).and_then(Value::as_str)
}
