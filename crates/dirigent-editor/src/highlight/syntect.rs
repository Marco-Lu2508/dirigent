//! Syntect backend: chunked, incremental highlighting with parser checkpoints every 200 lines.
//!
//! A [`HighlightCache`] belongs to one open buffer. It keeps the text of every line it parsed and the parser
//! state at each checkpoint. On a call it finds the first line that differs from its copy and restarts from the
//! nearest checkpoint at or before that line and before the requested range.
//!
//! Known limit: syntect 5.3.0 ships no TypeScript grammar, so `.ts`/`.tsx`/`.mts`/`.cts` use the bundled
//! JavaScript grammar and type annotations produce no `Type` spans. Why: tree-sitter does not link for wasm32
//! (P2 decision D2, `docs/plans/P2-editor.md`). A TypeScript grammar asset is a follow-up task.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use dirigent_types::editor::{HighlightClass, HighlightSpan};
use syntect::parsing::{ParseState, Scope, ScopeStack, ScopeStackOp, SyntaxSet};

use super::Language;
use super::classes::classify;
use crate::buffer::Buffer;

/// Most lines one [`HighlightCache::highlight`] call returns spans for.
pub const MAX_LINES_PER_CALL: u32 = 200;

/// Distance between parser checkpoints, in lines.
pub const CHECKPOINT_INTERVAL: u32 = 200;

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static SYNTAX_LOADS: AtomicUsize = AtomicUsize::new(0);

/// The bundled syntax set, loaded on first use and shared by every cache.
fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(|| {
        SYNTAX_LOADS.fetch_add(1, Ordering::Relaxed);
        SyntaxSet::load_defaults_newlines()
    })
}

/// How many times the bundled syntax set was loaded in this process. It is at most 1.
#[must_use]
pub fn syntax_set_loads() -> usize {
    SYNTAX_LOADS.load(Ordering::Relaxed)
}

/// Work done by the last [`HighlightCache::highlight`] call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HighlightStats {
    /// First line the call parsed: the nearest checkpoint at or before the requested range.
    pub parse_start: u32,
    /// Lines the call parsed, including the prefix before the requested range.
    pub lines_parsed: u32,
}

/// Parser state at the start of `line`.
struct Checkpoint {
    line: u32,
    parse: ParseState,
    stack: ScopeStack,
}

/// Parser checkpoints and line copies kept between calls for one document.
#[derive(Default)]
pub struct HighlightCache {
    lang: Option<Language>,
    revision: Option<u64>,
    /// Text of every line parsed so far, as it was when parsed.
    texts: Vec<String>,
    /// Sorted by line. Each entry is valid for the lines before it.
    checkpoints: Vec<Checkpoint>,
    classes: HashMap<Scope, Option<HighlightClass>>,
    stats: HighlightStats,
}

impl HighlightCache {
    /// Empty cache: the first call parses from line 0.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Work done by the last call to [`highlight`](Self::highlight).
    #[must_use]
    pub fn stats(&self) -> HighlightStats {
        self.stats
    }

    /// Spans of `lines` in `buf`, clipped to [`MAX_LINES_PER_CALL`] lines from `lines.start`.
    ///
    /// Callers loop over larger ranges in chunks. Each chunk starting on a checkpoint parses only its own lines.
    /// Changing `lang` or passing a different buffer resets the cache.
    pub fn highlight(&mut self, buf: &Buffer, lang: Language, lines: Range<u32>) -> Vec<HighlightSpan> {
        self.stats = HighlightStats::default();
        let Some(ext) = lang.syntax_extension() else {
            return Vec::new();
        };
        if self.lang != Some(lang) {
            self.reset(lang);
        }
        let len = buf.len_lines();
        let start = lines.start.min(len);
        let end = lines.end.min(len).min(start.saturating_add(MAX_LINES_PER_CALL));
        if start >= end {
            return Vec::new();
        }
        self.sync(buf);
        let set = syntax_set();
        let syntax = set.find_syntax_by_extension(ext).unwrap_or_else(|| set.find_syntax_plain_text());
        if self.checkpoints.is_empty() {
            self.ensure_checkpoint(0, &ParseState::new(syntax), &ScopeStack::new());
        }
        let idx = self.checkpoints.iter().rposition(|c| c.line <= start).unwrap_or(0);
        let first = self.checkpoints[idx].line;
        self.stats = HighlightStats { parse_start: first, lines_parsed: end - first };
        self.parse_range(buf, set, idx, start..end)
    }

    fn reset(&mut self, lang: Language) {
        *self = Self { lang: Some(lang), ..Self::default() };
    }

