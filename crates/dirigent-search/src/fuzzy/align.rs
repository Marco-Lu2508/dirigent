//! Alignment of one query token against the loaded path (the dynamic programme of the scorer) and the buffers that
//! one ranking call reuses for every path. The recurrence is the one of ED11; only the allocation pattern changed.

use super::{
    BASE, BASENAME_BONUS, BOUNDARY_BONUS, CONSECUTIVE_BONUS, MAX_LEADING_PENALTY, is_separator, lower,
};

/// Marks an unreachable cell of the alignment table.
const NEG: i64 = i64::MIN;
/// Marks a cell without a predecessor.
const NO_PREV: u32 = u32::MAX;

/// Buffers reused across paths. [`Scratch::load`] clears and refills them for every path, so a ranking call
/// allocates once instead of several times per path.
#[derive(Default)]
pub(super) struct Scratch {
    /// The path characters as written.
    orig: Vec<char>,
    /// The path characters, case-folded.
    lower: Vec<char>,
    /// Word starts: first character, after a separator, or a camelCase hump.
    boundary: Vec<bool>,
    /// Character index of the first character of the file name.
    basename_start: usize,
    /// `best[i * n + j]`: best score of matching `query[..=i]` with `query[i]` on path character `j`.
    best: Vec<i64>,
    /// `back[i * n + j]`: the path character matched to `query[i - 1]` in that best alignment.
    back: Vec<u32>,
    /// Matched character indices of the last token that asked for them.
    indices: Vec<usize>,
    /// Matched character indices of all tokens of the current path, sorted and deduplicated on demand.
    matches: Vec<usize>,
}

impl Scratch {
    /// Prepares `path` for matching, reusing the buffers.
    pub(super) fn load(&mut self, path: &str, basename_offset: usize) {
        self.orig.clear();
        self.orig.extend(path.chars());
        self.lower.clear();
        self.lower.extend(self.orig.iter().map(|&c| lower(c)));
        let orig = &self.orig;
        self.boundary.clear();
        self.boundary.extend((0..orig.len()).map(|j| {
            j == 0 || is_separator(orig[j - 1]) || (orig[j].is_uppercase() && orig[j - 1].is_lowercase())
        }));
        self.basename_start =
            path.char_indices().position(|(byte, _)| byte >= basename_offset).unwrap_or(self.orig.len());
    }

    /// Whether `token` equals the whole file name (both case-folded).
    pub(super) fn is_name(&self, token: &[char]) -> bool {
        token == &self.lower[self.basename_start..]
    }

    /// Forgets the matched indices collected for the current path.
    pub(super) fn clear_matches(&mut self) {
        self.matches.clear();
    }

    /// Adds the indices of the last aligned token to the current path's matches.
    pub(super) fn collect_matches(&mut self) {
        self.matches.extend_from_slice(&self.indices);
    }

    /// Sorts and deduplicates the collected matches.
    pub(super) fn sort_matches(&mut self) {
        self.matches.sort_unstable();
        self.matches.dedup();
    }

    /// The collected matches; sorted only after [`Scratch::sort_matches`].
    pub(super) fn matches(&self) -> &[usize] {
        &self.matches
    }

    /// Best alignment score of one token against the loaded path. The matched indices go to `self.indices`
    /// only when `want_indices` is set, because the ranking pass needs the score alone. `None` when the token
    /// has no alignment.
    pub(super) fn match_token(&mut self, query: &[char], want_indices: bool) -> Option<i64> {
        let (m, n) = (query.len(), self.lower.len());
        if m == 0 || m > n {
            return None;
        }
        // Cheap rejection before the table: a greedy subsequence check.
        let mut next = 0;
        for &c in &self.lower {
            if next < m && c == query[next] {
                next += 1;
            }
        }
        if next < m {
            return None;
        }

        let lower = &self.lower;
        let boundary = &self.boundary;
        let start = self.basename_start;
        self.best.clear();
        self.best.resize(m * n, NEG);
        self.back.clear();
        self.back.resize(m * n, NO_PREV);
        let best = &mut self.best;
        let back = &mut self.back;

        for (j, &c) in lower.iter().enumerate() {
            if c == query[0] {
                let skipped = i64::try_from(j).unwrap_or(i64::MAX).min(MAX_LEADING_PENALTY);
                best[j] = char_score(boundary, start, j) - skipped;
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
                if lower[j] != qc {
                    continue;
                }
                let mut cand = NEG;
                let mut from = NO_PREV;
                if j >= 1 && best[prev + j - 1] != NEG {
                    cand = best[prev + j - 1] + CONSECUTIVE_BONUS + char_score(boundary, start, j);
                    from = u32::try_from(j - 1).unwrap_or(NO_PREV);
                }
                if jump != NEG && jump + char_score(boundary, start, j) > cand {
                    cand = jump + char_score(boundary, start, j);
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

        if want_indices {
            self.indices.clear();
            self.indices.resize(m, 0);
            self.indices[m - 1] = end;
            let mut cur = end;
            for i in (1..m).rev() {
                let from = back[i * n + cur] as usize;
                self.indices[i - 1] = from;
                cur = from;
            }
        }
        Some(points)
    }
}

/// Points for matching path character `j`, without the consecutive and leading-skip terms.
fn char_score(boundary: &[bool], basename_start: usize, j: usize) -> i64 {
    let mut points = BASE;
    if j >= basename_start {
        points += BASENAME_BONUS;
    }
    if boundary[j] {
        points += BOUNDARY_BONUS;
    }
    points
}
