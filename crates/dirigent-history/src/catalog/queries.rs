//! Reading from the catalog: pages of sessions, lookups by key, pending work and the small settings.

use std::collections::HashMap;
use std::path::PathBuf;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use super::{CatalogEntry, ListCursor};
use crate::index::SearchFilter;
use crate::meta::{SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage};
use crate::project::normalise_dir;

/// The most sessions one page returns.
const MAX_PAGE: usize = 500;
/// Keys looked up per statement (SQLite limits the number of parameters).
const KEYS_PER_STATEMENT: usize = 400;

/// Columns of a session row in the order [`entry_from_row`] reads them.
const COLUMNS: &str = "agent_id, native_id, title, cwd, git_branch, models, created_at_ms, updated_at_ms,
    message_count, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, parent_key, location_path,
    location_entry, stamp_len, stamp_modified_ms, project, dirigent_session";

fn entry_from_row(row: &Row<'_>) -> rusqlite::Result<CatalogEntry> {
    let count =
        |index: usize| -> rusqlite::Result<u64> { Ok(u64::try_from(row.get::<_, i64>(index)?).unwrap_or(0)) };
    let models: String = row.get(5)?;
    let parent: Option<String> = row.get(13)?;
    let message_count = u32::try_from(row.get::<_, i64>(8)?).unwrap_or(u32::MAX);
    let meta = SessionMeta {
        key: SessionKey::new(row.get::<_, String>(0)?, row.get::<_, String>(1)?),
        title: row.get(2)?,
        cwd: row.get(3)?,
        git_branch: row.get(4)?,
        models: serde_json::from_str(&models).unwrap_or_default(),
        created_at_ms: row.get(6)?,
        updated_at_ms: row.get(7)?,
        message_count,
        usage: TokenUsage {
            input_tokens: count(9)?,
            output_tokens: count(10)?,
            cache_read_tokens: count(11)?,
            cache_write_tokens: count(12)?,
        },
        parent: parent.and_then(|key| key.parse().ok()),
        location: SourceLocation { path: PathBuf::from(row.get::<_, String>(14)?), entry: row.get(15)? },
        stamp: SourceStamp { len: count(16)?, modified_ms: row.get(17)? },
    };
    Ok(CatalogEntry { meta, project: row.get(18)?, dirigent_session: row.get(19)? })
}

/// One page of sessions, newest first, with the cursor of the next page when there is one.
pub(super) fn list(
    conn: &Connection,
    filter: &SearchFilter,
    after: Option<&ListCursor>,
    limit: usize,
) -> rusqlite::Result<(Vec<CatalogEntry>, Option<ListCursor>)> {
    let limit = limit.clamp(1, MAX_PAGE);
    let (mut conditions, mut values) = filter_conditions(filter);
    if let Some(cursor) = after {
        // Spelled out (instead of a row-value comparison) so that the first condition is a plain range on the index.
        conditions.push("updated_at_ms <= ?".to_owned());
        values.push(Value::Integer(cursor.updated_at_ms));
        conditions.push("(updated_at_ms < ? OR key < ?)".to_owned());
        values.push(Value::Integer(cursor.updated_at_ms));
        values.push(Value::Text(cursor.key.clone()));
    }
    let wanted = i64::try_from(limit + 1).unwrap_or(i64::MAX);
    values.push(Value::Integer(wanted));
    let clause =
        if conditions.is_empty() { String::new() } else { format!("WHERE {}", conditions.join(" AND ")) };
    let sql = format!(
        "SELECT {COLUMNS}, key FROM history_session {clause} ORDER BY updated_at_ms DESC, key DESC LIMIT ?"
    );
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map(params_from_iter(values.iter()), |row| {
        Ok((entry_from_row(row)?, row.get::<_, String>(20)?))
    })?;
    let mut page: Vec<(CatalogEntry, String)> = rows.collect::<rusqlite::Result<_>>()?;
    let more = page.len() > limit;
    page.truncate(limit);
    let next = if more {
        page.last()
            .map(|(entry, key)| ListCursor { updated_at_ms: entry.meta.updated_at_ms, key: key.clone() })
    } else {
        None
    };
    Ok((page.into_iter().map(|(entry, _)| entry).collect(), next))
}

