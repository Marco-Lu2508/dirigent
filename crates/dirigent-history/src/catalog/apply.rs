//! Writing what a refresh found into the catalog.

use std::collections::HashMap;
use std::path::Path;

use dirigent_types::AgentId;
use rusqlite::{OptionalExtension, Transaction, params};

use super::queries::bump_revision;
use crate::meta::{SessionMeta, SourceLocation, SourceStamp};
use crate::project::{normalise_dir, project_root};
use crate::registry::ScanDiff;

/// Applies `diff` for `agent`; the caller supplies the transaction.
pub(super) fn apply(tx: &Transaction<'_>, agent: &AgentId, diff: &ScanDiff) -> rusqlite::Result<()> {
    let agent_id = agent.as_str();
    for location in &diff.removed {
        remove_session_at(tx, agent_id, location)?;
        delete_stamp(tx, agent_id, location)?;
    }
    for entry in &diff.empty {
        remove_session_at(tx, agent_id, &entry.location)?;
        put_stamp(tx, agent_id, &entry.location, entry.stamp, "empty", None)?;
    }
    for (entry, reason) in &diff.failed {
        // A session that cannot be read right now keeps its last known row; the stamp only prevents a retry loop.
        put_stamp(tx, agent_id, &entry.location, entry.stamp, "failed", Some(reason))?;
    }
    let mut projects = Projects::default();
    for meta in &diff.changed {
        upsert_session(tx, meta, &mut projects)?;
        put_stamp(tx, agent_id, &meta.location, meta.stamp, "session", None)?;
    }
    bump_revision(tx)
}

/// Forgets everything about `agent`'s sessions, as when its source reads differently now. The index may still
/// hold their documents, so their keys are remembered as removed until the next refresh brings them back.
pub(super) fn drop_agent(tx: &Transaction<'_>, agent_id: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO history_removed (key) SELECT key FROM history_session WHERE agent_id = ?1",
        [agent_id],
    )?;
    tx.execute("DELETE FROM history_session WHERE agent_id = ?1", [agent_id])?;
    tx.execute("DELETE FROM history_stamp WHERE agent_id = ?1", [agent_id])?;
    bump_revision(tx)
}

/// `project_root` of every working directory, looked up once and kept in the catalog.
#[derive(Default)]
struct Projects {
    seen: HashMap<String, String>,
}

impl Projects {
    fn of(&mut self, tx: &Transaction<'_>, cwd: &str) -> rusqlite::Result<String> {
        if let Some(project) = self.seen.get(cwd) {
            return Ok(project.clone());
        }
        let stored: Option<String> = tx
            .query_row("SELECT project FROM history_cwd WHERE cwd = ?1", [cwd], |row| row.get(0))
            .optional()?;
        let project = if let Some(project) = stored {
            project
        } else {
            let project = normalise_dir(&project_root(Path::new(cwd)).to_string_lossy());
            tx.execute(
                "INSERT OR IGNORE INTO history_cwd (cwd, project) VALUES (?1, ?2)",
                [cwd, project.as_str()],
            )?;
            project
        };
        self.seen.insert(cwd.to_owned(), project.clone());
        Ok(project)
    }
}

