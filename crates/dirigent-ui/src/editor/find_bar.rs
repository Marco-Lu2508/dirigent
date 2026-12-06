//! Find and replace bar (D5, D12): the pure state machine behind the bar, and the component that shows it.
//!
//! `FindBar` holds what the bar shows: the query, the replacement, the option flags, the matches of the last search and
//! the match the caret is on. Every rule (wrap-around, Enter and Shift+Enter, Escape) is native-tested here. The Leptos
//! component below renders the state with text nodes and `<input>`s only; it is compiled for wasm32 and not exercised
//! on this host.

pub mod search;
#[cfg(test)]
mod search_tests;

use dirigent_editor::lines::Position;
use leptos::prelude::*;

use self::search::{FindOptions, Match};

/// Callbacks of the bar. The editor owns the buffer; the bar only reports what the user asked for.
#[derive(Clone, Copy)]
pub struct FindBarActions {
    /// Enter, or the next button.
    pub next: Callback<()>,
    /// Shift+Enter, or the previous button.
    pub prev: Callback<()>,
    /// Replace the current match.
    pub replace_one: Callback<()>,
    /// Replace every match as one undo step.
    pub replace_all: Callback<()>,
    /// Escape, or the close button.
    pub close: Callback<()>,
}

/// The find bar. Renders `state` with text nodes and `<input>` elements only (no inner HTML).
#[component]
pub fn FindBarView(state: RwSignal<FindBar>, actions: FindBarActions) -> impl IntoView {
    let label = move || {
        state.with(|b| match (&b.error, b.current) {
            (Some(message), _) => message.clone(),
            (None, Some(i)) => format!("{} of {}", i + 1, b.count()),
            (None, None) => format!("{} matches", b.count()),
        })
    };
    view! {
        <Show when=move || state.with(|b| b.open) fallback=|| ()>
            <div class="find-bar" role="search">
                <input
                    type="text"
                    aria-label="Find"
                    prop:value=move || state.with(|b| b.query.clone())
                    on:input=move |ev| state.update(|b| b.query = event_target_value(&ev))
                    on:keydown=move |ev| {
                        if ev.key() == "Enter" {
                            ev.prevent_default();
                            if ev.shift_key() { actions.prev.run(()) } else { actions.next.run(()) }
                        } else if ev.key() == "Escape" {
                            ev.prevent_default();
                            actions.close.run(());
                        }
                    }
                />
                <span class="find-bar-count">{label}</span>
                <label>
                    <input type="checkbox" prop:checked=move || state.with(|b| b.options.regex)
                        on:change=move |ev| state.update(|b| b.options.regex = event_target_checked(&ev)) />
                    "Regex"
                </label>
                <label>
                    <input type="checkbox" prop:checked=move || state.with(|b| b.options.case_sensitive)
                        on:change=move |ev| state.update(|b| b.options.case_sensitive = event_target_checked(&ev)) />
                    "Case"
                </label>
                <label>
                    <input type="checkbox" prop:checked=move || state.with(|b| b.options.whole_word)
                        on:change=move |ev| state.update(|b| b.options.whole_word = event_target_checked(&ev)) />
                    "Whole word"
                </label>
                <Show when=move || state.with(|b| b.replace_mode) fallback=|| ()>
                    <input
                        type="text"
                        aria-label="Replace"
                        prop:value=move || state.with(|b| b.replacement.clone())
                        on:input=move |ev| state.update(|b| b.replacement = event_target_value(&ev))
                    />
                    <button type="button" on:click=move |_| actions.replace_one.run(())>"Replace"</button>
                    <button type="button" on:click=move |_| actions.replace_all.run(())>"Replace all"</button>
                </Show>
                <button type="button" aria-label="Close find bar" on:click=move |_| actions.close.run(())>"×"</button>
            </div>
        </Show>
    }
}

