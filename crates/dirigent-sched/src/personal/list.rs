//! Bounded listing of personal agents, oldest first.

use dirigent_store::StoreError;
use rusqlite::params;

use super::{BrainRef, PersonalAgent, PersonalStore};
use crate::SchedError;

/// Smallest page of [`PersonalStore::list_agents`].
pub const AGENTS_MIN: usize = 1;
/// Largest page of [`PersonalStore::list_agents`].
pub const AGENTS_MAX: usize = 100;

impl PersonalStore {
    /// Lists up to `limit` personal agents, ordered by creation time then id.
    ///
    /// # Errors
    ///
    /// [`SchedError::InvalidPersonal`] when `limit` is outside [`AGENTS_MIN`] to [`AGENTS_MAX`]; a store error when the
    /// database cannot be read.
    pub fn list_agents(&self, limit: usize) -> Result<Vec<PersonalAgent>, SchedError> {
        if !(AGENTS_MIN..=AGENTS_MAX).contains(&limit) {
            return Err(SchedError::InvalidPersonal(format!(
                "limit must be {AGENTS_MIN} to {AGENTS_MAX}, got {limit}"
            )));
        }
        let fetch =
            i64::try_from(limit).map_err(|_| SchedError::InvalidPersonal("limit is too large".to_owned()))?;
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, persona, rules, brain_agent, brain_profile, created_at, updated_at \
                 FROM personal_agents ORDER BY created_at, id LIMIT ?1",
            )
            .map_err(|err| SchedError::Store(StoreError::Sqlite(err)))?;
        let rows = stmt
            .query_map(params![fetch], |r| {
                Ok(PersonalAgent {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    persona: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    rules: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    brain: BrainRef { agent_id: r.get(4)?, profile: r.get(5)? },
                    created_at: r.get(6)?,
                    updated_at: r.get(7)?,
                })
            })
            .map_err(|err| SchedError::Store(StoreError::Sqlite(err)))?;
        rows.collect::<Result<Vec<_>, _>>().map_err(|err| SchedError::Store(StoreError::Sqlite(err)))
    }
}