fn upsert_session(tx: &Transaction<'_>, meta: &SessionMeta, projects: &mut Projects) -> rusqlite::Result<()> {
    let key = meta.key.to_string();
    let path = meta.location.path.to_string_lossy();
    let entry = meta.location.entry.as_deref();
    let project = match meta.cwd.as_deref() {
        Some(cwd) if !cwd.is_empty() => Some(projects.of(tx, cwd)?),
        _ => None,
    };
    // Another session that used to live at this location is gone (the file was rewritten as another session).
    let displaced: Vec<String> = tx
        .prepare_cached(
            "SELECT key FROM history_session WHERE agent_id = ?1 AND location_path = ?2
             AND ifnull(location_entry, '') = ifnull(?3, '') AND key != ?4",
        )?
        .query_map(params![meta.key.agent_id.as_str(), path, entry, key], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for old in displaced {
        delete_session(tx, &old)?;
    }
    let usage = &meta.usage;
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    tx.prepare_cached(
        "INSERT INTO history_session (key, agent_id, native_id, title, cwd, git_branch, models, created_at_ms,
             updated_at_ms, message_count, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
             parent_key, location_path, location_entry, stamp_len, stamp_modified_ms, project)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
         ON CONFLICT (key) DO UPDATE SET title = excluded.title, cwd = excluded.cwd,
             git_branch = excluded.git_branch, models = excluded.models, created_at_ms = excluded.created_at_ms,
             updated_at_ms = excluded.updated_at_ms, message_count = excluded.message_count,
             input_tokens = excluded.input_tokens, output_tokens = excluded.output_tokens,
             cache_read_tokens = excluded.cache_read_tokens, cache_write_tokens = excluded.cache_write_tokens,
             parent_key = excluded.parent_key, location_path = excluded.location_path,
             location_entry = excluded.location_entry, stamp_len = excluded.stamp_len,
             stamp_modified_ms = excluded.stamp_modified_ms, project = excluded.project,
             indexed_len = NULL, indexed_modified_ms = NULL",
    )?
    .execute(params![
        key,
        meta.key.agent_id.as_str(),
        meta.key.native_id,
        meta.title,
        meta.cwd,
        meta.git_branch,
        serde_json::to_string(&meta.models).unwrap_or_else(|_| "[]".to_owned()),
        meta.created_at_ms,
        meta.updated_at_ms,
        i64::from(meta.message_count),
        count(usage.input_tokens),
        count(usage.output_tokens),
        count(usage.cache_read_tokens),
        count(usage.cache_write_tokens),
        meta.parent.as_ref().map(ToString::to_string),
        path,
        entry,
        count(meta.stamp.len),
        meta.stamp.modified_ms,
        project,
    ])?;
    tx.execute("DELETE FROM history_removed WHERE key = ?1", [&key])?;
    Ok(())
}

/// Deletes the session at `location`, if any.
fn remove_session_at(
    tx: &Transaction<'_>,
    agent_id: &str,
    location: &SourceLocation,
) -> rusqlite::Result<()> {
    let key: Option<String> = tx
        .query_row(
            "SELECT key FROM history_session WHERE agent_id = ?1 AND location_path = ?2
             AND ifnull(location_entry, '') = ifnull(?3, '')",
            params![agent_id, location.path.to_string_lossy(), location.entry],
            |row| row.get(0),
        )
        .optional()?;
    key.map_or(Ok(()), |key| delete_session(tx, &key))
}

/// Deletes a session row and remembers its key until the index has dropped the documents.
fn delete_session(tx: &Transaction<'_>, key: &str) -> rusqlite::Result<()> {
    tx.execute("DELETE FROM history_session WHERE key = ?1", [key])?;
    tx.execute("INSERT OR IGNORE INTO history_removed (key) VALUES (?1)", [key])?;
    Ok(())
}

fn put_stamp(
    tx: &Transaction<'_>,
    agent_id: &str,
    location: &SourceLocation,
    stamp: SourceStamp,
    state: &str,
    error: Option<&str>,
) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO history_stamp (agent_id, path, entry, len, modified_ms, state, error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
    )?
    .execute(params![
        agent_id,
        location.path.to_string_lossy(),
        location.entry,
        i64::try_from(stamp.len).unwrap_or(i64::MAX),
        stamp.modified_ms,
        state,
        error,
    ])
    .map(drop)
}

fn delete_stamp(tx: &Transaction<'_>, agent_id: &str, location: &SourceLocation) -> rusqlite::Result<()> {
    tx.execute(
        "DELETE FROM history_stamp WHERE agent_id = ?1 AND path = ?2 AND ifnull(entry, '') = ifnull(?3, '')",
        params![agent_id, location.path.to_string_lossy(), location.entry],
    )
    .map(drop)
}
