//! Content search over the text files of the path index (D8): regex or literal matching, a size cap and a binary guard
//! per file, batches of matches, a result budget and cancellation. The caller runs it in `spawn_blocking`.

use std::time::Instant;

use dirigent_files::{WorkspaceRoot, read_bounded};
use dirigent_types::{ContentMatch, SearchEvent, SearchOptions, WorkspacePath};
use regex::{Regex, RegexBuilder};

use crate::budget::{Batcher, PROGRESS_EVERY};
use crate::cancel::CancelToken;
use crate::index::IndexHandle;

/// Bytes at the start of a file that are checked for NUL to decide whether it is binary.
const SNIFF_BYTES: usize = 8 * 1024;
/// Size limit of the compiled program and of the lazy DFA cache. A pattern above it fails with `Failed`.
const REGEX_SIZE_LIMIT: usize = 10 * 1024 * 1024;
/// Lines between two cancellation checks inside one file.
const CANCEL_EVERY_LINES: usize = 1_000;
/// Characters kept in a preview line.
const PREVIEW_CHARS: usize = 200;
/// Characters shown before the first match of a preview.
const PREVIEW_LEAD: usize = 40;

/// Searches the text files of `index` for `query` and reports to `sink`.
///
/// Events: `Batch` (up to 100 matches, one per matching line), `Progress` every 500 files, and then either `Done` or,
/// when the pattern does not compile, a single `Failed` with no `Done`. A search stops at `opts.max_results` matches or
/// when `cancel` is set; in both cases `Done` carries `truncated: true` and no batch follows the one that was
/// sent while the cancel was requested.
pub fn search_content(
    index: &IndexHandle,
    root: &WorkspaceRoot,
    query: &str,
    opts: &SearchOptions,
    cancel: &CancelToken,
    sink: &dyn Fn(SearchEvent),
) {
    let started = Instant::now();
    let matcher = match build_matcher(query, opts) {
        Ok(matcher) => matcher,
        Err(err) => {
            sink(SearchEvent::Failed { message: err.to_string() });
            return;
        }
    };
    let snapshot = index.snapshot();
    let total = u64::try_from(snapshot.iter_text().count()).unwrap_or(u64::MAX);
    let mut batcher = Batcher::new(sink, cancel, opts.max_results);
    let mut scanned: u64 = 0;
    for entry in snapshot.iter_text() {
        if cancel.is_cancelled() {
            batcher.halt();
            break;
        }
        scanned += 1;
        if scanned.is_multiple_of(PROGRESS_EVERY) {
            sink(SearchEvent::Progress { scanned, total });
        }
        if entry.size > opts.max_file_bytes {
            continue;
        }
        let Ok(path) = WorkspacePath::new(&entry.path) else {
            continue;
        };
        if !scan_file(root, &path, opts.max_file_bytes, &matcher, &mut batcher, cancel) {
            break;
        }
    }
    let truncated = batcher.finish() || cancel.is_cancelled();
    let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    sink(SearchEvent::Done { truncated, elapsed_ms });
}

/// The compiled pattern: the query as given (`regex`) or escaped (literal), wrapped in `\b` for whole words.
fn build_matcher(query: &str, opts: &SearchOptions) -> Result<Regex, regex::Error> {
    let body = if opts.regex { query.to_owned() } else { regex::escape(query) };
    let pattern = if opts.whole_word { format!(r"\b(?:{body})\b") } else { body };
    RegexBuilder::new(&pattern)
        .case_insensitive(!opts.case_sensitive)
        .size_limit(REGEX_SIZE_LIMIT)
        .dfa_size_limit(REGEX_SIZE_LIMIT)
        .build()
}

/// Scans one file. Returns `false` when the whole search must stop. Files that cannot be read, are binary, are above
/// the size cap or are not UTF-8 are skipped silently.
fn scan_file(
    root: &WorkspaceRoot,
    path: &WorkspacePath,
    max_bytes: u64,
    matcher: &Regex,
    batcher: &mut Batcher<'_>,
    cancel: &CancelToken,
) -> bool {
    let Ok(full) = root.resolve(path) else {
        return true;
    };
    let Ok(bytes) = read_bounded(&full, max_bytes) else {
        return true;
    };
    if bytes[..bytes.len().min(SNIFF_BYTES)].contains(&0) {
        return true;
    }
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return true;
    };
    for (index, line) in text.lines().enumerate() {
        if index % CANCEL_EVERY_LINES == 0 && cancel.is_cancelled() {
            batcher.halt();
            return false;
        }
        let hits: Vec<(usize, usize)> =
            matcher.find_iter(line).filter(|m| !m.is_empty()).map(|m| (m.start(), m.end())).collect();
        if hits.is_empty() {
            continue;
        }
        let found = build_match(path, index + 1, line, &hits);
        if !batcher.push(found) {
            return false;
        }
    }
    true
}

/// One `ContentMatch` for a matching line: 1-based line and char column of the first hit, and a preview window of
/// at most [`PREVIEW_CHARS`] characters around the hits. `hits` are byte ranges, ascending and non-overlapping.
fn build_match(path: &WorkspacePath, line_no: usize, line: &str, hits: &[(usize, usize)]) -> ContentMatch {
    // Byte offsets to char offsets in one forward pass: the hits are ascending, so the cursor only moves forward.
    let mut cursor_byte = 0;
    let mut cursor_char = 0;
    let mut to_char = |byte: usize| {
        cursor_char += line[cursor_byte..byte].chars().count();
        cursor_byte = byte;
        cursor_char
    };
    let char_hits: Vec<(usize, usize)> = hits.iter().map(|&(a, b)| (to_char(a), to_char(b))).collect();
    let chars: Vec<char> = line.chars().collect();
    let first = char_hits.first().map_or(0, |h| h.0);
    let start = first.saturating_sub(PREVIEW_LEAD);
    let end = (start + PREVIEW_CHARS).min(chars.len());
    let preview: String = chars[start..end].iter().collect();
    let ranges = char_hits
        .iter()
        .filter_map(|&(a, b)| {
            let (a, b) = (a.max(start), b.min(end));
            (a < b).then(|| (to_u32(a - start), to_u32(b - start)))
        })
        .collect();
    ContentMatch { path: path.clone(), line: to_u32(line_no), col: to_u32(first + 1), preview, ranges }
}

/// `value` as `u32`, saturating at `u32::MAX`.
fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
