//! Personal agents: a persona, rules and a brain reference, with a timeline and memory files that survive brain switches.
//!
//! The timeline lives in the `dirigent-store` database (`personal_timeline`); memory bodies are files under
//! `<data>/personal/<agent_id>/memory/`, see [`memory`]. Changing the brain only rewrites the `personal_agents` row.

use std::path::{Path, PathBuf};

use chrono::Utc;
use dirigent_store::Store;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use crate::SchedError;

pub mod handoff;
mod list;
pub mod memory;
pub mod turn;
mod update;

pub use handoff::{HandOff, HandOffReport};
pub use turn::{TurnReport, compact, compact_entry, compaction_due, turn};

/// Fixed prompt that asks the brain to compact the conversation. A constant, never user input.
pub const COMPACTION_PROMPT: &str = "Summarise this conversation so far in at most 2,000 words. Keep the decisions, \
the open questions and the owner's stated preferences. Reply with the summary only.";

/// Longest persona, in characters.
pub const MAX_PERSONA_CHARS: usize = 4_000;
/// Longest rules text, in characters.
pub const MAX_RULES_CHARS: usize = 4_000;
/// Most lines in the rules text.
pub const MAX_RULE_LINES: usize = 50;
/// Largest timeline body or memory file, in bytes.
pub const MAX_BODY_BYTES: usize = 64 * 1024;

/// The agent that does the work for a personal agent. Changing it never changes the timeline or the memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrainRef {
    /// Identifier of the agent definition.
    pub agent_id: String,
    /// Optional profile of that agent.
    pub profile: Option<String>,
}

/// A personal agent as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalAgent {
    /// Generated identifier; safe as a path component.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Persona text, at most [`MAX_PERSONA_CHARS`] characters.
    pub persona: String,
    /// Rules, one per line, at most [`MAX_RULE_LINES`] lines and [`MAX_RULES_CHARS`] characters.
    pub rules: String,
    /// The current brain.
    pub brain: BrainRef,
    /// Creation time, Unix milliseconds.
    pub created_at: i64,
    /// Last change time, Unix milliseconds.
    pub updated_at: i64,
}

/// Input for [`PersonalStore::create_agent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPersonalAgent {
    /// Display name.
    pub name: String,
    /// Persona text.
    pub persona: String,
    /// Rules, one per line.
    pub rules: String,
    /// Initial brain.
    pub brain: BrainRef,
}

/// Kind of a timeline entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A message in the conversation.
    Message,
    /// A hand-off to the brain or back.
    HandOff,
    /// A summary of earlier entries.
    Summary,
    /// A memory was written.
    Memory,
}

impl Kind {
    /// The stored spelling of the kind.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::HandOff => "hand_off",
            Self::Summary => "summary",
            Self::Memory => "memory",
        }
    }
}

/// One entry of a personal agent's timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    /// Row identifier.
    pub id: String,
    /// Agent the entry belongs to.
    pub agent_id: String,
    /// Position in the timeline, starting at 1.
    pub seq: i64,
    /// Kind as stored (`message`, `hand_off`, `summary` or `memory`).
    pub kind: String,
    /// Entry text.
    pub body: String,
    /// Creation time, Unix milliseconds.
    pub created_at: i64,
}

/// Store of personal agents: their rows, timelines and memory files.
#[derive(Debug, Clone)]
pub struct PersonalStore {
    db_path: PathBuf,
    data_root: PathBuf,
}

impl PersonalStore {
    /// Opens the database at `db_path` (migrations applied) with `data_root` as the root of memory files.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be opened or migrated.
    pub fn open(db_path: &Path, data_root: &Path) -> Result<Self, SchedError> {
        Store::open(db_path)?;
        Ok(Self { db_path: db_path.to_path_buf(), data_root: data_root.to_path_buf() })
    }

