//! Find engine (D5): matches of one query over a `Buffer`, computed in resumable chunks of lines.
//!
//! A `Search` is a state machine. `step` examines about `CHUNK_BYTES` of line text and returns `Progress::More` until
//! the last line is searched; the caller yields to the event loop between steps. Matches stay on one line (the buffer
//! is searched line by line, terminators excluded), never overlap, and empty matches are skipped.

use dirigent_editor::buffer::Buffer;
use dirigent_editor::edit::EditCommand;
use dirigent_editor::lines::{Position, is_line_break};
use regex::{Regex, RegexBuilder};

/// Compiled-regex size limit in bytes, the same as the content search in `dirigent-search`.
pub const REGEX_SIZE_LIMIT: usize = 10 * 1024 * 1024;
/// Bytes of line text examined per `step`. A step always finishes the line it starts.
pub const CHUNK_BYTES: usize = 4 * 1024;

/// Options of the find bar. All default to off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // One flag per checkbox of the find bar.
pub struct FindOptions {
    /// The query is a regular expression. Off means the query is literal text.
    pub regex: bool,
    /// Match case exactly. Off means case-insensitive.
    pub case_sensitive: bool,
    /// Match whole words only.
    pub whole_word: bool,
}

/// One match: `start` inclusive, `end` exclusive, both on the same line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match {
    /// Position of the first matched char.
    pub start: Position,
    /// Position just after the last matched char.
    pub end: Position,
}

/// Result of one `Search::step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Lines remain. Yield to the event loop, then call `step` again.
    More,
    /// Every line has been searched.
    Done,
}

/// Why a query cannot be searched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindError {
    /// The regex does not compile or exceeds `REGEX_SIZE_LIMIT`. Carries the compiler message.
    InvalidRegex(String),
}

/// A resumable search of one query over one buffer revision.
#[derive(Debug, Clone)]
pub struct Search {
    regex: Option<Regex>,
    revision: u64,
    next_line: u32,
    matches: Vec<Match>,
}

impl Search {
    /// Prepares a search of `query` over the buffer at `revision`. An empty query has no regex: it finds nothing and
    /// is done at once.
    ///
    /// # Errors
    ///
    /// Returns `FindError::InvalidRegex` if the pattern does not compile within the size limit.
    pub fn new(query: &str, options: FindOptions, revision: u64) -> Result<Self, FindError> {
        let regex = if query.is_empty() { None } else { Some(compile(query, options)?) };
        Ok(Self { regex, revision, next_line: 0, matches: Vec::new() })
    }

    /// Searches the next chunk of lines. Returns `Progress::Done` when no line is left.
    pub fn step(&mut self, buf: &Buffer) -> Progress {
        let Some(re) = &self.regex else { return Progress::Done };
        let total = buf.len_lines();
        let mut bytes = 0usize;
        while self.next_line < total && bytes < CHUNK_BYTES {
            let line = self.next_line;
            self.next_line += 1;
            let Some(text) = buf.line(line) else { continue };
            // Counting at least one byte per line guarantees progress over runs of empty lines.
            bytes += text.len().max(1);
            collect(re, &text, line, &mut self.matches);
        }
        if self.next_line >= total { Progress::Done } else { Progress::More }
    }

    /// Matches found so far, in document order. Complete once `step` returned `Progress::Done`.
    #[must_use]
    pub fn matches(&self) -> &[Match] {
        &self.matches
    }

    /// True while the buffer is still at the revision this search was started on.
    #[must_use]
    pub fn is_current(&self, buf: &Buffer) -> bool {
        self.revision == buf.revision()
    }
}

fn compile(query: &str, options: FindOptions) -> Result<Regex, FindError> {
    let body = if options.regex { query.to_owned() } else { regex::escape(query) };
    let pattern = if options.whole_word { format!(r"\b(?:{body})\b") } else { body };
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|err| FindError::InvalidRegex(err.to_string()))
}

fn collect(re: &Regex, text: &str, line: u32, out: &mut Vec<Match>) {
    for m in re.find_iter(text) {
        if m.is_empty() {
            continue;
        }
        out.push(Match {
            start: col_position(text, line, m.start()),
            end: col_position(text, line, m.end()),
        });
    }
}

/// Converts a byte offset within `text` (a char boundary, as the regex guarantees) to a char column.
fn col_position(text: &str, line: u32, byte: usize) -> Position {
    let col = u32::try_from(text[..byte].chars().count()).unwrap_or(u32::MAX);
    Position { line, col }
}

/// Builds one `Replace` command that substitutes `with` for every match. The command spans from the first match to
/// the last, so undo of it is a single step. Returns `None` when there are no matches.
///
/// Matches must be in document order and must not overlap, as `Search` produces them.
#[must_use]
pub fn replace_all_command(buf: &Buffer, matches: &[Match], with: &str) -> Option<EditCommand> {
    let first = matches.first()?;
    let last = matches.last()?;
    let body: Vec<char> = buf.to_text_body().chars().collect();
    let starts = line_starts(&body);
    let at = |p: Position| -> Option<usize> {
        let line = usize::try_from(p.line).ok()?;
        let col = usize::try_from(p.col).ok()?;
        Some(starts.get(line)? + col)
    };
    let mut text = String::new();
    let mut cur = at(first.start)?;
    for m in matches {
        let (ms, me) = (at(m.start)?, at(m.end)?);
        if ms < cur || me < ms || me > body.len() {
            return None;
        }
        text.extend(&body[cur..ms]);
        text.push_str(with);
        cur = me;
    }
    Some(EditCommand::Replace { range: first.start..last.end, text })
}

/// Char index at which each line of `body` starts. Mirrors ropey's line breaking: `\r\n` is one break, and every
/// other char of `is_line_break` ends a line. A trailing break yields an empty last line, as in `Buffer::len_lines`.
fn line_starts(body: &[char]) -> Vec<usize> {
    let mut starts = vec![0];
    let mut i = 0;
    while i < body.len() {
        let (width, is_break) = if body[i] == '\r' && body.get(i + 1) == Some(&'\n') {
            (2, true)
        } else {
            (1, is_line_break(body[i]))
        };
        i += width;
        if is_break {
            starts.push(i);
        }
    }
    starts
}