/// The WHERE conditions (with their values) for the members of `filter`.
fn filter_conditions(filter: &SearchFilter) -> (Vec<String>, Vec<Value>) {
    let mut conditions = Vec::new();
    let mut values = Vec::new();
    if !filter.agents.is_empty() {
        let marks = vec!["?"; filter.agents.len()].join(", ");
        conditions.push(format!("agent_id IN ({marks})"));
        values.extend(filter.agents.iter().map(|agent| Value::Text(agent.as_str().to_owned())));
    }
    if let Some(project) = filter.project.as_deref().map(normalise_dir).filter(|project| !project.is_empty())
    {
        // The project itself or anything below it: the strings between `project/` and `project0` ('0' follows '/').
        let base = project.trim_end_matches('/');
        conditions.push("(project = ? OR (project >= ? AND project < ?))".to_owned());
        values.extend([project.clone(), format!("{base}/"), format!("{base}0")].map(Value::Text));
    }
    if !filter.models.is_empty() {
        let any = vec!["instr(models, ?) > 0"; filter.models.len()].join(" OR ");
        conditions.push(format!("({any})"));
        // `models` is a JSON array; a model is in it when its JSON string literal is.
        values.extend(
            filter.models.iter().map(|model| Value::Text(serde_json::to_string(model).unwrap_or_default())),
        );
    }
    if let Some(from) = filter.updated_from_ms {
        conditions.push("updated_at_ms >= ?".to_owned());
        values.push(Value::Integer(from));
    }
    if let Some(to) = filter.updated_to_ms {
        conditions.push("updated_at_ms <= ?".to_owned());
        values.push(Value::Integer(to));
    }
    (conditions, values)
}

/// The entries for `keys`, in the order of `keys`, each once.
pub(super) fn get_many(conn: &Connection, keys: &[SessionKey]) -> rusqlite::Result<Vec<CatalogEntry>> {
    let mut found: HashMap<String, CatalogEntry> = HashMap::with_capacity(keys.len());
    let texts: Vec<String> = keys.iter().map(ToString::to_string).collect();
    for chunk in texts.chunks(KEYS_PER_STATEMENT) {
        let marks = vec!["?"; chunk.len()].join(", ");
        let mut statement =
            conn.prepare(&format!("SELECT {COLUMNS}, key FROM history_session WHERE key IN ({marks})"))?;
        let rows = statement.query_map(params_from_iter(chunk.iter()), |row| {
            Ok((row.get::<_, String>(20)?, entry_from_row(row)?))
        })?;
        for row in rows {
            let (key, entry) = row?;
            found.insert(key, entry);
        }
    }
    Ok(texts.iter().filter_map(|key| found.remove(key)).collect())
}

/// Sessions whose current state the index does not hold, newest first.
pub(super) fn pending(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<CatalogEntry>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {COLUMNS} FROM history_session WHERE indexed_len IS NULL ORDER BY updated_at_ms DESC LIMIT ?1"
    ))?;
    statement.query_map([limit], entry_from_row)?.collect()
}

/// Records the stamp the index holds for `key`, if the catalog still has that stamp.
pub(super) fn mark_indexed(conn: &Connection, key: &SessionKey, stamp: SourceStamp) -> rusqlite::Result<()> {
    let len = i64::try_from(stamp.len).unwrap_or(i64::MAX);
    conn.prepare_cached(
        "UPDATE history_session SET indexed_len = ?2, indexed_modified_ms = ?3
         WHERE key = ?1 AND stamp_len = ?2 AND stamp_modified_ms = ?3",
    )?
    .execute(params![key.to_string(), len, stamp.modified_ms])
    .map(drop)
}

/// Keys the index may still hold documents of although the sessions left the catalog.
pub(super) fn pending_removals(conn: &Connection, limit: usize) -> rusqlite::Result<Vec<SessionKey>> {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let mut statement = conn.prepare_cached("SELECT key FROM history_removed ORDER BY key LIMIT ?1")?;
    let keys = statement.query_map([limit], |row| row.get::<_, String>(0))?;
    Ok(keys.filter_map(|key| key.ok()?.parse().ok()).collect())
}

/// A setting of the catalog.
pub(super) fn meta_get(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM history_meta WHERE key = ?1", [key], |row| row.get(0)).optional()
}

/// Changes a setting of the catalog.
pub(super) fn meta_set(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO history_meta (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )
    .map(drop)
}

/// Raises the revision by one.
pub(super) fn bump_revision(conn: &Connection) -> rusqlite::Result<()> {
    let current: u64 = meta_get(conn, "revision")?.and_then(|text| text.parse().ok()).unwrap_or(0);
    meta_set(conn, "revision", &current.saturating_add(1).to_string())
}