    /// Drops everything from the first line that differs from the buffer, so that no checkpoint or copied line
    /// after it is trusted. Does nothing when the buffer revision is unchanged.
    fn sync(&mut self, buf: &Buffer) {
        if self.revision == Some(buf.revision()) {
            return;
        }
        let len = buf.len_lines() as usize;
        let known = self.texts.len().min(len);
        let keep = (0..known)
            .find(|&i| {
                buf.line(u32::try_from(i).unwrap_or(u32::MAX)).as_deref() != Some(self.texts[i].as_str())
            })
            .unwrap_or(known);
        self.texts.truncate(keep);
        self.checkpoints.retain(|c| c.line as usize <= keep);
        self.revision = Some(buf.revision());
    }

    /// Parses from checkpoint `idx` through `range`, records checkpoints on the way and returns the spans of
    /// `range`.
    fn parse_range(
        &mut self,
        buf: &Buffer,
        set: &SyntaxSet,
        idx: usize,
        range: Range<u32>,
    ) -> Vec<HighlightSpan> {
        let mut parse = self.checkpoints[idx].parse.clone();
        let mut stack = self.checkpoints[idx].stack.clone();
        let first = self.checkpoints[idx].line;
        let mut out = Vec::new();
        for line in first..range.end {
            if line > first && line % CHECKPOINT_INTERVAL == 0 {
                self.ensure_checkpoint(line, &parse, &stack);
            }
            let text = buf.line(line).unwrap_or_default();
            let ops = parse.parse_line(&format!("{text}\n"), set).unwrap_or_default();
            let spans = process_line(line, &text, &ops, &mut stack, &mut self.classes);
            if range.contains(&line) {
                out.extend(spans);
            }
            let slot = line as usize;
            if slot < self.texts.len() {
                self.texts[slot] = text;
            } else {
                self.texts.push(text);
            }
        }
        if range.end.is_multiple_of(CHECKPOINT_INTERVAL) && range.end > first {
            self.ensure_checkpoint(range.end, &parse, &stack);
        }
        out
    }

    /// Stores a checkpoint for `line` unless one exists.
    fn ensure_checkpoint(&mut self, line: u32, parse: &ParseState, stack: &ScopeStack) {
        if let Err(pos) = self.checkpoints.binary_search_by_key(&line, |c| c.line) {
            self.checkpoints.insert(pos, Checkpoint { line, parse: parse.clone(), stack: stack.clone() });
        }
    }
}

/// Applies the scope operations of one line and returns the coloured spans of its text.
fn process_line(
    line: u32,
    text: &str,
    ops: &[(usize, ScopeStackOp)],
    stack: &mut ScopeStack,
    classes: &mut HashMap<Scope, Option<HighlightClass>>,
) -> Vec<HighlightSpan> {
    let mut spans = Vec::new();
    let mut pos = 0usize;
    let mut class = class_of(stack, classes);
    for (at, op) in ops {
        push_segment(&mut spans, line, text, pos, *at, class);
        let _ = stack.apply(op);
        pos = *at;
        class = class_of(stack, classes);
    }
    push_segment(&mut spans, line, text, pos, text.len(), class);
    spans
}

/// Colour of the innermost scope of `stack` that has a class.
fn class_of(
    stack: &ScopeStack,
    classes: &mut HashMap<Scope, Option<HighlightClass>>,
) -> Option<HighlightClass> {
    stack
        .as_slice()
        .iter()
        .rev()
        .find_map(|scope| *classes.entry(*scope).or_insert_with(|| classify(&scope.build_string())))
}

/// Adds the bytes `a..b` of `text` as a span, clipped to the text, merged with the previous span when adjacent.
fn push_segment(
    spans: &mut Vec<HighlightSpan>,
    line: u32,
    text: &str,
    a: usize,
    b: usize,
    class: Option<HighlightClass>,
) {
    let Some(class) = class else {
        return;
    };
    let b = b.min(text.len());
    if a >= b || text.get(a..b).is_none() {
        return;
    }
    let start_col = char_col(text, a);
    let end_col = char_col(text, b);
    if let Some(last) = spans.last_mut()
        && last.class == class
        && last.end_col == start_col
    {
        last.end_col = end_col;
        return;
    }
    spans.push(HighlightSpan { line, start_col, end_col, class });
}

/// Char column of byte offset `at` (which must lie on a char boundary).
fn char_col(text: &str, at: usize) -> u32 {
    u32::try_from(text[..at].chars().count()).unwrap_or(u32::MAX)
}
