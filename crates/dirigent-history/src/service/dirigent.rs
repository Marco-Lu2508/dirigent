//! Sessions Dirigent drove itself, fed to the service by the server.

use std::path::PathBuf;

use dirigent_types::Transcript;

use super::indexing::committed;
use super::notifier::Notifier;
use super::{Core, sql};
use crate::catalog::CatalogEntry;
use crate::error::HistoryError;
use crate::meta::{SessionMeta, SourceLocation};
use crate::registry::ScanDiff;

/// Scheme of the pseudo-location a Dirigent-only session gets, so that it has the unique location every
/// catalog row needs without being mistaken for a file of an agent's store.
const SCHEME: &str = "dirigent://";

/// A session handed to [`super::HistoryService::upsert_dirigent`].
pub(super) struct Fed {
    pub(super) meta: Box<SessionMeta>,
    pub(super) transcript: Box<Transcript>,
    pub(super) dirigent_session: String,
}

/// Whether `location` is the pseudo-location of a Dirigent-only session.
pub(super) fn is_dirigent_location(location: &SourceLocation) -> bool {
    location.path.to_string_lossy().starts_with(SCHEME)
}

/// Adds the session, or only the link when the agent's own store already has it.
pub(super) fn upsert(core: &Core, fed: Fed, notifier: &mut Notifier) -> Result<(), HistoryError> {
    let Fed { meta, transcript, dirigent_session } = fed;
    let key = meta.key.clone();
    let existing = core.catalog.get_many(std::slice::from_ref(&key))?.pop();
    if existing.as_ref().is_some_and(|entry| !is_dirigent_location(&entry.meta.location)) {
        // The record read from the agent's store is richer; it stays, with the link.
        sql::set_link(&core.catalog_file, &key.to_string(), &dirigent_session)?;
        committed(core, notifier);
        return Ok(());
    }
    let mut meta = *meta;
    meta.location = SourceLocation { path: PathBuf::from(format!("{SCHEME}{key}")), entry: None };
    let stamp = meta.stamp;
    let diff = ScanDiff { changed: vec![meta], ..ScanDiff::default() };
    core.catalog.apply(&key.agent_id, &diff)?;
    sql::set_link(&core.catalog_file, &key.to_string(), &dirigent_session)?;
    let entry: CatalogEntry = core
        .catalog
        .get_many(std::slice::from_ref(&key))?
        .pop()
        .ok_or_else(|| HistoryError::NotFound(key.to_string()))?;
    let mut batch = core.index.batch()?;
    batch.put_session(&entry, &transcript)?;
    batch.commit()?;
    core.catalog.mark_indexed(&key, stamp)?;
    committed(core, notifier);
    Ok(())
}
