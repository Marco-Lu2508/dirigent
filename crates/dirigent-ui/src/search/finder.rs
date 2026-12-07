//! Pure state of the file finder overlay (`editor.open_file_finder`): the query, the debounced `SEARCH_FILES` request,
//! the results of the last query and the highlighted row. The overlay component in `view` is the DOM glue over this.

use dirigent_types::{FileMatch, WorkspacePath};

/// Quiet time after the last keystroke before the query is sent, in milliseconds.
pub const DEBOUNCE_MS: i64 = 80;
/// Most matches asked for per query. The server caps it at 100.
pub const FINDER_LIMIT: u32 = 100;

/// The keys the finder reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinderKey {
    /// Moves the highlight up.
    Up,
    /// Moves the highlight down.
    Down,
    /// Opens the highlighted file.
    Enter,
    /// Closes the overlay.
    Escape,
}

/// Maps a DOM `KeyboardEvent.key` value to a finder key. Every other key is left to the input.
#[must_use]
pub fn key_of(key: &str) -> Option<FinderKey> {
    match key {
        "ArrowUp" => Some(FinderKey::Up),
        "ArrowDown" => Some(FinderKey::Down),
        "Enter" => Some(FinderKey::Enter),
        "Escape" => Some(FinderKey::Escape),
        _ => None,
    }
}

/// State of the finder overlay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Finder {
    /// Whether the overlay is shown.
    pub open: bool,
    /// The text in the query input.
    pub query: String,
    /// Matches of the query in `results_query`, best score first.
    pub results: Vec<FileMatch>,
    /// The query the results answer.
    pub results_query: String,
    /// Index of the highlighted result.
    pub selected: usize,
    /// The query waiting for the debounce, with the time of its last keystroke.
    pending: Option<(String, i64)>,
    /// The file chosen with Enter. The preview (ED24) takes it from here.
    pub opened: Option<WorkspacePath>,
}

impl Finder {
    /// Shows the overlay with an empty query. Clears the previous choice.
    pub fn open(&mut self) {
        self.open = true;
        self.opened = None;
    }

    /// Hides the overlay and drops a request that has not been sent yet.
    pub fn close(&mut self) {
        self.open = false;
        self.pending = None;
    }

    /// Records a keystroke at time `now` (milliseconds). Each call restarts the debounce.
    pub fn set_query(&mut self, query: &str, now: i64) {
        query.clone_into(&mut self.query);
        self.pending = Some((query.to_owned(), now));
    }

    /// The query to send, once [`DEBOUNCE_MS`] have passed since the last keystroke. Clears the pending request.
    pub fn take_due(&mut self, now: i64) -> Option<String> {
        match &self.pending {
            Some((_, at)) if now - *at >= DEBOUNCE_MS => self.pending.take().map(|(query, _)| query),
            _ => None,
        }
    }

    /// Stores the answer to `query`. An answer to a query that is no longer typed is dropped.
    pub fn set_results(&mut self, query: &str, matches: Vec<FileMatch>) {
        if query != self.query {
            return;
        }
        self.results = matches;
        query.clone_into(&mut self.results_query);
        self.selected = 0;
    }

    /// Moves the highlight by `delta` rows, stopping at both ends.
    pub fn move_by(&mut self, delta: isize) {
        let last = self.results.len().saturating_sub(1);
        let next = self.selected.saturating_add_signed(delta);
        self.selected = next.min(last);
    }

    /// The highlighted match, if there is one.
    #[must_use]
    pub fn highlighted(&self) -> Option<&FileMatch> {
        self.results.get(self.selected)
    }

    /// Enter: records the highlighted path in `opened`, closes the overlay and returns the path.
    pub fn choose(&mut self) -> Option<WorkspacePath> {
        let path = self.highlighted().map(|m| m.path.clone())?;
        self.opened = Some(path.clone());
        self.close();
        Some(path)
    }
}
