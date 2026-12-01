//! Column-tolerant SQL over Hermes' `state.db`. Each function runs one statement and holds no transaction between
//! reads. A column the schema version lacks reads as `NULL`; a table without the columns a query needs reads as no
//! rows (`P1-history-parsers-db.md`: check `sqlite::columns` first).

use std::collections::HashSet;

use rusqlite::types::FromSql;
use rusqlite::{Connection, Row};

use crate::sqlite;

/// Message timestamps outside this range (epoch seconds) are damage, not activity (Codeg `EPOCH_MIN..=EPOCH_MAX`).
const EPOCH_SQL: &str = "BETWEEN 0.0 AND 4200000000.0";

/// One `sessions` row with its message aggregates.
#[derive(Debug, Default)]
pub(super) struct SessionRow {
    pub id: String,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub model: Option<String>,
    pub parent_session_id: Option<String>,
    pub git_branch: Option<String>,
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub last_message: Option<f64>,
    pub n_messages: i64,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
}

/// One active, non-system `messages` row, in insertion order.
#[derive(Debug, Default)]
pub(super) struct MessageRow {
    pub id: i64,
    pub role: String,
    pub content: Option<String>,
    pub tool_call_id: Option<String>,
    pub tool_calls: Option<String>,
    pub tool_name: Option<String>,
    pub reasoning: Option<String>,
    pub reasoning_content: Option<String>,
    pub finish_reason: Option<String>,
    pub display_kind: Option<String>,
}

/// Every session, sorted by id, or the one named by `only`. Archived sessions are left out of the list only.
pub(super) fn sessions(conn: &Connection, only: Option<&str>) -> rusqlite::Result<Vec<SessionRow>> {
    let Some(cols) = sqlite::columns(conn, "sessions") else { return Ok(Vec::new()) };
    if !cols.contains("id") {
        return Ok(Vec::new());
    }
    let (count, last) = match message_columns(conn) {
        Some(message_cols) => {
            let active = active_clause(&message_cols);
            (
                format!(
                    "(SELECT COUNT(*) FROM messages m WHERE m.session_id = s.id AND m.role <> 'system' {active})"
                ),
                format!(
                    "(SELECT MAX(m.timestamp) FROM messages m WHERE m.session_id = s.id \
                     AND m.role <> 'system' {active} AND m.timestamp {EPOCH_SQL})"
                ),
            )
        }
        None => ("0".to_owned(), "NULL".to_owned()),
    };
    let selection = [
        cwd_expression(&cols),
        pick(&cols, "title"),
        pick(&cols, "model"),
        pick_as(&cols, "parent_session_id", "parent_session_id"),
        pick(&cols, "git_branch"),
        pick(&cols, "started_at"),
        pick(&cols, "ended_at"),
        pick(&cols, "input_tokens"),
        pick(&cols, "output_tokens"),
        pick(&cols, "cache_read_tokens"),
        pick(&cols, "cache_write_tokens"),
    ]
    .join(", ");
    let archived = if cols.contains("archived") { "COALESCE(s.archived, 0) = 0" } else { "1 = 1" };
    let sql = match only {
        Some(_) => format!(
            "SELECT s.id AS id, {selection}, {count} AS n_messages, {last} AS last_message \
             FROM sessions s WHERE s.id = ?1"
        ),
        None => format!(
            "SELECT s.id AS id, {selection}, {count} AS n_messages, {last} AS last_message \
             FROM sessions s WHERE {archived} ORDER BY s.id"
        ),
    };
    let mut statement = conn.prepare(&sql)?;
    let rows = match only {
        Some(id) => statement.query_map([id], read_session)?,
        None => statement.query_map([], read_session)?,
    };
    rows.collect()
}

