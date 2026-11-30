//! Running a search: collect the best documents, collapse them to one hit per session, add snippets.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use tantivy::collector::TopDocs;
use tantivy::columnar::Column;
use tantivy::query::Query;
use tantivy::schema::Value;
use tantivy::{DocAddress, Searcher, TantivyDocument};

use super::query::{self, BuiltQuery};
use super::schema::TITLE_ITEM;
use super::snippet;
use super::{HistoryIndex, IndexHit, MAX_LIMIT, SearchQuery};
use crate::error::HistoryError;
use crate::meta::SessionKey;

/// Documents collected before they are collapsed to sessions.
const FIRST_DEPTH: usize = 200;
/// Documents collected when the first pass did not yield enough different sessions.
const DEEP_DEPTH: usize = 1000;

/// One matching document.
#[derive(Clone, Copy)]
struct Candidate {
    score: f32,
    address: DocAddress,
    item: u64,
}

/// The matches of one session, best first.
struct Group {
    best: Candidate,
    /// The best matching turn; a turn tells the reader where to jump, so it is shown in preference to the title.
    turn: Option<Candidate>,
}

/// Runs `query` on `index`; see [`HistoryIndex::search`].
pub(super) fn run(index: &HistoryIndex, query: &SearchQuery) -> Result<Vec<IndexHit>, HistoryError> {
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let Some(built) = query::build(index, &query.text, &query.filter) else { return Ok(Vec::new()) };
    let searcher = index.reader.searcher();
    let (mut groups, saturated) = collapse(index, &searcher, built.query.as_ref(), FIRST_DEPTH)?;
    if groups.len() < limit && saturated {
        groups = collapse(index, &searcher, built.query.as_ref(), DEEP_DEPTH)?.0;
    }
    groups.truncate(limit);
    let mut analyzer = index.index.tokenizers().get("default");
    let mut hits = Vec::with_capacity(groups.len());
    for group in &groups {
        let chosen = group.turn.unwrap_or(group.best);
        if let Some(hit) = make_hit(index, &searcher, &built, &mut analyzer, group, chosen)? {
            hits.push(hit);
        }
    }
    Ok(hits)
}

/// The top `depth` documents of `query` collapsed to sessions, best session first, and whether the collector
/// returned as many documents as it was allowed to (so that more may exist).
fn collapse(
    index: &HistoryIndex,
    searcher: &Searcher,
    query: &dyn Query,
    depth: usize,
) -> Result<(Vec<Group>, bool), HistoryError> {
    let top = searcher
        .search(query, &TopDocs::with_limit(depth).order_by_score())
        .map_err(|err| index.error(err))?;
    let saturated = top.len() == depth;
    let mut columns: Vec<(Column<u64>, Column<u64>)> = Vec::with_capacity(searcher.segment_readers().len());
    for reader in searcher.segment_readers() {
        let fast = reader.fast_fields();
        let session = fast.u64("session").map_err(|err| index.error(err))?;
        let item = fast.u64("item").map_err(|err| index.error(err))?;
        columns.push((session, item));
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut position: HashMap<u64, usize> = HashMap::new();
    for (score, address) in top {
        let Some((session_column, item_column)) = columns.get(address.segment_ord as usize) else { continue };
        let (Some(session), Some(item)) =
            (session_column.first(address.doc_id), item_column.first(address.doc_id))
        else {
            continue;
        };
        let candidate = Candidate { score, address, item };
        let is_turn = item != TITLE_ITEM;
        match position.entry(session) {
            Entry::Vacant(slot) => {
                slot.insert(groups.len());
                groups.push(Group { best: candidate, turn: is_turn.then_some(candidate) });
            }
            Entry::Occupied(slot) => {
                let group = &mut groups[*slot.get()];
                if is_turn && group.turn.is_none() {
                    group.turn = Some(candidate);
                }
            }
        }
    }
    Ok((groups, saturated))
}

/// Reads the stored document behind a candidate and builds the hit. `None` when the stored key is unusable.
fn make_hit(
    index: &HistoryIndex,
    searcher: &Searcher,
    built: &BuiltQuery,
    analyzer: &mut Option<tantivy::tokenizer::TextAnalyzer>,
    group: &Group,
    chosen: Candidate,
) -> Result<Option<IndexHit>, HistoryError> {
    let doc: TantivyDocument = searcher.doc(chosen.address).map_err(|err| index.error(err))?;
    let fields = index.fields;
    let Some(key) = doc.get_first(fields.key).and_then(|value| value.as_str()?.parse::<SessionKey>().ok())
    else {
        return Ok(None);
    };
    let is_title = chosen.item == TITLE_ITEM;
    let text_field = if is_title { fields.title } else { fields.text };
    let text = doc.get_first(text_field).and_then(|value| value.as_str()).unwrap_or_default();
    let snippet = match analyzer.as_mut() {
        Some(analyzer) if !text.is_empty() => Some(snippet::make(text, &built.terms, analyzer)),
        _ => None,
    };
    let item_index = if is_title { None } else { u32::try_from(chosen.item - 1).ok() };
    Ok(Some(IndexHit { key, item_index, snippet, score: group.best.score }))
}