    /// Creates a personal agent with a generated id.
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::InvalidPersonal`] if a field breaks a rule, or with a store error.
    pub fn create_agent(&self, new: &NewPersonalAgent) -> Result<PersonalAgent, SchedError> {
        validate_text(&new.persona, &new.rules)?;
        if new.name.trim().is_empty() || new.brain.agent_id.trim().is_empty() {
            return Err(SchedError::InvalidPersonal("name and brain agent are required".into()));
        }
        let now = Utc::now().timestamp_millis();
        let id = Uuid::now_v7().as_simple().to_string();
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO personal_agents (id, name, persona, rules, brain_agent, brain_profile, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![id, new.name, new.persona, new.rules, new.brain.agent_id, new.brain.profile, now],
        )
        .map_err(db)?;
        Ok(PersonalAgent {
            id,
            name: new.name.clone(),
            persona: new.persona.clone(),
            rules: new.rules.clone(),
            brain: new.brain.clone(),
            created_at: now,
            updated_at: now,
        })
    }

    /// Reads a personal agent by id.
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::NotFound`] if no agent has the id.
    pub fn get_agent(&self, id: &str) -> Result<PersonalAgent, SchedError> {
        let conn = self.conn()?;
        let row = conn
            .query_row(
                "SELECT id, name, persona, rules, brain_agent, brain_profile, created_at, updated_at
                 FROM personal_agents WHERE id = ?1",
                [id],
                |r| {
                    Ok(PersonalAgent {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        persona: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                        rules: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                        brain: BrainRef { agent_id: r.get(4)?, profile: r.get(5)? },
                        created_at: r.get(6)?,
                        updated_at: r.get(7)?,
                    })
                },
            )
            .optional()
            .map_err(db)?;
        row.ok_or_else(|| SchedError::NotFound(format!("personal agent {id}")))
    }

    /// Changes the brain. The timeline and the memory files are not touched.
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::NotFound`] if no agent has the id.
    pub fn set_brain(&self, id: &str, brain: &BrainRef) -> Result<(), SchedError> {
        let now = Utc::now().timestamp_millis();
        let changed = self
            .conn()?
            .execute(
                "UPDATE personal_agents SET brain_agent = ?2, brain_profile = ?3, updated_at = ?4 WHERE id = ?1",
                params![id, brain.agent_id, brain.profile, now],
            )
            .map_err(db)?;
        if changed == 0 {
            return Err(SchedError::NotFound(format!("personal agent {id}")));
        }
        Ok(())
    }

    /// Appends an entry to the timeline. `seq` is `max(seq) + 1`, read and written in one immediate transaction.
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::InvalidPersonal`] for an oversized or invalid body, [`SchedError::NotFound`] for an
    /// unknown agent, or a store error.
    pub fn append(&self, agent: &str, kind: Kind, body: &str) -> Result<TimelineEntry, SchedError> {
        if body.len() > MAX_BODY_BYTES {
            return Err(SchedError::InvalidPersonal(format!("timeline body exceeds {MAX_BODY_BYTES} bytes")));
        }
        let now = Utc::now().timestamp_millis();
        let id = Uuid::now_v7().as_simple().to_string();
        let mut conn = self.conn()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
        let known: i64 = tx
            .query_row("SELECT COUNT(*) FROM personal_agents WHERE id = ?1", [agent], |r| r.get(0))
            .map_err(db)?;
        if known == 0 {
            return Err(SchedError::NotFound(format!("personal agent {agent}")));
        }
        let seq: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) + 1 FROM personal_timeline WHERE agent_id = ?1",
                [agent],
                |r| r.get(0),
            )
            .map_err(db)?;
        tx.execute(
            "INSERT INTO personal_timeline (id, agent_id, seq, kind, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, agent, seq, kind.as_str(), body, now],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(TimelineEntry {
            id,
            agent_id: agent.to_owned(),
            seq,
            kind: kind.as_str().to_owned(),
            body: body.to_owned(),
            created_at: now,
        })
    }

    /// Timeline of an agent, ordered by `seq`.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read.
    pub fn timeline(&self, agent: &str) -> Result<Vec<TimelineEntry>, SchedError> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, agent_id, seq, kind, body, created_at FROM personal_timeline
                 WHERE agent_id = ?1 ORDER BY seq",
            )
            .map_err(db)?;
        let rows = stmt
            .query_map([agent], |r| {
                Ok(TimelineEntry {
                    id: r.get(0)?,
                    agent_id: r.get(1)?,
                    seq: r.get(2)?,
                    kind: r.get(3)?,
                    body: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .map_err(db)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db)
    }

    /// Root of the data directory, where memory files live.
    #[must_use]
    pub fn data_root(&self) -> &Path {
        &self.data_root
    }

    /// Writes a memory file for the agent. See [`memory::write`].
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::UnsafePath`] for a symlinked or non-directory component, or
    /// [`SchedError::InvalidPersonal`] for an oversized body.
    pub fn write_memory(&self, agent: &str, body: &str) -> Result<memory::MemoryFile, SchedError> {
        memory::write(&self.data_root, agent, body)
    }

    /// Lists the memory files of the agent. See [`memory::list`].
    ///
    /// # Errors
    ///
    /// Fails with [`SchedError::UnsafePath`] if the memory directory is a symlink.
    pub fn memories(&self, agent: &str) -> Result<memory::MemoryList, SchedError> {
        memory::list(&self.data_root, agent)
    }

    fn conn(&self) -> Result<Connection, SchedError> {
        let conn = Connection::open(&self.db_path).map_err(db)?;
        conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(db)?;
        conn.pragma_update(None, "foreign_keys", true).map_err(db)?;
        Ok(conn)
    }
}

/// Checks the persona and rules limits.
fn validate_text(persona: &str, rules: &str) -> Result<(), SchedError> {
    if persona.chars().count() > MAX_PERSONA_CHARS {
        return Err(SchedError::InvalidPersonal(format!("persona exceeds {MAX_PERSONA_CHARS} characters")));
    }
    if rules.chars().count() > MAX_RULES_CHARS {
        return Err(SchedError::InvalidPersonal(format!("rules exceed {MAX_RULES_CHARS} characters")));
    }
    if rules.lines().count() > MAX_RULE_LINES {
        return Err(SchedError::InvalidPersonal(format!("rules exceed {MAX_RULE_LINES} lines")));
    }
    Ok(())
}

fn db(e: rusqlite::Error) -> SchedError {
    SchedError::Store(dirigent_store::StoreError::Sqlite(e))
}
