//! Pure anchors and scroll sync of the merge editor: which lines each pane shows for a chunk, where each chunk starts
//! in every pane, and the scroll position of the other panes for a given scroll position.

#![allow(dead_code)] // The editor component arrives with GIT32.

use dirigent_types::merge::{ChunkKind, Composed, MergeModel};

/// One of the four panes of the merge editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    /// Our side, read-only.
    Ours,
    /// The common ancestor, read-only.
    Base,
    /// Their side, read-only.
    Theirs,
    /// The editable result. Its line ranges come from `Composed.spans`, not from `pane_lines`.
    Result,
}

/// Where one chunk starts in each pane, in pixels from the top of the pane.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    /// Index of the chunk. The final anchor, past the last chunk, has the index of the chunk count.
    pub chunk: usize,
    /// Top of the chunk in each pane, in the order Ours, Base, Theirs, Result.
    pub top: [f64; 4],
}

/// Index of a pane in `Anchor::top`.
fn slot(pane: Pane) -> usize {
    match pane {
        Pane::Ours => 0,
        Pane::Base => 1,
        Pane::Theirs => 2,
        Pane::Result => 3,
    }
}

/// The lines a chunk shows in one of the three read-only panes. `Pane::Result` returns an empty slice: the result
/// pane is served from `Composed.spans` by the caller.
///
/// # Panics
///
/// Never; an out-of-range `chunk` returns an empty slice.
#[must_use]
pub fn pane_lines(model: &MergeModel, chunk: usize, pane: Pane) -> &[String] {
    let Some(c) = model.chunks.get(chunk) else {
        return &[];
    };
    match (pane, c.kind) {
        (Pane::Result, _) => &[],
        (Pane::Base, _)
        | (Pane::Ours, ChunkKind::Stable | ChunkKind::TheirsOnly)
        | (Pane::Theirs, ChunkKind::Stable | ChunkKind::OursOnly) => &c.base,
        (Pane::Ours, ChunkKind::OursOnly | ChunkKind::Both | ChunkKind::Conflict)
        | (Pane::Theirs, ChunkKind::Both) => &c.ours,
        (Pane::Theirs, ChunkKind::TheirsOnly | ChunkKind::Conflict) => &c.theirs,
    }
}

/// Pixels of `lines` lines at `line_h` each.
fn px(lines: usize, line_h: f64) -> f64 {
    f64::from(u32::try_from(lines).unwrap_or(u32::MAX)) * line_h
}

/// Anchors of every chunk, with each pane's tops from cumulative line counts times `line_h`. The result pane counts
/// the lines of each chunk's span in `composed`. One extra final anchor marks the end of every pane.
#[must_use]
pub fn anchors(model: &MergeModel, composed: &Composed, line_h: f64) -> Vec<Anchor> {
    let panes = [Pane::Ours, Pane::Base, Pane::Theirs, Pane::Result];
    let mut tops = [0.0_f64; 4];
    let mut out = Vec::with_capacity(model.chunks.len() + 1);
    for chunk in 0..model.chunks.len() {
        out.push(Anchor { chunk, top: tops });
        for pane in panes {
            let lines = match pane {
                Pane::Result => composed.spans.get(chunk).map_or(0, |s| {
                    usize::try_from(s.end_line.saturating_sub(s.start_line)).unwrap_or(usize::MAX)
                }),
                _ => pane_lines(model, chunk, pane).len(),
            };
            tops[slot(pane)] += px(lines, line_h);
        }
    }
    out.push(Anchor { chunk: model.chunks.len(), top: tops });
    out
}

/// The scroll position of pane `to` that matches `scroll_top` in pane `from`.
///
/// The position is clamped to the span of `from`, then interpolated linearly inside the chunk that holds it. An empty
/// list of anchors returns `scroll_top` unchanged.
#[must_use]
pub fn sync_offset(anchors: &[Anchor], from: Pane, to: Pane, scroll_top: f64) -> f64 {
    let (Some(first), Some(last)) = (anchors.first(), anchors.last()) else {
        return scroll_top;
    };
    let (from_slot, to_slot) = (slot(from), slot(to));
    let s = scroll_top.clamp(first.top[from_slot], last.top[from_slot]);
    // Last anchor whose `from` top is at or before `s`; spans with zero height resolve to the later anchor.
    let i = anchors.partition_point(|a| a.top[from_slot] <= s).saturating_sub(1);
    let Some(next) = anchors.get(i + 1) else {
        return last.top[to_slot];
    };
    let cur = &anchors[i];
    let span = next.top[from_slot] - cur.top[from_slot];
    if span <= 0.0 {
        return cur.top[to_slot];
    }
    let t = (s - cur.top[from_slot]) / span;
    cur.top[to_slot] + t * (next.top[to_slot] - cur.top[to_slot])
}

