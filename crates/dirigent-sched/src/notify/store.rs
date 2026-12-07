//! Subscription store: the `push_subscriptions` table (migration 0011). Each call opens its own connection on the
//! blocking pool, the same way the automation store does, so no lock is shared across await points.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

use super::Subscription;
use crate::SchedError;

/// Subscriptions on the database at one path.
#[derive(Debug, Clone)]
pub struct SubscriptionStore {
    path: PathBuf,
}

impl SubscriptionStore {
    /// Opens the database at `path`, applying pending migrations through [`dirigent_store::Store::open`].
    ///
    /// # Errors
    ///
    /// Fails if the store cannot be opened or migrated.
    pub fn open(path: &Path) -> Result<Self, SchedError> {
        dirigent_store::Store::open(path)?;
        Ok(Self { path: path.to_path_buf() })
    }

    /// Inserts a subscription, or updates the keys of the row that has the same endpoint.
    ///
    /// # Errors
    ///
    /// Fails on a database or blocking-task error.
    pub async fn insert(&self, endpoint: &str, p256dh: &str, auth: &str) -> Result<Subscription, SchedError> {
        let (path, endpoint, p256dh, auth) =
            (self.path.clone(), endpoint.to_owned(), p256dh.to_owned(), auth.to_owned());
        run(move || {
            let conn = open_conn(&path)?;
            let id = Uuid::new_v4().to_string();
            let now = now_ms();
            conn.execute(
                "INSERT INTO push_subscriptions (id, endpoint, p256dh, auth, created_at_ms) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(endpoint) DO UPDATE SET p256dh = excluded.p256dh, auth = excluded.auth",
                params![id, endpoint, p256dh, auth, now],
            )
            .map_err(|e| db(&e))?;
            conn.query_row(
                "SELECT id, endpoint, p256dh, auth, created_at_ms FROM push_subscriptions WHERE endpoint = ?1",
                [&endpoint],
                row_to_sub,
            )
            .map_err(|e| db(&e))
        })
        .await
    }

    /// Deletes the subscription with `id`. Returns whether a row was removed.
    ///
    /// # Errors
    ///
    /// Fails on a database or blocking-task error.
    pub async fn delete(&self, id: &str) -> Result<bool, SchedError> {
        let (path, id) = (self.path.clone(), id.to_owned());
        run(move || {
            let conn = open_conn(&path)?;
            let removed =
                conn.execute("DELETE FROM push_subscriptions WHERE id = ?1", [id]).map_err(|e| db(&e))?;
            Ok(removed > 0)
        })
        .await
    }

    /// Lists every subscription, oldest first.
    ///
    /// # Errors
    ///
    /// Fails on a database or blocking-task error.
    pub async fn list(&self) -> Result<Vec<Subscription>, SchedError> {
        let path = self.path.clone();
        run(move || {
            let conn = open_conn(&path)?;
            let mut stmt = conn
                .prepare("SELECT id, endpoint, p256dh, auth, created_at_ms FROM push_subscriptions ORDER BY created_at_ms, id")
                .map_err(|e| db(&e))?;
            let rows = stmt.query_map([], row_to_sub).map_err(|e| db(&e))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(|e| db(&e))
        })
        .await
    }

    /// The subscription with `id`, if any.
    ///
    /// # Errors
    ///
    /// Fails on a database or blocking-task error.
    pub async fn get(&self, id: &str) -> Result<Option<Subscription>, SchedError> {
        let (path, id) = (self.path.clone(), id.to_owned());
        run(move || {
            let conn = open_conn(&path)?;
            conn.query_row(
                "SELECT id, endpoint, p256dh, auth, created_at_ms FROM push_subscriptions WHERE id = ?1",
                [id],
                row_to_sub,
            )
            .optional()
            .map_err(|e| db(&e))
        })
        .await
    }
}

fn open_conn(path: &Path) -> Result<Connection, SchedError> {
    let conn = Connection::open(path).map_err(|e| db(&e))?;
    conn.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| db(&e))?;
    Ok(conn)
}

fn row_to_sub(row: &rusqlite::Row<'_>) -> rusqlite::Result<Subscription> {
    Ok(Subscription {
        id: row.get(0)?,
        endpoint: row.get(1)?,
        p256dh: row.get(2)?,
        auth: row.get(3)?,
        created_at_ms: row.get(4)?,
    })
}

fn db(err: &rusqlite::Error) -> SchedError {
    SchedError::Io(format!("push store: {err}"))
}

async fn run<T, F>(f: F) -> Result<T, SchedError>
where
    F: FnOnce() -> Result<T, SchedError> + Send + 'static,
    T: Send + 'static,
{
    tokio::task::spawn_blocking(f).await.map_err(|e| SchedError::Io(format!("push store task: {e}")))?
}

fn now_ms() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}
