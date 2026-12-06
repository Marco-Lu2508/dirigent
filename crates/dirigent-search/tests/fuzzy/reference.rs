//! Fuzzy path scorer of the file finder (D7): a case-insensitive subsequence match over the relative paths of the
//! path index, with word-boundary, consecutive-run and basename bonuses. The scorer lives in this crate on purpose
//! (ED0 decision): `nucleo` is MPL-2.0 and not in the registry, `fuzzy-matcher` is from 2020 and unmaintained.
//!
//! Each query token is aligned to the path with a dynamic programme that maximises the sum of the per-character
//! scores, so the reported ranges are the best alignment and not the first greedy one.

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

/// Marks an unreachable cell of the alignment table.
const NEG: i64 = i64::MIN;
/// Marks a cell without a predecessor.
const NO_PREV: u32 = u32::MAX;

/// Scores `path` against `query`. `basename_offset` is the byte offset of the file name inside `path`.
///
/// Returns `None` when a token of `query` is not a case-insensitive subsequence of `path`. An empty or
/// whitespace-only query matches everything with score 0 and no ranges.
#[must_use]
pub fn score(query: &str, path: &str, basename_offset: usize) -> Option<Score> {
    let tokens = tokenize(query);
    score_tokens(&tokens, &Target::new(path, basename_offset))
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
    let mut found: Vec<FileMatch> = paths
        .iter()
        .filter_map(|&(path, basename)| {
            let scored = score_tokens(&tokens, &Target::new(path, basename))?;
            Some(FileMatch { path: Box::from(path), score: scored.score, match_ranges: scored.match_ranges })
        })
        .collect();
    found.sort_unstable_by(|a, b| {
        b.score.cmp(&a.score).then(a.path.len().cmp(&b.path.len())).then_with(|| a.path.cmp(&b.path))
    });
    found.truncate(limit);
    found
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

/// A path prepared for matching: characters, case-folded characters, word starts and the basename start.
struct Target {
    lower: Vec<char>,
    boundary: Vec<bool>,
    /// Character index of the first character of the file name.
    basename_start: usize,
}

impl Target {
    fn new(path: &str, basename_offset: usize) -> Self {
        let orig: Vec<char> = path.chars().collect();
        let lower: Vec<char> = orig.iter().map(|&c| lower(c)).collect();
        let basename_start =
            path.char_indices().position(|(byte, _)| byte >= basename_offset).unwrap_or(orig.len());
        let boundary = (0..orig.len())
            .map(|j| {
                j == 0 || is_separator(orig[j - 1]) || (orig[j].is_uppercase() && orig[j - 1].is_lowercase())
            })
            .collect();
        Self { lower, boundary, basename_start }
    }

    /// Points for matching character `j`, without the consecutive and leading-skip terms.
    fn char_score(&self, j: usize) -> i64 {
        let mut points = BASE;
        if j >= self.basename_start {
            points += BASENAME_BONUS;
        }
        if self.boundary[j] {
            points += BOUNDARY_BONUS;
        }
        points
    }

    /// The file name in lower case.
    fn name(&self) -> &[char] {
        &self.lower[self.basename_start..]
    }
}

/// Scores every token against `target`. Each token must match; the total is the sum of the token scores.
fn score_tokens(tokens: &[Vec<char>], target: &Target) -> Option<Score> {
    let mut total: i64 = 0;
    let mut indices: Vec<usize> = Vec::new();
    for token in tokens {
        let (points, matched) = match_token(token, target)?;
        total += points;
        if token.as_slice() == target.name() {
            total += EXACT_BASENAME_BONUS;
        }
        indices.extend(matched);
    }
    indices.sort_unstable();
    indices.dedup();
    Some(Score {
        score: u32::try_from(total.max(0)).unwrap_or(u32::MAX),
        match_ranges: merge_ranges(&indices),
    })
}

/// Best alignment of one token: its score and the matched character indices. `None` when no alignment exists.
fn match_token(query: &[char], target: &Target) -> Option<(i64, Vec<usize>)> {
    let (m, n) = (query.len(), target.lower.len());
    if m == 0 || m > n {
        return None;
    }
    // Cheap rejection before the table: a greedy subsequence check.
    let mut next = 0;
    for &c in &target.lower {
        if next < m && c == query[next] {
            next += 1;
        }
    }
    if next < m {
        return None;
    }

    // best[i * n + j]: best score of matching query[..=i] with query[i] on path character j.
    // back[i * n + j]: the path character matched to query[i - 1] in that best alignment.
    let mut best = vec![NEG; m * n];
    let mut back = vec![NO_PREV; m * n];
    for (j, &c) in target.lower.iter().enumerate() {
        if c == query[0] {
            let skipped = i64::try_from(j).unwrap_or(i64::MAX).min(MAX_LEADING_PENALTY);
            best[j] = target.char_score(j) - skipped;
        }
    }
    for (i, &qc) in query.iter().enumerate().skip(1) {
        let (row, prev) = (i * n, (i - 1) * n);
        // The best previous cell at a column <= j - 2 (a jump, no consecutive bonus).
        let mut jump = NEG;
        let mut jump_from = NO_PREV;
        for j in 0..n {
            if j >= 2 && best[prev + j - 2] != NEG && best[prev + j - 2] > jump {
                jump = best[prev + j - 2];
                jump_from = u32::try_from(j - 2).unwrap_or(NO_PREV);
            }
            if target.lower[j] != qc {
                continue;
            }
            let mut cand = NEG;
            let mut from = NO_PREV;
            if j >= 1 && best[prev + j - 1] != NEG {
                cand = best[prev + j - 1] + CONSECUTIVE_BONUS + target.char_score(j);
                from = u32::try_from(j - 1).unwrap_or(NO_PREV);
            }
            if jump != NEG && jump + target.char_score(j) > cand {
                cand = jump + target.char_score(j);
                from = jump_from;
            }
            best[row + j] = cand;
            back[row + j] = from;
        }
    }

    // The best end of the alignment: the first maximum wins, which keeps the result deterministic.
    let last = (m - 1) * n;
    let mut end: Option<usize> = None;
    for j in 0..n {
        if best[last + j] != NEG && end.is_none_or(|e| best[last + j] > best[last + e]) {
            end = Some(j);
        }
    }
    let end = end?;
    let points = best[last + end];

    let mut indices = vec![0; m];
    indices[m - 1] = end;
    let mut cur = end;
    for i in (1..m).rev() {
        let from = back[i * n + cur] as usize;
        indices[i - 1] = from;
        cur = from;
    }
    Some((points, indices))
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
