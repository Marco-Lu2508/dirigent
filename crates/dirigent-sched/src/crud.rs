//! CRUD of saved automations on the `automations` table (migration `0006_sched.sql`).
//!
//! Every write validates the draft through [`crate::automation`] before it touches the table. Names are unique (exact
//! match) and checked in the same immediate transaction as the write. Every call takes `now` from the caller, so the
//! facade and the tests drive the clock.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, Utc};
use dirigent_types::{AgentBinding, Automation, AutomationDraft};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};
use uuid::Uuid;

use crate::SchedError;
use crate::automation::{self, pause, resume};
use crate::store::AutomationStore;

/// Smallest page size of [`AutomationStore::list`].
pub const LIST_MIN: usize = 1;
/// Largest page size of [`AutomationStore::list`].
pub const LIST_MAX: usize = 100;

/// How long a statement waits for a lock held by another connection before it fails.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// One page of automations, in id order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationPage {
    /// The automations of this page.
    pub items: Vec<Automation>,
    /// Pass this to the next call to get the page after this one; `None` when the list is exhausted.
    pub next_cursor: Option<String>,
}

impl AutomationStore {
    /// Creates an automation from a draft that carries no id. The server assigns the id.
    ///
    /// # Errors
    ///
    /// [`SchedError::InvalidAutomation`] for a draft with an id or a refused field, [`SchedError::InvalidCron`] and
    /// [`SchedError::InvalidZone`] for the schedule, [`SchedError::Conflict`] for a name in use.
    pub async fn create(&self, draft: AutomationDraft, now: DateTime<Utc>) -> Result<Automation, SchedError> {
        let path = self.path().to_path_buf();
        blocking(move || create_blocking(&path, &draft, now)).await
    }

    /// Lists automations in id order, at most `limit` (between [`LIST_MIN`] and [`LIST_MAX`]) per page.
    ///
    /// # Errors
    ///
    /// [`SchedError::InvalidAutomation`] for a `limit` out of range; store errors otherwise.
    pub async fn list(&self, cursor: Option<String>, limit: usize) -> Result<AutomationPage, SchedError> {
        let path = self.path().to_path_buf();
        blocking(move || list_blocking(&path, cursor.as_deref(), limit)).await
    }

    /// Reads one automation by id.
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] if no automation has the id.
    pub async fn get(&self, id: &str) -> Result<Automation, SchedError> {
        let path = self.path().to_path_buf();
        let id = id.to_owned();
        blocking(move || {
            let conn = connect(&path)?;
            get_blocking(&conn, &id)
        })
        .await
    }

    /// Replaces the fields of an existing automation. The draft must carry the id. `last_run_utc` is kept.
    ///
    /// # Errors
    ///
    /// [`SchedError::InvalidAutomation`] when the id is missing or a field is refused, [`SchedError::NotFound`] for an
    /// unknown id, [`SchedError::Conflict`] for a name used by another automation.
    pub async fn update(&self, draft: AutomationDraft, now: DateTime<Utc>) -> Result<Automation, SchedError> {
        let path = self.path().to_path_buf();
        blocking(move || update_blocking(&path, &draft, now)).await
    }

    /// Removes an automation and its run rows.
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] if no automation has the id.
    pub async fn delete(&self, id: &str) -> Result<(), SchedError> {
        let path = self.path().to_path_buf();
        let id = id.to_owned();
        blocking(move || {
            let conn = connect(&path)?;
            let removed = conn.execute("DELETE FROM automations WHERE id = ?1", [&id]).map_err(db)?;
            if removed == 0 {
                return Err(SchedError::NotFound(format!("automation {id}")));
            }
            Ok(())
        })
        .await
    }

    /// Pauses (`paused = true`) or resumes an automation. Resuming computes the next fire from `now`.
    ///
    /// # Errors
    ///
    /// [`SchedError::NotFound`] for an unknown id; the errors of [`automation::resume`] for a stored schedule that is
    /// no longer valid.
    pub async fn set_paused(
        &self,
        id: &str,
        paused: bool,
        now: DateTime<Utc>,
    ) -> Result<Automation, SchedError> {
        let path = self.path().to_path_buf();
        let id = id.to_owned();
        blocking(move || set_paused_blocking(&path, &id, paused, now)).await
    }
}

