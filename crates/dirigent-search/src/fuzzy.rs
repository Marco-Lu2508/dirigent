//! Fuzzy path scorer of the file finder (D7): a case-insensitive subsequence match over the relative paths of the
//! path index, with word-boundary, consecutive-run and basename bonuses. The scorer lives in this crate on purpose
//! (ED0 decision): `nucleo` is MPL-2.0 and not in the registry, `fuzzy-matcher` is from 2020 and unmaintained.
//!
//! Each query token is aligned to the path with a dynamic programme that maximises the sum of the per-character
//! scores, so the reported ranges are the best alignment and not the first greedy one. [`rank`] reuses one set of
//! buffers for all paths (`ED11b`); the results are identical to the `ED11` scorer.

mod align;

use align::Scratch;

/// The score of one path against one query: the total and the matched character ranges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Score {
    /// Sum of the token scores, clamped to zero (a long leading skip can make a token score negative).
    pub score: u32,
    /// Matched character ranges `(start, end)`, end exclusive. Contiguous matched characters are merged.
    pub match_ranges: Vec<(u32, u32)>,
}

/// One ranked path returned by [`rank`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMatch {
    /// The matched path, relative to the workspace root.
    pub path: Box<str>,
    /// The score of the path; higher ranks first.
    pub score: u32,
    /// Matched character ranges `(start, end)`, end exclusive.
    pub match_ranges: Vec<(u32, u32)>,
}

/// Points for every matched character.
const BASE: i64 = 16;
/// Extra points for a character that follows a separator, starts the path or starts a camelCase word.
const BOUNDARY_BONUS: i64 = 8;
/// Extra points for a character that extends a run of consecutive matches. Set above the boundary bonus so that a
/// run beats a set of separated word starts (acceptance test 4 of ED11).
const CONSECUTIVE_BONUS: i64 = 10;
/// Extra points for every matched character inside the file name.
const BASENAME_BONUS: i64 = 12;
/// Extra points for a token that equals the whole file name (case-insensitive).
const EXACT_BASENAME_BONUS: i64 = 64;
/// The largest penalty for characters skipped before the first match of a token.
const MAX_LEADING_PENALTY: i64 = 20;
/// The largest number of results [`rank`] returns.
pub const MAX_LIMIT: usize = 100;

/// Scores `path` against `query`. `basename_offset` is the byte offset of the file name inside `path`.
///
/// Returns `None` when a token of `query` is not a case-insensitive subsequence of `path`. An empty or
/// whitespace-only query matches everything with score 0 and no ranges.
#[must_use]
pub fn score(query: &str, path: &str, basename_offset: usize) -> Option<Score> {
    let tokens = tokenize(query);
    let mut scratch = Scratch::default();
    scratch.load(path, basename_offset);
    let (score, match_ranges) = score_tokens(&tokens, &mut scratch)?;
    Some(Score { score, match_ranges })
}

/// Ranks `paths` (each with its basename offset) against `query` and returns the best `limit` matches (at most
/// [`MAX_LIMIT`]). Order: score descending, then path length in bytes ascending, then path lexicographically.
///
/// An empty query returns the first `limit` paths in the order given, with score 0 and no ranges.
#[must_use]
pub fn rank(query: &str, paths: &[(&str, usize)], limit: usize) -> Vec<FileMatch> {
    let limit = limit.min(MAX_LIMIT);
    if limit == 0 {
        return Vec::new();
    }
    let tokens = tokenize(query);
    if tokens.is_empty() {
        return paths
            .iter()
            .take(limit)
            .map(|(path, _)| FileMatch { path: Box::from(*path), score: 0, match_ranges: Vec::new() })
            .collect();
    }
    // One set of buffers for every path of this call. Pass 1 scores every path without ranges or allocations per
    // path; pass 2 builds the paths and ranges for the winners only. Scores are the same arithmetic in both passes.
    let mut scratch = Scratch::default();
    let mut candidates: Vec<(u32, usize)> = Vec::new();
    for (idx, &(path, basename)) in paths.iter().enumerate() {
        scratch.load(path, basename);
        if let Some(score) = score_only(&tokens, &mut scratch) {
            candidates.push((score, idx));
        }
    }
    candidates.sort_unstable_by(|a, b| {
        let (pa, pb) = (paths[a.1].0, paths[b.1].0);
        b.0.cmp(&a.0).then(pa.len().cmp(&pb.len())).then_with(|| pa.cmp(pb))
    });
    candidates.truncate(limit);
    candidates
        .into_iter()
        .filter_map(|(_, idx)| {
            let (path, basename) = paths[idx];
            scratch.load(path, basename);
            let (score, match_ranges) = score_tokens(&tokens, &mut scratch)?;
            Some(FileMatch { path: Box::from(path), score, match_ranges })
        })
        .collect()
}

/// The score of the prepared path without its match ranges. Same arithmetic as [`score_tokens`].
fn score_only(tokens: &[Vec<char>], scratch: &mut Scratch) -> Option<u32> {
    let mut total: i64 = 0;
    for token in tokens {
        total += scratch.match_token(token, false)?;
        if scratch.is_name(token) {
            total += EXACT_BASENAME_BONUS;
        }
    }
    Some(u32::try_from(total.max(0)).unwrap_or(u32::MAX))
}

/// Lower-cases one character. Uses the first character of the case mapping; no Unicode normalisation.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Separators that start a new word inside a path.
fn is_separator(c: char) -> bool {
    matches!(c, '/' | '\\' | '_' | '-' | '.' | ' ')
}

/// Splits the query on whitespace and lower-cases each token.
fn tokenize(query: &str) -> Vec<Vec<char>> {
    query.split_whitespace().map(|t| t.chars().map(lower).collect()).collect()
}

/// Scores every token against the prepared path. Each token must match; the total is the sum of the token scores.
/// Returns the clamped score and the merged matched ranges.
fn score_tokens(tokens: &[Vec<char>], scratch: &mut Scratch) -> Option<(u32, Vec<(u32, u32)>)> {
    let mut total: i64 = 0;
    scratch.clear_matches();
    for token in tokens {
        let points = scratch.match_token(token, true)?;
        total += points;
        if scratch.is_name(token) {
            total += EXACT_BASENAME_BONUS;
        }
        scratch.collect_matches();
    }
    scratch.sort_matches();
    let score = u32::try_from(total.max(0)).unwrap_or(u32::MAX);
    Some((score, merge_ranges(scratch.matches())))
}

/// Merges adjacent sorted character indices into `(start, end)` ranges with an exclusive end.
fn merge_ranges(indices: &[usize]) -> Vec<(u32, u32)> {
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for &i in indices {
        let (Ok(start), Ok(end)) = (u32::try_from(i), u32::try_from(i + 1)) else {
            continue;
        };
        match ranges.last_mut() {
            Some(last) if last.1 == start => last.1 = end,
            _ => ranges.push((start, end)),
        }
    }
    ranges
}
