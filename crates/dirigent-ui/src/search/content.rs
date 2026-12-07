//! Pure state of the content search panel (`editor.search_content`): the options as typed, the search id of the
//! running stream, the rows appended from `GlobalEvent::Search`, progress and the end of the stream.

use std::ops::Range;

use dirigent_types::{ContentMatch, SearchEvent, SearchOptions};

use crate::windowing::{OVERSCAN, compute};

/// The notice shown above every result list (P2-editor-2 security rule 8).
pub const NOTICE: &str = "Results include any text file in the project";
/// Height of one result row in CSS pixels. The CSS of the result list must use the same value.
pub const ROW_PX: f64 = 24.0;

/// The panel's search options as the user typed them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelOptions {
    /// The query is a regular expression.
    pub regex: bool,
    /// Match case exactly.
    pub case_sensitive: bool,
    /// Match whole words only.
    pub whole_word: bool,
    /// Comma-separated include globs, as typed.
    pub include: String,
    /// Comma-separated exclude globs, as typed.
    pub exclude: String,
}

/// Splits a comma-separated glob list. Blank entries are dropped and surrounding spaces are trimmed.
#[must_use]
pub fn split_globs(text: &str) -> Vec<String> {
    text.split(',').map(str::trim).filter(|g| !g.is_empty()).map(str::to_owned).collect()
}

impl PanelOptions {
    /// The wire options of a `SEARCH_CONTENT_START` request.
    #[must_use]
    pub fn to_search_options(&self) -> SearchOptions {
        SearchOptions {
            regex: self.regex,
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            include: split_globs(&self.include),
            exclude: split_globs(&self.exclude),
            ..SearchOptions::default()
        }
    }
}

/// The content search shown in the panel and filled from `GlobalEvent::Search`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContentSearch {
    /// The stream of the running or last search. `None` before the first one.
    pub search_id: Option<String>,
    /// Matches in arrival order; a batch appends to the end.
    pub rows: Vec<ContentMatch>,
    /// Files scanned so far.
    pub scanned: u64,
    /// Files to scan in total.
    pub total: u64,
    /// `true` after `Done`, `Failed` or Stop. No more rows are added then.
    pub finished: bool,
    /// `true` when the server cut the result short at its result cap.
    pub truncated: bool,
    /// Wall-clock time of the search, once it is done.
    pub elapsed_ms: u64,
    /// The message of a `Failed` event.
    pub failed: Option<String>,
}

impl ContentSearch {
    /// Starts a new search: clears every row and counter and records the id the server returned.
    pub fn start(&mut self, search_id: String) {
        *self = Self { search_id: Some(search_id), ..Self::default() };
    }

    /// Stop: marks the search finished and returns the id to send in `SEARCH_CONTENT_CANCEL`. `None` when no
    /// search is running.
    pub fn stop(&mut self) -> Option<String> {
        if self.finished {
            return None;
        }
        self.finished = true;
        self.search_id.clone()
    }

    /// Applies one event of stream `search_id`. Returns `false` and changes nothing when the id is another search or
    /// the search has finished.
    pub fn apply(&mut self, search_id: &str, event: SearchEvent) -> bool {
        if self.finished || self.search_id.as_deref() != Some(search_id) {
            return false;
        }
        match event {
            SearchEvent::Batch { matches } => self.rows.extend(matches),
            SearchEvent::Progress { scanned, total } => {
                self.scanned = scanned;
                self.total = total;
            }
            SearchEvent::Done { truncated, elapsed_ms } => {
                self.finished = true;
                self.truncated = truncated;
                self.elapsed_ms = elapsed_ms;
            }
            SearchEvent::Failed { message } => {
                self.finished = true;
                self.failed = Some(message);
            }
        }
        true
    }

    /// Share of the scan done, in `0.0..=1.0`. `0.0` before the total is known.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn fraction(&self) -> f64 {
        if self.total == 0 { 0.0 } else { (self.scanned as f64 / self.total as f64).min(1.0) }
    }
}

/// The result rows to mount for a list of `total` rows scrolled to `scroll_top` in a viewport of `viewport` pixels.
/// Rows outside this range are not in the DOM.
#[must_use]
pub fn visible_rows(total: usize, scroll_top: f64, viewport: f64) -> Range<usize> {
    compute(&vec![ROW_PX; total], scroll_top, viewport, OVERSCAN).range
}
