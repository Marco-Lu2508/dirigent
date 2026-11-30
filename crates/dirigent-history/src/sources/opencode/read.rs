// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! Reads `OpenCode`'s tables: the session list (one query with message counts) and one session's rows.

use std::collections::HashMap;
use std::path::Path;

use dirigent_types::AgentId;
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

use super::fold::{self, Message};
use super::v2;
use crate::error::HistoryError;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp};
use crate::source::{LoadedSession, ScanEntry};
use crate::sqlite::{columns, open_read_only};
use crate::text::title_from_text;

/// One session row, as far as Dirigent reads it.
struct SessionRow {
    directory: Option<String>,
    parent_id: Option<String>,
    title: Option<String>,
    created_ms: i64,
    updated_ms: i64,
}

/// Lists every session of `db` with a stamp: its message count and last update time. A session found in both
/// stores is listed once, from the store that changed last (the legacy one on a tie), as Codeg reconciles them.
pub(super) fn scan(db: &Path) -> Result<Vec<ScanEntry>, HistoryError> {
    let conn = open_read_only(db)?;
    let mut found: Vec<(i64, ScanEntry)> = Vec::new();
    for store in stores(&conn) {
        for (created, entry) in scan_store(&conn, db, store)? {
            match found.iter().position(|(_, known)| known.location == entry.location) {
                Some(at)
                    if found
                        .get(at)
                        .is_some_and(|(_, known)| entry.stamp.modified_ms > known.stamp.modified_ms) =>
                {
                    found[at] = (created, entry);
                }
                Some(_) => {}
                None => found.push((created, entry)),
            }
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.location.entry.cmp(&b.1.location.entry)));
    Ok(found.into_iter().map(|(_, entry)| entry).collect())
}

/// The session stores the database has, legacy first.
fn stores(conn: &Connection) -> Vec<Store> {
    let mut stores = Vec::new();
    if columns(conn, "session").is_some() {
        stores.push(Store::Legacy);
    }
    if v2::present(conn) {
        stores.push(Store::V2);
    }
    stores
}

/// One store's sessions as `(created, entry)`.
fn scan_store(conn: &Connection, db: &Path, store: Store) -> Result<Vec<(i64, ScanEntry)>, HistoryError> {
    let count = match store {
        Store::Legacy if columns(conn, "message").is_some() => {
            "(SELECT COUNT(*) FROM message m WHERE m.session_id = s.id)"
        }
        Store::Legacy => "0",
        Store::V2 => {
            "(SELECT COUNT(*) FROM session_message m WHERE m.session_id = s.id AND m.type IN ('user', 'assistant'))"
        }
    };
    let table = store.table();
    let sql = format!("SELECT s.id, s.time_updated, {count}, s.time_created FROM {table} s");
    let mut statement = conn.prepare(&sql).map_err(|err| sql_error(db, &err))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(|err| sql_error(db, &err))?;
    let mut entries = Vec::new();
    for row in rows {
        let (id, updated_ms, count, created) = row.map_err(|err| sql_error(db, &err))?;
        let stamp = SourceStamp { len: u64::try_from(count).unwrap_or(0), modified_ms: updated_ms };
        entries.push((created, ScanEntry { location: SourceLocation::entry(db, id), stamp }));
    }
    Ok(entries)
}

/// Where a session lives: `OpenCode` 1's `session`, `message` and `part`, or 2's `session_v2` and `session_message`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Store {
    Legacy,
    V2,
}

impl Store {
    fn table(self) -> &'static str {
        match self {
            Self::Legacy => "session",
            Self::V2 => "session_v2",
        }
    }
}

/// Reads one session: its summary and its transcript.
pub(super) fn load(agent: &AgentId, db: &Path, id: &str) -> Result<LoadedSession, HistoryError> {
    let conn = open_read_only(db)?;
    let legacy = session_row(&conn, db, id, Store::Legacy)?;
    let newer = session_row(&conn, db, id, Store::V2)?;
    let (store, session) = match (legacy, newer) {
        (Some(old), Some(new)) if new.updated_ms > old.updated_ms => (Store::V2, new),
        (Some(old), _) => (Store::Legacy, old),
        (None, Some(new)) => (Store::V2, new),
        (None, None) => return Err(HistoryError::NotFound(format!("{}#{id}", db.display()))),
    };
    let mut skipped = 0_u32;
    let (stored, parts) = match store {
        Store::Legacy => {
            (message_rows(&conn, db, id, &mut skipped)?, part_rows(&conn, db, id, &mut skipped)?)
        }
        Store::V2 => v2::load_rows(&conn, db, id, &mut skipped)?,
    };
    let messages: Vec<Message<'_>> = stored
        .iter()
        .map(|(message_id, time_ms, data)| Message { id: message_id, time_ms: *time_ms, data })
        .collect();
    let folded = fold::fold(&messages, &parts);

    let title =
        text_of(session.title.clone()).or_else(|| folded.first_prompt.as_deref().and_then(title_from_text));
    let stamp = SourceStamp { len: message_total(&conn, db, id, store)?, modified_ms: session.updated_ms };
    let meta = SessionMeta {
        key: SessionKey::new(agent.clone(), id),
        title,
        cwd: text_of(session.directory.clone()),
        git_branch: None,
        models: folded.models,
        created_at_ms: folded.first_ms.unwrap_or(session.created_ms),
        updated_at_ms: folded.last_ms.unwrap_or(session.updated_ms),
        message_count: folded.message_count,
        usage: folded.usage,
        parent: text_of(session.parent_id.clone()).map(|parent| SessionKey::new(agent.clone(), parent)),
        location: SourceLocation::entry(db, id),
        stamp,
    };
    Ok(LoadedSession { meta, transcript: folded.transcript, skipped_lines: skipped })
}

