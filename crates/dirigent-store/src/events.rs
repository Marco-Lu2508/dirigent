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
    /// Fails if the database cannot be read or a stored event is not valid JSON. This strict form suits callers
    /// that must not silently lose events (forking); transcript readers should prefer
    /// [`Store::load_events_tolerant`].
    pub fn load_events(&self, id: &SessionId) -> Result<Vec<SessionEventKind>, StoreError> {
        let conn = self.conn()?;
        let payloads = conn
            .prepare_cached("SELECT payload FROM events WHERE session_id = ?1 ORDER BY seq ASC")?
            .query_map([id.as_str()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        payloads.iter().map(|payload| serde_json::from_str(payload).map_err(StoreError::from)).collect()
    }

    /// Like [`Store::load_events`], but payloads that cannot be decoded (corrupt, or written by a newer build)
    /// are skipped and counted instead of failing the whole read: `(events, corrupt_payloads_skipped)`. Other
    /// sessions are unaffected either way; this variant also keeps one damaged payload from bricking its own
    /// session's transcript.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn load_events_tolerant(&self, id: &SessionId) -> Result<(Vec<SessionEventKind>, usize), StoreError> {
        let conn = self.conn()?;
        let payloads = conn
            .prepare_cached("SELECT payload FROM events WHERE session_id = ?1 ORDER BY seq ASC")?
            .query_map([id.as_str()], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut events = Vec::with_capacity(payloads.len());
        let mut corrupt = 0usize;
        for payload in &payloads {
            match serde_json::from_str::<SessionEventKind>(payload) {
                Ok(event) => events.push(event),
                Err(_) => corrupt += 1,
            }
        }
        Ok((events, corrupt))
    }

    /// Builds a session's transcript by folding its stored events with [`Transcript::apply`]. Payloads that
    /// cannot be decoded are skipped (see [`Store::load_events_tolerant`]) so one corrupt entry cannot brick the
    /// rest of the transcript; use [`Store::load_transcript_tolerant`] to learn how many were skipped.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn load_transcript(&self, id: &SessionId) -> Result<Transcript, StoreError> {
        Ok(self.load_transcript_tolerant(id)?.0)
    }

    /// Like [`Store::load_transcript`], but also returns how many event payloads were skipped as corrupt.
    ///
    /// # Errors
    ///
    /// Fails only when the database itself cannot be read.
    pub fn load_transcript_tolerant(&self, id: &SessionId) -> Result<(Transcript, usize), StoreError> {
        let (events, corrupt) = self.load_events_tolerant(id)?;
        let mut transcript = Transcript::new();
        for event in &events {
            transcript.apply(event);
        }
        Ok((transcript, corrupt))
    }
}