#[cfg(test)]
mod tests {
    use dirigent_types::merge::{MergeChunk, ResultSpan};

    use super::*;

    fn lines(n: usize, tag: &str) -> Vec<String> {
        (0..n).map(|i| format!("{tag}{i}\n")).collect()
    }

    fn chunk(kind: ChunkKind, base: usize, ours: usize, theirs: usize) -> MergeChunk {
        MergeChunk { kind, base: lines(base, "b"), ours: lines(ours, "o"), theirs: lines(theirs, "t") }
    }

    /// Chunk 0: a conflict with 10 base, 2 ours and 5 theirs lines; chunk 1: stable with 4 base lines.
    fn model() -> MergeModel {
        MergeModel { chunks: vec![chunk(ChunkKind::Conflict, 10, 2, 5), chunk(ChunkKind::Stable, 4, 0, 0)] }
    }

    /// The result spans of `model()` with chunk 0 taking its 10 marker lines: `<<<<<<<`, 2 ours, `=======`, 5 theirs,
    /// `>>>>>>>`.
    fn composed() -> Composed {
        Composed {
            text: String::new(),
            unresolved: vec![0],
            spans: vec![
                ResultSpan { chunk: 0, start_line: 0, end_line: 10 },
                ResultSpan { chunk: 1, start_line: 10, end_line: 14 },
            ],
        }
    }

    #[test]
    fn pane_lines_table_has_one_cell_per_kind_and_pane() {
        let kinds = [
            (ChunkKind::Stable, ["base", "base", "base"]),
            (ChunkKind::OursOnly, ["ours", "base", "base"]),
            (ChunkKind::TheirsOnly, ["base", "base", "theirs"]),
            (ChunkKind::Both, ["ours", "base", "ours"]),
            (ChunkKind::Conflict, ["ours", "base", "theirs"]),
        ];
        for (kind, [ours, base, theirs]) in kinds {
            let m = MergeModel {
                chunks: vec![MergeChunk {
                    kind,
                    base: lines(1, "B"),
                    ours: lines(1, "O"),
                    theirs: lines(1, "T"),
                }],
            };
            let pick = |tag: &str| match tag {
                "base" => lines(1, "B"),
                "ours" => lines(1, "O"),
                _ => lines(1, "T"),
            };
            assert_eq!(pane_lines(&m, 0, Pane::Ours), &pick(ours)[..], "{kind:?} ours");
            assert_eq!(pane_lines(&m, 0, Pane::Base), &pick(base)[..], "{kind:?} base");
            assert_eq!(pane_lines(&m, 0, Pane::Theirs), &pick(theirs)[..], "{kind:?} theirs");
        }
    }

    #[test]
    fn pane_lines_result_and_out_of_range_are_empty() {
        let m = model();
        assert!(pane_lines(&m, 0, Pane::Result).is_empty(), "result pane is served elsewhere");
        assert!(pane_lines(&m, 9, Pane::Ours).is_empty(), "out of range is empty");
    }

    #[test]
    fn anchors_are_cumulative_with_a_final_anchor() {
        let a = anchors(&model(), &composed(), 20.0);
        assert_eq!(a.len(), 3);
        assert_eq!(a[0].top, [0.0; 4]);
        assert_eq!(a[1].top, [40.0, 200.0, 100.0, 200.0]);
        assert_eq!(a[2].top, [120.0, 280.0, 180.0, 280.0]);
        assert_eq!(a[2].chunk, 2);
    }

    #[test]
    fn ours_middle_maps_to_theirs_middle() {
        let a = anchors(&model(), &composed(), 20.0);
        let got = sync_offset(&a, Pane::Ours, Pane::Theirs, 20.0);
        assert!((got - 50.0).abs() < 1e-9, "got {got}");
    }

    #[test]
    fn scroll_end_maps_to_end() {
        let a = anchors(&model(), &composed(), 20.0);
        assert!((sync_offset(&a, Pane::Ours, Pane::Theirs, 120.0) - 180.0).abs() < 1e-9);
        assert!((sync_offset(&a, Pane::Ours, Pane::Theirs, 999.0) - 180.0).abs() < 1e-9);
        assert!((sync_offset(&a, Pane::Ours, Pane::Theirs, -5.0)).abs() < 1e-9);
    }

    #[test]
    fn round_trip_returns_within_a_pixel() {
        let a = anchors(&model(), &composed(), 20.0);
        let there = sync_offset(&a, Pane::Ours, Pane::Theirs, 25.0);
        let back = sync_offset(&a, Pane::Theirs, Pane::Ours, there);
        assert!((back - 25.0).abs() < 1.0, "back {back}");
    }

    #[test]
    fn empty_anchors_return_the_input() {
        assert!((sync_offset(&[], Pane::Ours, Pane::Theirs, 17.5) - 17.5).abs() < 1e-9);
    }
}
