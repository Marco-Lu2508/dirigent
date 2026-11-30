//! The per-session event log: appending events in batches and folding them into transcripts.

use dirigent_types::{SessionEventKind, SessionId, Transcript};
use rusqlite::params;

use crate::error::StoreError;
use crate::store::Store;

impl Store {
    /// Appends events to a session's log in one transaction, numbering them after the last stored event.
    ///
    /// An empty slice is a no-op. If any event fails to write, none of them are stored.
    ///
    /// # Errors
    ///
    /// Fails if the session does not exist, an event cannot be serialised, or the database cannot be written.
    pub fn append_events(&self, id: &SessionId, events: &[SessionEventKind]) -> Result<(), StoreError> {
        if events.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let mut next_seq: i64 = tx
            .prepare_cached("SELECT COALESCE(MAX(seq), -1) + 1 FROM events WHERE session_id = ?1")?
            .query_row([id.as_str()], |row| row.get(0))?;
        {
            let mut insert =
                tx.prepare_cached("INSERT INTO events (session_id, seq, payload) VALUES (?1, ?2, ?3)")?;
            for event in events {
                let payload = serde_json::to_string(event)?;
                insert.execute(params![id.as_str(), next_seq, payload])?;
                next_seq += 1;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns a session's events in the order they were appended.
    ///
    /// A session with no events, or an unknown id, yields an empty list.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored event is not valid JSON.
    pub fn load_events(&self, id: &SessionId) -> Result<Vec<SessionEventKind>, StoreError> {
        let conn = self.conn()?;
        let payloads = conn
            .prepare_cached("SELECT payload FROM events WHERE session_id = ?1 ORDER BY seq ASC")?
            .query_map([id.as_str()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        payloads.iter().map(|payload| serde_json::from_str(payload).map_err(StoreError::from)).collect()
    }

    /// Builds a session's transcript by folding its stored events with [`Transcript::apply`].
    ///
    /// # Errors
    ///
    /// Fails for the same reasons as [`Store::load_events`].
    pub fn load_transcript(&self, id: &SessionId) -> Result<Transcript, StoreError> {
        let mut transcript = Transcript::new();
        for event in self.load_events(id)? {
            transcript.apply(&event);
        }
        Ok(transcript)
    }
}
