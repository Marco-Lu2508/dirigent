//! Acceptance tests of word spans and row layout (GIT3).

use dirigent_diff::layout::{RowView, inline_rows, paired, row_count, split_rows, window_rows};
use dirigent_diff::words::{WORD_DIFF_MAX_BYTES, word_spans};
use dirigent_types::{DiffLine, DiffViewMode, FileDiff, FileStatus, Hunk, LineKind, Span};
use std::time::Instant;

fn dl(kind: LineKind, old_no: Option<u32>, new_no: Option<u32>, text: &str) -> DiffLine {
    DiffLine { kind, old_no, new_no, text: text.to_string(), no_newline: false }
}

fn hunk(id: u32, lines: Vec<DiffLine>) -> Hunk {
    Hunk { id, old_start: 1, old_lines: 1, new_start: 1, new_lines: 1, heading: String::new(), lines }
}

fn file(hunks: Vec<Hunk>) -> FileDiff {
    FileDiff {
        path: "f.txt".into(),
        old_path: None,
        status: FileStatus::Modified,
        binary: false,
        submodule: false,
        old_mode: None,
        new_mode: None,
        similarity: None,
        additions: 0,
        deletions: 0,
        hunks,
        truncated: false,
        token: String::new(),
    }
}

/// Context line, then the removed lines, then the added lines, then a context line.
fn change_hunk(removed: &[&str], added: &[&str]) -> Hunk {
    let mut lines = vec![dl(LineKind::Context, Some(1), Some(1), "ctx")];
    for (i, t) in removed.iter().enumerate() {
        lines.push(dl(LineKind::Removed, Some(2 + u32::try_from(i).unwrap_or(u32::MAX)), None, t));
    }
    for (i, t) in added.iter().enumerate() {
        lines.push(dl(LineKind::Added, None, Some(2 + u32::try_from(i).unwrap_or(u32::MAX)), t));
    }
    lines.push(dl(LineKind::Context, Some(9), Some(9), "end"));
    hunk(0, lines)
}

/// Deterministic generator (splitmix64), so the generated diffs are the same on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn random_file(rng: &mut Rng) -> FileDiff {
    let hunk_count = rng.below(5);
    let mut hunks = Vec::new();
    for id in 0..hunk_count {
        let n = rng.below(10);
        let mut lines = Vec::new();
        for _ in 0..n {
            let text = format!("w{} x{}", rng.below(4), rng.below(3));
            let kind = match rng.below(3) {
                0 => LineKind::Context,
                1 => LineKind::Removed,
                _ => LineKind::Added,
            };
            lines.push(dl(kind, Some(1), Some(1), &text));
        }
        hunks.push(hunk(u32::try_from(id).unwrap_or(u32::MAX), lines));
    }
    file(hunks)
}

#[test]
fn test1_word_spans_mark_changed_word() {
    let (old, new) = word_spans("let x = 1;", "let y = 1;");
    assert_eq!(old, vec![Span { start: 4, end: 5 }]);
    assert_eq!(new, vec![Span { start: 4, end: 5 }]);
}

#[test]
fn test1_word_spans_on_char_boundaries() {
    let (old, new) = word_spans("é a", "é b");
    assert_eq!(old, vec![Span { start: 3, end: 4 }]);
    assert_eq!(new, vec![Span { start: 3, end: 4 }]);
    for (text, spans) in [("é a", &old), ("é b", &new)] {
        for s in spans {
            assert!(text.is_char_boundary(s.start as usize));
            assert!(text.is_char_boundary(s.end as usize));
        }
    }
}

#[test]
fn test2_long_or_equal_lines_get_no_spans() {
    let long_old = "x ".repeat(1000) + "x";
    let long_new = "y ".repeat(1000) + "y";
    assert_eq!(long_old.len(), WORD_DIFF_MAX_BYTES + 1);
    assert_eq!(word_spans(&long_old, &long_new), (Vec::new(), Vec::new()));
    assert_eq!(word_spans("same words", "same words"), (Vec::new(), Vec::new()));
}

