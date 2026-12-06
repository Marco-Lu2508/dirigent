//! Quick messages: saved texts the user inserts into the composer. Table `quick_messages` (migration 0004).
//!
//! Limits (decision D1): title 1 to 80 characters, body 1 to 8,000 characters, at most 200 rows, and a shortcut
//! that is unique when set and matches `[a-z0-9-]{1,16}`.

use dirigent_types::{QuickMessage, QuickMessageDraft, QuickMessageId, QuickMessagePatch};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::error::StoreError;
use crate::orch::now_ms;
use crate::projects::map_constraint;
use crate::store::Store;

/// Most quick messages the store keeps.
pub const QUICK_MESSAGE_CAP: i64 = 200;
const TITLE_MAX: usize = 80;
const BODY_MAX: usize = 8_000;
const SHORTCUT_MAX: usize = 16;

const COLUMNS: &str = "id, title, body, shortcut, created_at_ms, updated_at_ms";

/// Checks the title, body and shortcut against the D1 limits. Nothing is written when a check fails.
fn check_fields(title: &str, body: &str, shortcut: Option<&str>) -> Result<(), StoreError> {
    let title_len = title.chars().count();
    if !(1..=TITLE_MAX).contains(&title_len) {
        return Err(StoreError::Rejected(format!("title must be 1 to {TITLE_MAX} characters")));
    }
    let body_len = body.chars().count();
    if !(1..=BODY_MAX).contains(&body_len) {
        return Err(StoreError::Rejected(format!("body must be 1 to {BODY_MAX} characters")));
    }
    if let Some(text) = shortcut {
        let valid = (1..=SHORTCUT_MAX).contains(&text.len())
            && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return Err(StoreError::Rejected(format!(
                "shortcut must be 1 to {SHORTCUT_MAX} characters from a-z, 0-9 and '-'"
            )));
        }
    }
    Ok(())
}

/// Message for a duplicate shortcut; the UNIQUE constraint only fires when a shortcut is set.
fn duplicate_shortcut(shortcut: Option<&str>) -> String {
    format!("a quick message with shortcut {:?} already exists", shortcut.unwrap_or_default())
}

fn from_row(row: &Row<'_>) -> rusqlite::Result<QuickMessage> {
    Ok(QuickMessage {
        id: QuickMessageId::new(row.get::<_, String>(0)?),
        title: row.get(1)?,
        body: row.get(2)?,
        shortcut: row.get(3)?,
        created_at_ms: row.get(4)?,
        updated_at_ms: row.get(5)?,
    })
}

/// Reads one quick message on an open connection.
fn get_in(conn: &Connection, id: &QuickMessageId) -> Result<Option<QuickMessage>, StoreError> {
    let mut stmt = conn.prepare_cached(&format!("SELECT {COLUMNS} FROM quick_messages WHERE id = ?1"))?;
    let found = stmt.query_row([id.as_str()], from_row).optional()?;
    Ok(found)
}

impl Store {
    /// Creates a quick message and returns it with its identifier and times.
    ///
    /// # Errors
    ///
    /// - [`StoreError::Rejected`] if the title, body or shortcut breaks a D1 limit.
    /// - [`StoreError::Conflict`] if 200 quick messages already exist or the shortcut is taken.
    pub fn create_quick_message(&self, draft: &QuickMessageDraft) -> Result<QuickMessage, StoreError> {
        check_fields(&draft.title, &draft.body, draft.shortcut.as_deref())?;
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let rows: i64 = tx.query_row("SELECT COUNT(*) FROM quick_messages", [], |row| row.get(0))?;
        if rows >= QUICK_MESSAGE_CAP {
            return Err(StoreError::Conflict(format!("quick message limit reached ({QUICK_MESSAGE_CAP})")));
        }
        let now = now_ms();
        let id = QuickMessageId::new(uuid::Uuid::now_v7().to_string());
        tx.prepare_cached(
            "INSERT INTO quick_messages (id, title, body, shortcut, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        )?
        .execute(params![id.as_str(), draft.title, draft.body, draft.shortcut, now])
        .map_err(|err| map_constraint(err, || duplicate_shortcut(draft.shortcut.as_deref())))?;
        tx.commit()?;
        Ok(QuickMessage {
            id,
            title: draft.title.clone(),
            body: draft.body.clone(),
            shortcut: draft.shortcut.clone(),
            created_at_ms: now,
            updated_at_ms: now,
        })
    }

    /// Changes the fields a patch sets and returns the stored message. The change time always moves forward.
    ///
    /// # Errors
    ///
    /// - [`StoreError::NotFound`] if no quick message has this identifier.
    /// - [`StoreError::Rejected`] if the new values break a D1 limit; the row stays as it was.
    /// - [`StoreError::Conflict`] if the new shortcut is taken by another quick message.
    pub fn update_quick_message(
        &self,
        id: &QuickMessageId,
        patch: &QuickMessagePatch,
    ) -> Result<QuickMessage, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let current = get_in(&tx, id)?.ok_or_else(|| StoreError::NotFound(format!("quick message {id}")))?;
        let created_at_ms = current.created_at_ms;
        let previous_updated_at_ms = current.updated_at_ms;
        let title = patch.title.clone().unwrap_or(current.title);
        let body = patch.body.clone().unwrap_or(current.body);
        let shortcut = match &patch.shortcut {
            None => current.shortcut,
            Some(new) => new.clone(),
        };
        check_fields(&title, &body, shortcut.as_deref())?;
        let updated_at_ms = now_ms().max(previous_updated_at_ms.saturating_add(1));
        tx.prepare_cached(
            "UPDATE quick_messages SET title = ?2, body = ?3, shortcut = ?4, updated_at_ms = ?5 WHERE id = ?1",
        )?
        .execute(params![id.as_str(), title, body, shortcut, updated_at_ms])
        .map_err(|err| map_constraint(err, || duplicate_shortcut(shortcut.as_deref())))?;
        tx.commit()?;
        Ok(QuickMessage { id: id.clone(), title, body, shortcut, created_at_ms, updated_at_ms })
    }

    /// Deletes a quick message.
    ///
    /// # Errors
    ///
    /// [`StoreError::NotFound`] if no quick message has this identifier.
    pub fn delete_quick_message(&self, id: &QuickMessageId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let removed =
            conn.prepare_cached("DELETE FROM quick_messages WHERE id = ?1")?.execute([id.as_str()])?;
        if removed == 0 {
            return Err(StoreError::NotFound(format!("quick message {id}")));
        }
        Ok(())
    }

    /// Lists all quick messages, ordered by title ascending, case-insensitive.
    ///
    /// # Errors
    ///
    /// [`StoreError`] if the database cannot be read.
    pub fn list_quick_messages(&self) -> Result<Vec<QuickMessage>, StoreError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT {COLUMNS} FROM quick_messages ORDER BY title COLLATE NOCASE ASC, id ASC"
        ))?;
        let rows = stmt.query_map([], from_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