/// What the find bar shows. Opened by `editor.find` (find only) or `editor.replace` (find and replace).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FindBar {
    /// The bar is visible.
    pub open: bool,
    /// The replace row is shown.
    pub replace_mode: bool,
    /// The query text.
    pub query: String,
    /// The replacement text, inserted literally.
    pub replacement: String,
    /// Checkbox options.
    pub options: FindOptions,
    /// Matches of the last completed search, in document order.
    pub matches: Vec<Match>,
    /// Index into `matches` of the match the caret is on.
    pub current: Option<usize>,
    /// Message of an invalid regex, shown instead of matches.
    pub error: Option<String>,
}

impl FindBar {
    /// Opens the bar. `replace` also shows the replace row.
    pub fn open(&mut self, replace: bool) {
        self.open = true;
        self.replace_mode = replace;
    }

    /// Closes the bar (Escape). The query and options are kept for the next opening.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// Replaces the match list after a search. The current match becomes the first match at or after `caret`,
    /// or `None` when there are no matches.
    pub fn set_matches(&mut self, matches: Vec<Match>, caret: Position) {
        self.current =
            matches.iter().position(|m| m.start >= caret).or(if matches.is_empty() { None } else { Some(0) });
        self.matches = matches;
        self.error = None;
    }

    /// Records an invalid regex: no matches, and the error message to show.
    pub fn set_error(&mut self, message: String) {
        self.matches.clear();
        self.current = None;
        self.error = Some(message);
    }

    /// Next match (Enter), wrapping to the first match after the last. Returns the match now current.
    pub fn next(&mut self) -> Option<Match> {
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let idx = self.current.map_or(0, |i| (i + 1) % len);
        self.current = Some(idx);
        self.matches.get(idx).copied()
    }

    /// Previous match (Shift+Enter), wrapping to the last match before the first.
    pub fn prev(&mut self) -> Option<Match> {
        let len = self.matches.len();
        if len == 0 {
            return None;
        }
        let idx = self.current.map_or(len - 1, |i| (i + len - 1) % len);
        self.current = Some(idx);
        self.matches.get(idx).copied()
    }

    /// Number of matches, for the "3 of 12" label.
    #[must_use]
    pub fn count(&self) -> usize {
        self.matches.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(line: u32, col: u32) -> Match {
        Match { start: Position { line, col }, end: Position { line, col: col + 3 } }
    }

    #[test]
    fn enter_moves_to_the_second_match_and_wraps() {
        let mut bar = FindBar::default();
        bar.set_matches(vec![m(0, 0), m(2, 4)], Position { line: 0, col: 0 });
        assert_eq!(bar.current, Some(0));
        assert_eq!(bar.next(), Some(m(2, 4)));
        assert_eq!(bar.next(), Some(m(0, 0)));
    }

    #[test]
    fn shift_enter_wraps_to_the_last_match() {
        let mut bar = FindBar::default();
        bar.set_matches(vec![m(0, 0), m(1, 1), m(2, 2)], Position { line: 0, col: 0 });
        assert_eq!(bar.prev(), Some(m(2, 2)));
        assert_eq!(bar.prev(), Some(m(1, 1)));
    }

    #[test]
    fn current_match_is_the_first_one_after_the_caret() {
        let mut bar = FindBar::default();
        bar.set_matches(vec![m(0, 0), m(1, 5), m(3, 0)], Position { line: 1, col: 0 });
        assert_eq!(bar.current, Some(1));
    }

    #[test]
    fn navigation_without_matches_gives_none() {
        let mut bar = FindBar::default();
        bar.set_matches(Vec::new(), Position { line: 0, col: 0 });
        assert_eq!(bar.next(), None);
        assert_eq!(bar.prev(), None);
        assert_eq!(bar.current, None);
    }

    #[test]
    fn invalid_regex_clears_matches_and_keeps_the_message() {
        let mut bar = FindBar::default();
        bar.set_matches(vec![m(0, 0)], Position { line: 0, col: 0 });
        bar.set_error("unclosed group".to_owned());
        assert_eq!(bar.matches.len(), 0);
        assert_eq!(bar.error.as_deref(), Some("unclosed group"));
    }

    #[test]
    fn escape_closes_and_keeps_the_query() {
        let mut bar = FindBar::default();
        bar.open(true);
        bar.query = "foo".to_owned();
        bar.close();
        assert!(!bar.open);
        assert_eq!(bar.query, "foo");
    }
}