/// Runs a store call on the blocking pool.
async fn blocking<T, F>(work: F) -> Result<T, SchedError>
where
    F: FnOnce() -> Result<T, SchedError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(|err| {
        SchedError::Store(dirigent_store::StoreError::Rejected(format!("background task failed: {err}")))
    })?
}

fn db(err: rusqlite::Error) -> SchedError {
    SchedError::Store(dirigent_store::StoreError::Sqlite(err))
}

fn corrupt(what: &str) -> SchedError {
    SchedError::Store(dirigent_store::StoreError::Rejected(format!("stored {what} is invalid")))
}

fn invalid(message: &str) -> SchedError {
    SchedError::InvalidAutomation(message.to_owned())
}

fn connect(path: &Path) -> Result<Connection, SchedError> {
    let conn = Connection::open(path).map_err(db)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(db)?;
    conn.pragma_update(None, "foreign_keys", true).map_err(db)?;
    Ok(conn)
}

fn create_blocking(
    path: &Path,
    draft: &AutomationDraft,
    now: DateTime<Utc>,
) -> Result<Automation, SchedError> {
    if draft.id.is_some() {
        return Err(invalid("a new automation must not carry an id"));
    }
    let mut automation = automation::from_draft(draft, now)?;
    automation.id = Uuid::now_v7().as_simple().to_string();
    let mut conn = connect(path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
    ensure_name_free(&tx, &automation.name, None)?;
    let now_ms = now.timestamp_millis();
    tx.execute(
        "INSERT INTO automations \
         (id, name, prompt, agent_json, cwd, zone, cron, enabled, next_run_utc, last_run_utc, created_at, updated_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10, ?10)",
        params![
            automation.id,
            automation.name,
            automation.prompt,
            agent_json(&automation.agent)?,
            automation.cwd,
            automation.zone,
            automation.cron,
            automation.enabled,
            next_ms(&automation)?,
            now_ms,
        ],
    )
    .map_err(db)?;
    tx.commit().map_err(db)?;
    Ok(automation)
}

fn update_blocking(
    path: &Path,
    draft: &AutomationDraft,
    now: DateTime<Utc>,
) -> Result<Automation, SchedError> {
    let id = draft.id.clone().ok_or_else(|| invalid("an update needs the automation id"))?;
    let mut next = automation::from_draft(draft, now)?;
    let mut conn = connect(path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
    let existing = get_blocking(&tx, &id)?;
    ensure_name_free(&tx, &next.name, Some(&id))?;
    next.last_run_utc = existing.last_run_utc;
    write_row(&tx, &next, now.timestamp_millis())?;
    tx.commit().map_err(db)?;
    Ok(next)
}

fn set_paused_blocking(
    path: &Path,
    id: &str,
    paused: bool,
    now: DateTime<Utc>,
) -> Result<Automation, SchedError> {
    let mut conn = connect(path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(db)?;
    let mut automation = get_blocking(&tx, id)?;
    if paused {
        pause(&mut automation);
    } else {
        resume(&mut automation, now)?;
    }
    write_row(&tx, &automation, now.timestamp_millis())?;
    tx.commit().map_err(db)?;
    Ok(automation)
}

fn list_blocking(path: &Path, cursor: Option<&str>, limit: usize) -> Result<AutomationPage, SchedError> {
    if !(LIST_MIN..=LIST_MAX).contains(&limit) {
        return Err(invalid(&format!("limit must be {LIST_MIN} to {LIST_MAX}, got {limit}")));
    }
    let conn = connect(path)?;
    let fetch = i64::try_from(limit + 1).map_err(|_| corrupt("page limit"))?;
    let raw: Vec<RawRow> = {
        let mut stmt = conn
            .prepare(&format!("{SELECT} WHERE (?1 IS NULL OR id > ?1) ORDER BY id LIMIT ?2"))
            .map_err(db)?;
        let rows = stmt.query_map(params![cursor, fetch], read_raw).map_err(db)?;
        rows.collect::<Result<_, _>>().map_err(db)?
    };
    let has_more = raw.len() > limit;
    let items = raw.into_iter().take(limit).map(RawRow::into_automation).collect::<Result<Vec<_>, _>>()?;
    let next_cursor = if has_more { items.last().map(|a| a.id.clone()) } else { None };
    Ok(AutomationPage { items, next_cursor })
}

/// Fails with [`SchedError::Conflict`] when another automation (not `except`) already has the name.
fn ensure_name_free(conn: &Connection, name: &str, except: Option<&str>) -> Result<(), SchedError> {
    let taken: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM automations WHERE name = ?1 AND (?2 IS NULL OR id <> ?2)",
            params![name, except],
            |row| row.get(0),
        )
        .map_err(db)?;
    if taken > 0 {
        return Err(SchedError::Conflict(format!("an automation named {name:?} already exists")));
    }
    Ok(())
}

const SELECT: &str = "SELECT id, name, prompt, agent_json, cwd, zone, cron, enabled, next_run_utc, last_run_utc \
                      FROM automations";

fn get_blocking(conn: &Connection, id: &str) -> Result<Automation, SchedError> {
    conn.query_row(&format!("{SELECT} WHERE id = ?1"), [id], read_raw)
        .optional()
        .map_err(db)?
        .ok_or_else(|| SchedError::NotFound(format!("automation {id}")))?
        .into_automation()
}

/// Writes every mutable column of an automation. Rows that do not exist are reported as not found.
fn write_row(conn: &Connection, automation: &Automation, now_ms: i64) -> Result<(), SchedError> {
    let changed = conn
        .execute(
            "UPDATE automations SET name = ?2, prompt = ?3, agent_json = ?4, cwd = ?5, zone = ?6, cron = ?7, \
             enabled = ?8, next_run_utc = ?9, updated_at = ?10 WHERE id = ?1",
            params![
                automation.id,
                automation.name,
                automation.prompt,
                agent_json(&automation.agent)?,
                automation.cwd,
                automation.zone,
                automation.cron,
                automation.enabled,
                next_ms(automation)?,
                now_ms,
            ],
        )
        .map_err(db)?;
    if changed == 0 {
        return Err(SchedError::NotFound(format!("automation {}", automation.id)));
    }
    Ok(())
}

fn agent_json(agent: &AgentBinding) -> Result<String, SchedError> {
    serde_json::to_string(agent).map_err(|_| corrupt("agent binding"))
}

/// The next fire as Unix milliseconds, from the RFC 3339 string the model keeps.
fn next_ms(automation: &Automation) -> Result<Option<i64>, SchedError> {
    automation
        .next_run_utc
        .as_deref()
        .map(|text| {
            DateTime::parse_from_rfc3339(text)
                .map(|at| at.timestamp_millis())
                .map_err(|_| corrupt("next_run_utc"))
        })
        .transpose()
}

/// A stored row before its JSON and time columns are decoded.
struct RawRow {
    id: String,
    name: String,
    prompt: String,
    agent_json: String,
    cwd: String,
    zone: String,
    cron: Option<String>,
    enabled: bool,
    next_ms: Option<i64>,
    last_ms: Option<i64>,
}

fn read_raw(row: &Row<'_>) -> rusqlite::Result<RawRow> {
    Ok(RawRow {
        id: row.get(0)?,
        name: row.get(1)?,
        prompt: row.get(2)?,
        agent_json: row.get(3)?,
        cwd: row.get(4)?,
        zone: row.get(5)?,
        cron: row.get(6)?,
        enabled: row.get::<_, i64>(7)? != 0,
        next_ms: row.get(8)?,
        last_ms: row.get(9)?,
    })
}

impl RawRow {
    fn into_automation(self) -> Result<Automation, SchedError> {
        let agent: AgentBinding =
            serde_json::from_str(&self.agent_json).map_err(|_| corrupt("agent binding"))?;
        Ok(Automation {
            id: self.id,
            name: self.name,
            prompt: self.prompt,
            agent,
            cwd: self.cwd,
            zone: self.zone,
            cron: self.cron,
            enabled: self.enabled,
            next_run_utc: self.next_ms.map(ms_to_rfc).transpose()?,
            last_run_utc: self.last_ms.map(ms_to_rfc).transpose()?,
        })
    }
}

fn ms_to_rfc(ms: i64) -> Result<String, SchedError> {
    DateTime::from_timestamp_millis(ms).map(|at| at.to_rfc3339()).ok_or_else(|| corrupt("timestamp"))
}
