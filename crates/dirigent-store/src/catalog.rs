//! Catalog storage: agents the user added (`agent_defs`), per-agent overrides (`agent_state`) and the last picks of
//! each agent's controls (`agent_state.default_picks`). Migration `0003_catalog.sql` creates the tables.

use std::collections::BTreeMap;

use dirigent_types::{AgentId, AgentSource, AgentSpec, AgentState, ControlValue, SourcePreference};
use rusqlite::{OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::StoreError;
use crate::store::Store;

/// One row of `agent_defs`: an agent that is not built in and not in the agents file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDefRow {
    /// The agent's id; also `spec.id`.
    pub id: AgentId,
    /// Where it came from: `Registry`, `Distribution` or `Command` (the table refuses other values).
    pub source: AgentSource,
    /// The catalog entry.
    pub spec: AgentSpec,
    /// Creation time, milliseconds since the Unix epoch.
    pub created_at_ms: i64,
    /// Last change, milliseconds since the Unix epoch.
    pub updated_at_ms: i64,
}

/// A plain enum as the text the table stores (`"registry"`, `"auto"`, ...).
fn enum_text<T: Serialize>(value: &T) -> Result<String, StoreError> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(text) => Ok(text),
        other => Ok(other.to_string()),
    }
}

fn from_enum_text<T: DeserializeOwned>(text: &str) -> Result<T, StoreError> {
    Ok(serde_json::from_value(serde_json::Value::String(text.to_owned()))?)
}

fn def_from_row(row: &Row<'_>) -> rusqlite::Result<(String, String, String, i64, i64)> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
}

impl Store {
    /// Every user-added agent, oldest first.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored spec is not valid JSON.
    pub fn list_agent_defs(&self) -> Result<Vec<AgentDefRow>, StoreError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(
            "SELECT id, source, spec, created_at_ms, updated_at_ms FROM agent_defs ORDER BY created_at_ms, id",
        )?;
        let raw = stmt.query_map([], def_from_row)?.collect::<Result<Vec<_>, _>>()?;
        raw.into_iter()
            .map(|(id, source, spec, created_at_ms, updated_at_ms)| {
                Ok(AgentDefRow {
                    id: AgentId::new(id),
                    source: from_enum_text(&source)?,
                    spec: serde_json::from_str(&spec)?,
                    created_at_ms,
                    updated_at_ms,
                })
            })
            .collect()
    }

    /// Inserts or replaces an agent definition; `created_at_ms` of an existing row is kept.
    ///
    /// # Errors
    ///
    /// Fails if the spec cannot be serialised or the database cannot be written (including a `source` other than
    /// registry, distribution or command).
    pub fn put_agent_def(&self, row: &AgentDefRow) -> Result<(), StoreError> {
        let spec = serde_json::to_string(&row.spec)?;
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO agent_defs (id, source, spec, created_at_ms, updated_at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET source = excluded.source, spec = excluded.spec,
                                            updated_at_ms = excluded.updated_at_ms",
        )?
        .execute(params![row.id.as_str(), enum_text(&row.source)?, spec, row.created_at_ms, row.updated_at_ms])?;
        Ok(())
    }

    /// Deletes an agent definition and its overrides. Deleting an unknown id is not an error.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn delete_agent_def(&self, id: &AgentId) -> Result<(), StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM agent_defs WHERE id = ?1", [id.as_str()])?;
        tx.execute("DELETE FROM agent_state WHERE agent_id = ?1", [id.as_str()])?;
        tx.commit()?;
        Ok(())
    }

    /// The overrides of one agent, or `None` when the user never changed any.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored value is malformed.
    pub fn agent_state(&self, id: &AgentId) -> Result<Option<AgentState>, StoreError> {
        let conn = self.conn()?;
        let raw = conn
            .prepare_cached(
                "SELECT enabled, pinned_version, hold, source_preference, method, args, env, secret_names
                 FROM agent_state WHERE agent_id = ?1",
            )?
            .query_row([id.as_str()], |row| {
                Ok((
                    row.get::<_, bool>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, String>(6)?,
                    row.get::<_, String>(7)?,
                ))
            })
            .optional()?;
        let Some((enabled, pinned_version, hold, preference, method, args, env, secret_names)) = raw else {
            return Ok(None);
        };
        Ok(Some(AgentState {
            enabled,
            pinned_version,
            hold,
            source_preference: from_enum_text::<SourcePreference>(&preference)?,
            method: method.as_deref().map(from_enum_text).transpose()?,
            args: args.as_deref().map(serde_json::from_str).transpose()?,
            env: serde_json::from_str(&env)?,
            secret_names: serde_json::from_str(&secret_names)?,
        }))
    }

    /// Stores the overrides of one agent. The agent's picks are left alone.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn put_agent_state(&self, id: &AgentId, state: &AgentState) -> Result<(), StoreError> {
        let method = state.method.as_ref().map(enum_text).transpose()?;
        let args = state.args.as_ref().map(serde_json::to_string).transpose()?;
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO agent_state
                 (agent_id, enabled, pinned_version, hold, source_preference, method, args, env, secret_names)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (agent_id) DO UPDATE SET enabled = excluded.enabled,
                 pinned_version = excluded.pinned_version, hold = excluded.hold,
                 source_preference = excluded.source_preference, method = excluded.method, args = excluded.args,
                 env = excluded.env, secret_names = excluded.secret_names",
        )?
        .execute(params![
            id.as_str(),
            state.enabled,
            state.pinned_version,
            state.hold,
            enum_text(&state.source_preference)?,
            method,
            args,
            serde_json::to_string(&state.env)?,
            serde_json::to_string(&state.secret_names)?,
        ])?;
        Ok(())
    }

    /// The last picks of an agent's controls, keyed by control id. Empty when there are none.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or the stored picks are malformed.
    pub fn default_picks(&self, id: &AgentId) -> Result<BTreeMap<String, ControlValue>, StoreError> {
        let conn = self.conn()?;
        let raw = conn
            .prepare_cached("SELECT default_picks FROM agent_state WHERE agent_id = ?1")?
            .query_row([id.as_str()], |row| row.get::<_, String>(0))
            .optional()?;
        raw.map_or_else(|| Ok(BTreeMap::new()), |text| Ok(serde_json::from_str(&text)?))
    }

    /// Stores the picks of an agent's controls. The agent's other overrides are left alone (a row with the default
    /// overrides is created when there is none).
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn put_default_picks(
        &self,
        id: &AgentId,
        picks: &BTreeMap<String, ControlValue>,
    ) -> Result<(), StoreError> {
        let conn = self.conn()?;
        conn.prepare_cached(
            "INSERT INTO agent_state (agent_id, default_picks) VALUES (?1, ?2)
             ON CONFLICT (agent_id) DO UPDATE SET default_picks = excluded.default_picks",
        )?
        .execute(params![id.as_str(), serde_json::to_string(picks)?])?;
        Ok(())
    }
}
