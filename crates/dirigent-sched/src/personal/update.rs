//! Update of a personal agent's persona, rules and brain. The timeline and the memory files are kept.

use chrono::Utc;
use rusqlite::params;

use super::{BrainRef, PersonalAgent, PersonalStore, db, validate_text};
use crate::SchedError;

impl PersonalStore {
    /// Changes the persona, the rules and the brain of an agent and returns the stored agent. The name, the timeline
    /// and the memory files are not touched.
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::InvalidPersonal`] if the persona or rules break a limit or the brain agent is empty,
    /// [`SchedError::NotFound`] if no agent has the id, or a store error.
    pub fn update_agent(
        &self,
        id: &str,
        persona: &str,
        rules: &str,
        brain: &BrainRef,
    ) -> Result<PersonalAgent, SchedError> {
        validate_text(persona, rules)?;
        if brain.agent_id.trim().is_empty() {
            return Err(SchedError::InvalidPersonal("brain agent is required".into()));
        }
        let now = Utc::now().timestamp_millis();
        let changed = self
            .conn()?
            .execute(
                "UPDATE personal_agents SET persona = ?2, rules = ?3, brain_agent = ?4, brain_profile = ?5,
                 updated_at = ?6 WHERE id = ?1",
                params![id, persona, rules, brain.agent_id, brain.profile, now],
            )
            .map_err(db)?;
        if changed == 0 {
            return Err(SchedError::NotFound(format!("personal agent {id}")));
        }
        self.get_agent(id)
    }
}
