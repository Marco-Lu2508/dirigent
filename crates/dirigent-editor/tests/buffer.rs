//! Acceptance tests for the ED1 rope buffer and line model.

use std::time::Instant;

use dirigent_editor::buffer::Buffer;
use dirigent_editor::error::EditorError;
use dirigent_editor::lines::Position;
use dirigent_types::editor::LineEnding;

fn pos(line: u32, col: u32) -> Position {
    Position { line, col }
}

/// Deterministic LCG so the generated inputs are reproducible without a rand dependency.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick(&mut self, n: usize) -> usize {
        usize::try_from(self.below(u64::try_from(n).unwrap_or(u64::MAX))).unwrap_or(0)
    }
}

/// Builds 50 synthetic inputs covering LF, CRLF, BOM, no trailing newline, empty string and mixed endings.
fn generated_inputs() -> Vec<String> {
    let mut rng = Lcg(42);
    let fragments = ["alpha", "β", "", "x y", "tab\there", "emoji 🙂"];
    let breaks = ["\n", "\r\n", "\n\n"];
    let mut out = vec![String::new(), "a".to_owned(), "\u{feff}".to_owned()];
    while out.len() < 50 {
        let mut s = String::new();
        if rng.below(4) == 0 {
            s.push('\u{feff}');
        }
        let n = rng.below(6);
        for i in 0..n {
            s.push_str(fragments[rng.pick(fragments.len())]);
            if i + 1 < n || rng.below(2) == 0 {
                s.push_str(breaks[rng.pick(breaks.len())]);
            }
        }
        out.push(s);
    }
    out
}

#[test]
fn test1_crlf_detection_and_round_trip() {
    let b = Buffer::from_text("a\r\nb");
    assert_eq!(b.line_ending(), LineEnding::Crlf);
    assert_eq!(b.len_lines(), 2);
    assert_eq!(b.line(0).as_deref(), Some("a"));
    for input in generated_inputs() {
        let b = Buffer::from_text(&input);
        assert_eq!(b.to_file_text(), input, "round trip failed for {input:?}");
    }
}

#[test]
fn test2_bom_is_recorded_and_restored() {
    let b = Buffer::from_text("\u{feff}x");
    assert!(b.bom());
    assert_eq!(b.to_file_text(), "\u{feff}x");
    assert_eq!(b.to_text_body(), "x");
}

#[test]
fn test3_mixed_endings_kept_verbatim() {
    let b = Buffer::from_text("a\nb\r\nc");
    assert_eq!(b.to_file_text(), "a\nb\r\nc");
    assert_eq!(b.line_ending(), LineEnding::Lf);
}

#[test]
fn test4_insert_and_delete_line_effects() {
    let mut b = Buffer::from_text("a\nb");
    let changed = b.insert(pos(1, 0), "X").expect("valid insert");
    assert_eq!(b.to_file_text(), "a\nXb");
    assert_eq!(changed.lines, 1..2);

    let mut b = Buffer::from_text("a\nb");
    let before = b.len_lines();
    b.delete(pos(0, 1)..pos(1, 0)).expect("valid delete");
    assert_eq!(b.to_file_text(), "ab");
    assert_eq!(b.len_lines(), before - 1);
}

#[test]
fn test5_out_of_range_leaves_buffer_unchanged() {
    let mut b = Buffer::from_text("a\nb");
    let rev = b.revision();
    let err = b.insert(pos(9, 0), "X").unwrap_err();
    assert_eq!(err, EditorError::OutOfRange { pos: pos(9, 0) });
    assert_eq!(b.to_file_text(), "a\nb");
    assert_eq!(b.revision(), rev);
}

#[test]
fn test6_revision_counts_successful_mutations_only() {
    let mut b = Buffer::from_text("a\nb");
    assert_eq!(b.revision(), 0);
    b.insert(pos(0, 0), "x").expect("ok");
    assert_eq!(b.revision(), 1);
    assert!(b.insert(pos(9, 9), "x").is_err());
    assert_eq!(b.revision(), 1);
    b.delete(pos(0, 0)..pos(0, 1)).expect("ok");
    assert_eq!(b.revision(), 2);
    assert!(b.is_dirty());
    b.mark_saved();
    assert!(!b.is_dirty());
}

#[test]
fn test7_smoke_50k_lines_1k_inserts_under_3s() {
    let text: String = (0..50_000).fold(String::new(), |mut acc, i| {
        use std::fmt::Write;
        let _ = writeln!(acc, "line {i}");
        acc
    });
    let mut b = Buffer::from_text(&text);
    let mut rng = Lcg(7);
    let start = Instant::now();
    for _ in 0..1_000 {
        let line = u32::try_from(rng.below(u64::from(b.len_lines()) - 1)).unwrap_or(0);
        b.insert(pos(line, 0), "x").expect("line exists");
    }
    let elapsed = start.elapsed();
    assert!(elapsed.as_secs_f64() < 3.0, "took {elapsed:?}");
}
