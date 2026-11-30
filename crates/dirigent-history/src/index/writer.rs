//! Batches of changes to the index.

use dirigent_types::Transcript;
use tantivy::schema::Term;
use tantivy::{IndexWriter, TantivyDocument};

use super::HistoryIndex;
use super::chunks::turn_chunks;
use super::schema::{TITLE_ITEM, session_hash};
use super::shingle::shingles;
use crate::catalog::CatalogEntry;
use crate::error::HistoryError;
use crate::meta::SessionKey;
use crate::project::ancestors_of;

/// Memory the writer may use for its indexing buffers. It exists only while a batch does.
const WRITER_BUDGET_BYTES: usize = 50_000_000;

/// A set of changes to the index that becomes visible to searches at once, with [`IndexBatch::commit`].
///
/// Holds the index's single writer, so create one only when there is work and commit or drop it afterwards.
/// Dropping a batch without committing discards its changes.
pub struct IndexBatch<'a> {
    index: &'a HistoryIndex,
    writer: IndexWriter,
}

impl<'a> IndexBatch<'a> {
    pub(super) fn new(index: &'a HistoryIndex) -> Result<Self, HistoryError> {
        let writer = index.index.writer(WRITER_BUDGET_BYTES).map_err(|err| index.error(err))?;
        Ok(Self { index, writer })
    }

    /// Indexes a session: its title and every turn of `transcript`. Whatever the index holds for the same key
    /// is replaced, so the words of an earlier version of the session stop matching it once the batch commits.
    pub fn put_session(&mut self, entry: &CatalogEntry, transcript: &Transcript) -> Result<(), HistoryError> {
        let fields = self.index.fields;
        let key = entry.meta.key.to_string();
        self.writer.delete_term(Term::from_field_text(fields.key, &key));

        let mut base = TantivyDocument::default();
        base.add_text(fields.key, &key);
        base.add_u64(fields.session, session_hash(&key));
        base.add_text(fields.agent, entry.meta.key.agent_id.as_str());
        for dir in entry.project.as_deref().map_or_else(Vec::new, ancestors_of) {
            base.add_text(fields.project, dir);
        }
        for model in &entry.meta.models {
            base.add_text(fields.model, model);
        }
        base.add_i64(fields.updated_ms, entry.meta.updated_at_ms);

        if let Some(title) = entry.meta.title.as_deref().map(str::trim).filter(|title| !title.is_empty()) {
            let mut doc = base.clone();
            doc.add_u64(fields.item, TITLE_ITEM);
            doc.add_text(fields.title, title);
            self.add(doc)?;
        }
        let mut analyzer = self.index.index.tokenizers().get("default");
        for chunk in turn_chunks(transcript) {
            let mut doc = base.clone();
            doc.add_u64(fields.item, u64::from(chunk.item_index) + 1);
            doc.add_text(fields.text, &chunk.text);
            if let Some(analyzer) = analyzer.as_mut() {
                doc.add_pre_tokenized_text(fields.pairs, shingles(&chunk.text, analyzer));
            }
            self.add(doc)?;
        }
        Ok(())
    }

    /// Removes every document of a session. Other sessions are not affected.
    pub fn remove_session(&mut self, key: &SessionKey) -> Result<(), HistoryError> {
        self.writer.delete_term(Term::from_field_text(self.index.fields.key, &key.to_string()));
        Ok(())
    }

    /// Makes the batch's changes searchable, then lets pending segment merges finish so that the number of
    /// segments, and with it the cost of every search, stays small.
    pub fn commit(mut self) -> Result<(), HistoryError> {
        let index = self.index;
        self.writer.commit().map_err(|err| index.error(err))?;
        index.reader.reload().map_err(|err| index.error(err))?;
        self.writer.wait_merging_threads().map_err(|err| index.error(err))?;
        index.reader.reload().map_err(|err| index.error(err))
    }

    fn add(&mut self, doc: TantivyDocument) -> Result<(), HistoryError> {
        self.writer.add_document(doc).map(drop).map_err(|err| self.index.error(err))
    }
}