/// The active, non-system messages of one session, in insertion order.
pub(super) fn messages(conn: &Connection, session_id: &str) -> rusqlite::Result<Vec<MessageRow>> {
    let Some(cols) = message_columns(conn) else { return Ok(Vec::new()) };
    let active = active_clause(&cols);
    let selection = [
        "content",
        "tool_call_id",
        "tool_calls",
        "tool_name",
        "reasoning",
        "reasoning_content",
        "finish_reason",
        "display_kind",
    ]
    .map(|name| pick_message(&cols, name))
    .join(", ");
    let sql = format!(
        "SELECT m.rowid AS id, m.role AS role, m.timestamp AS timestamp, {selection} FROM messages m \
         WHERE m.session_id = ?1 AND m.role <> 'system' {active} ORDER BY m.rowid"
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([session_id], read_message)?;
    rows.collect()
}

/// The `messages` columns the queries need; without them the table reads as having no messages.
fn message_columns(conn: &Connection) -> Option<HashSet<String>> {
    let cols = sqlite::columns(conn, "messages")?;
    ["session_id", "role", "timestamp"].iter().all(|name| cols.contains(*name)).then_some(cols)
}

/// Only rows the agent still uses and the display shows: `active = 1` and not model-only, when the columns exist.
fn active_clause(cols: &HashSet<String>) -> String {
    let mut clause = String::new();
    if cols.contains("active") {
        clause.push_str("AND m.active = 1 ");
    }
    if cols.contains("display_metadata") {
        // Rows merged for the model only (`{"model_only": true}`) are not shown, as in Hermes' display projection.
        clause.push_str(
            "AND NOT COALESCE(CASE WHEN json_valid(m.display_metadata) \
             THEN json_extract(m.display_metadata, '$.model_only') END, 0)",
        );
    }
    clause
}

/// The session's cwd: the `cwd` column, else `$.cwd` of its `model_config` JSON (ACP sessions keep it there).
fn cwd_expression(cols: &HashSet<String>) -> String {
    let from_config = "CASE WHEN json_valid(s.model_config) THEN json_extract(s.model_config, '$.cwd') END";
    match (cols.contains("cwd"), cols.contains("model_config")) {
        (true, true) => format!("COALESCE(NULLIF(s.cwd, ''), {from_config}) AS cwd"),
        (true, false) => "NULLIF(s.cwd, '') AS cwd".to_owned(),
        (false, true) => format!("{from_config} AS cwd"),
        (false, false) => "NULL AS cwd".to_owned(),
    }
}

/// `s.name AS name` when the column exists, else `NULL AS name`.
fn pick(cols: &HashSet<String>, name: &str) -> String {
    pick_as(cols, name, name)
}

fn pick_as(cols: &HashSet<String>, name: &str, alias: &str) -> String {
    if cols.contains(name) { format!("s.{name} AS {alias}") } else { format!("NULL AS {alias}") }
}

fn pick_message(cols: &HashSet<String>, name: &str) -> String {
    if cols.contains(name) { format!("m.{name} AS {name}") } else { format!("NULL AS {name}") }
}

fn opt<T: FromSql>(row: &Row<'_>, name: &str) -> Option<T> {
    row.get::<_, Option<T>>(name).ok().flatten()
}

#[allow(clippy::unnecessary_wraps)] // query_map needs the Result signature
fn read_session(row: &Row<'_>) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: opt(row, "id").unwrap_or_default(),
        cwd: opt(row, "cwd"),
        title: opt(row, "title"),
        model: opt(row, "model"),
        parent_session_id: opt(row, "parent_session_id"),
        git_branch: opt(row, "git_branch"),
        started_at: opt(row, "started_at"),
        ended_at: opt(row, "ended_at"),
        last_message: opt(row, "last_message"),
        n_messages: opt(row, "n_messages").unwrap_or(0),
        input_tokens: opt(row, "input_tokens"),
        output_tokens: opt(row, "output_tokens"),
        cache_read_tokens: opt(row, "cache_read_tokens"),
        cache_write_tokens: opt(row, "cache_write_tokens"),
    })
}

#[allow(clippy::unnecessary_wraps)] // query_map needs the Result signature
fn read_message(row: &Row<'_>) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: opt(row, "id").unwrap_or(0),
        role: opt(row, "role").unwrap_or_default(),
        content: opt(row, "content"),
        tool_call_id: opt(row, "tool_call_id"),
        tool_calls: opt(row, "tool_calls"),
        tool_name: opt(row, "tool_name"),
        reasoning: opt(row, "reasoning"),
        reasoning_content: opt(row, "reasoning_content"),
        finish_reason: opt(row, "finish_reason"),
        display_kind: opt(row, "display_kind"),
    })
}