/// Every message row of the session, including those whose JSON is damaged: the stamp's length, which must match
/// the one [`scan`] reads.
fn message_total(conn: &Connection, db: &Path, id: &str, store: Store) -> Result<u64, HistoryError> {
    let sql = match store {
        Store::Legacy if columns(conn, "message").is_some() => {
            "SELECT COUNT(*) FROM message WHERE session_id = ?1"
        }
        Store::Legacy => return Ok(0),
        Store::V2 => {
            "SELECT COUNT(*) FROM session_message WHERE session_id = ?1 AND type IN ('user', 'assistant')"
        }
    };
    let count: i64 = conn.query_row(sql, [id], |row| row.get(0)).map_err(|err| sql_error(db, &err))?;
    Ok(u64::try_from(count).unwrap_or(0))
}

fn session_row(
    conn: &Connection,
    db: &Path,
    id: &str,
    store: Store,
) -> Result<Option<SessionRow>, HistoryError> {
    if (store == Store::V2 && !v2::present(conn)) || columns(conn, store.table()).is_none() {
        return Ok(None);
    }
    let sql = format!(
        "SELECT directory, parent_id, title, time_created, time_updated FROM {} WHERE id = ?1",
        store.table()
    );
    conn.query_row(&sql, [id], |row| {
        Ok(SessionRow {
            directory: row.get(0)?,
            parent_id: row.get(1)?,
            title: row.get(2)?,
            created_ms: row.get(3)?,
            updated_ms: row.get(4)?,
        })
    })
    .optional()
    .map_err(|err| sql_error(db, &err))
}

/// The session's messages in order, as `(id, time, data)`. Rows whose `data` is not JSON are counted as skipped.
fn message_rows(
    conn: &Connection,
    db: &Path,
    id: &str,
    skipped: &mut u32,
) -> Result<Vec<(String, i64, Value)>, HistoryError> {
    if columns(conn, "message").is_none() {
        return Ok(Vec::new());
    }
    let mut statement = conn
        .prepare("SELECT id, time_created, data FROM message WHERE session_id = ?1 ORDER BY time_created ASC, id ASC")
        .map_err(|err| sql_error(db, &err))?;
    let rows = statement
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?))
        })
        .map_err(|err| sql_error(db, &err))?;
    let mut messages = Vec::new();
    for row in rows {
        let (message_id, time_ms, data) = row.map_err(|err| sql_error(db, &err))?;
        match serde_json::from_str::<Value>(&data) {
            Ok(value) => messages.push((message_id, time_ms, value)),
            Err(_) => *skipped = skipped.saturating_add(1),
        }
    }
    Ok(messages)
}

/// The parts of every message of the session, grouped by message id. A database without a `part` table has none.
fn part_rows(
    conn: &Connection,
    db: &Path,
    session: &str,
    skipped: &mut u32,
) -> Result<HashMap<String, Vec<Value>>, HistoryError> {
    let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
    if columns(conn, "part").is_none() || columns(conn, "message").is_none() {
        return Ok(parts);
    }
    let mut statement = conn
        .prepare(
            "SELECT p.message_id, p.data FROM part p JOIN message m ON m.id = p.message_id \
             WHERE m.session_id = ?1 ORDER BY p.time_created ASC, p.id ASC",
        )
        .map_err(|err| sql_error(db, &err))?;
    let rows = statement
        .query_map([session], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map_err(|err| sql_error(db, &err))?;
    for row in rows {
        let (message_id, data) = row.map_err(|err| sql_error(db, &err))?;
        match serde_json::from_str::<Value>(&data) {
            Ok(value) => parts.entry(message_id).or_default().push(value),
            Err(_) => *skipped = skipped.saturating_add(1),
        }
    }
    Ok(parts)
}

fn text_of(value: Option<String>) -> Option<String> {
    value.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty())
}

pub(super) fn sql_error(db: &Path, err: &rusqlite::Error) -> HistoryError {
    HistoryError::io(db, std::io::Error::other(err.to_string()))
}