#[test]
fn test3_split_and_inline_rows_of_change_block() {
    let h = hunk(
        0,
        vec![
            dl(LineKind::Removed, Some(1), None, "a"),
            dl(LineKind::Removed, Some(2), None, "b"),
            dl(LineKind::Added, None, Some(1), "A"),
            dl(LineKind::Added, None, Some(2), "B"),
            dl(LineKind::Added, None, Some(3), "C"),
        ],
    );
    let f = file(vec![h.clone()]);
    let split = window_rows(&f, DiffViewMode::Split, 0, usize::MAX, false);
    assert_eq!(split.len(), 4, "1 header + 3 body rows");
    match &split[3] {
        RowView::Split { left, right } => {
            assert!(left.is_none());
            assert_eq!(right.as_ref().map(|c| c.text.as_str()), Some("C"));
        }
        other => panic!("expected split row, got {other:?}"),
    }
    let inline = window_rows(&f, DiffViewMode::Inline, 0, usize::MAX, false);
    assert_eq!(inline.len(), 6, "1 header + 5 lines");
    assert_eq!(paired(&h), vec![(Some(0), Some(2)), (Some(1), Some(3)), (None, Some(4))]);
}

#[test]
fn test4_row_count_and_windows_match_full_view() {
    let mut rng = Rng(42);
    for _ in 0..20 {
        let f = random_file(&mut rng);
        for mode in [DiffViewMode::Inline, DiffViewMode::Split] {
            let full = window_rows(&f, mode, 0, usize::MAX, true);
            assert_eq!(row_count(&f, mode), full.len());
            for first in [0usize, 1, 2, 5, full.len().saturating_sub(1), full.len() + 3] {
                for count in [1usize, 3, 7] {
                    let end = (first + count).min(full.len());
                    let want = full.get(first..end).map_or(Vec::new(), <[RowView]>::to_vec);
                    assert_eq!(window_rows(&f, mode, first, count, true), want);
                }
            }
        }
    }
}

#[test]
fn test5_large_window_is_bounded_and_fast() {
    let lines: Vec<DiffLine> =
        (0..10_000u32).map(|i| dl(LineKind::Added, None, Some(i + 1), &format!("line {i}"))).collect();
    let f = file(vec![hunk(0, lines)]);
    let start = Instant::now();
    let rows = window_rows(&f, DiffViewMode::Inline, 5000, 80, true);
    let elapsed = start.elapsed();
    assert_eq!(rows.len(), 80);
    for (k, row) in rows.iter().enumerate() {
        match row {
            RowView::Inline { text, .. } => assert_eq!(text, &format!("line {}", 4999 + k)),
            other => panic!("expected inline row, got {other:?}"),
        }
    }
    assert!(elapsed.as_millis() < 500, "took {elapsed:?}");
    assert_eq!(inline_rows(&f).len(), 10_001);
    assert_eq!(split_rows(&f).len(), 10_001);
}

#[test]
fn test6_pairing_spans_only_changed_word() {
    let f = file(vec![change_hunk(&["foo(a)"], &["foo(b)"])]);
    let rows = window_rows(&f, DiffViewMode::Inline, 0, usize::MAX, true);
    let spans_of = |row: &RowView| match row {
        RowView::Inline { spans, .. } => spans.clone(),
        _ => Vec::new(),
    };
    assert!(spans_of(&rows[1]).is_empty(), "context line has no spans");
    assert_eq!(spans_of(&rows[2]), vec![Span { start: 4, end: 5 }]);
    assert_eq!(spans_of(&rows[3]), vec![Span { start: 4, end: 5 }]);

    let pure = file(vec![change_hunk(&[], &["brand new line"])]);
    let rows = window_rows(&pure, DiffViewMode::Inline, 0, usize::MAX, true);
    assert!(spans_of(&rows[2]).is_empty(), "pure addition gets no spans");
}
