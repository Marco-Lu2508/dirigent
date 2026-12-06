//! Acceptance tests for the ED4 syntax highlighter (syntect backend, P2 decision D2).

use dirigent_editor::buffer::Buffer;
use dirigent_editor::edit::EditCommand;
use dirigent_editor::highlight::{
    HighlightCache, Language, MAX_LINES_PER_CALL, highlight_lines, syntax_set_loads,
};
use dirigent_editor::lines::Position;
use dirigent_types::editor::{HighlightClass, HighlightSpan};
use dirigent_types::files::WorkspacePath;

#[allow(clippy::expect_used)] // a missing fixture is a broken checkout: fail loudly
fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/highlight/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("fixture exists")
}

fn spans_on(spans: &[HighlightSpan], line: u32) -> Vec<HighlightSpan> {
    spans.iter().copied().filter(|s| s.line == line).collect()
}

fn text_of(buf: &Buffer, s: &HighlightSpan) -> String {
    buf.line(s.line)
        .unwrap_or_default()
        .chars()
        .skip(s.start_col as usize)
        .take((s.end_col - s.start_col) as usize)
        .collect()
}

fn has(buf: &Buffer, spans: &[HighlightSpan], line: u32, text: &str, class: HighlightClass) -> bool {
    spans.iter().any(|s| s.line == line && s.class == class && text_of(buf, s) == text)
}

#[test]
fn test1_rust_keyword_function_and_string() {
    let buf = Buffer::from_text(&fixture("sample.rs"));
    let spans = highlight_lines(&buf, Language::Rust, 0..10);
    let line0 = spans_on(&spans, 0);
    let fn_span = line0.iter().find(|s| text_of(&buf, s) == "fn").expect("fn span");
    assert_eq!((fn_span.start_col, fn_span.end_col), (0, 2));
    assert_eq!(fn_span.class, HighlightClass::Keyword);
    assert!(
        line0.iter().any(|s| text_of(&buf, s) == "main"
            && matches!(s.class, HighlightClass::Function | HighlightClass::Plain))
    );
    assert!(has(&buf, &spans, 3, "\"hi\"", HighlightClass::String));
}

#[test]
fn test2_typescript_keyword_number_string_comment() {
    // syntect 5.3.0 ships no TypeScript grammar: `.ts` uses the JavaScript grammar (see highlight::syntect docs).
    let buf = Buffer::from_text(&fixture("sample.ts"));
    let spans = highlight_lines(&buf, Language::TypeScript, 0..1);
    assert!(has(&buf, &spans, 0, "const", HighlightClass::Keyword));
    assert!(has(&buf, &spans, 0, "1", HighlightClass::Number));

    let buf = Buffer::from_text("const s = \"a\"; // c\n");
    let spans = highlight_lines(&buf, Language::TypeScript, 0..1);
    assert!(has(&buf, &spans, 0, "\"a\"", HighlightClass::String));
    assert!(spans_on(&spans, 0).iter().any(|s| s.class == HighlightClass::Comment));
}

#[test]
fn typescript_uses_the_javascript_grammar_and_has_no_type_spans() {
    // Documented limit (P2 D2): a type annotation gets no `Type` span because the JavaScript grammar is used.
    // A future real TypeScript grammar must flip this assertion on purpose.
    let buf = Buffer::from_text("let x: number = 1;\n");
    let spans = highlight_lines(&buf, Language::TypeScript, 0..1);
    assert!(spans.iter().all(|s| s.class != HighlightClass::Type), "got {spans:?}");
}

#[test]
fn test3_markdown_heading_and_plain_is_empty() {
    let buf = Buffer::from_text(&fixture("sample.md"));
    let md = highlight_lines(&buf, Language::Markdown, 0..3);
    assert!(!spans_on(&md, 0).is_empty(), "heading line has a span");
    let plain = highlight_lines(&buf, Language::Plain, 0..3);
    assert_eq!(plain, Vec::new());
    let unknown = WorkspacePath::new("notes/readme.xyz").expect("path");
    assert_eq!(Language::from_path(&unknown), Language::Plain);
}

#[test]
fn test4_edit_then_rehighlight_keeps_prefix_spans() {
    let mut buf = Buffer::from_text(&fixture("sample.rs"));
    let before = highlight_lines(&buf, Language::Rust, 0..10);
    buf.apply(EditCommand::Insert { at: Position { line: 3, col: 0 }, text: "\"x".to_owned() })
        .expect("insert");
    let after = highlight_lines(&buf, Language::Rust, 0..10);
    let prefix = |v: &[HighlightSpan]| v.iter().filter(|s| s.line < 3).copied().collect::<Vec<_>>();
    assert_eq!(prefix(&before), prefix(&after));
    assert!(spans_on(&after, 3).iter().any(|s| s.class == HighlightClass::String));
}

#[test]
fn test5_chunking_caps_each_call_at_200_lines() {
    let text: String = (0..5000).map(|i| format!("let v{i} = {i};\n")).collect::<Vec<_>>().concat();
    let buf = Buffer::from_text(&text);
    let mut cache = HighlightCache::new();
    let mut all = Vec::new();
    let mut line = 0;
    while line < 5000 {
        all.extend(cache.highlight(&buf, Language::Rust, line..5000));
        assert!(cache.stats().lines_parsed <= MAX_LINES_PER_CALL);
        line += MAX_LINES_PER_CALL;
    }
    assert!((0..5000).all(|l| !spans_on(&all, l).is_empty()), "every line has spans");
}

#[test]
fn test6_one_edit_at_line_25000_reparses_only_from_that_line() {
    let text: String = (0..50_000).map(|i| format!("let v{i} = {i};\n")).collect::<Vec<_>>().concat();
    let mut buf = Buffer::from_text(&text);
    let mut cache = HighlightCache::new();
    // Parse 25000..25200 once, so checkpoints exist up to line 25200.
    cache.highlight(&buf, Language::Rust, 25_000..25_200);
    buf.apply(EditCommand::Insert { at: Position { line: 25_000, col: 0 }, text: "\"x".to_owned() })
        .expect("insert");
    let spans = cache.highlight(&buf, Language::Rust, 25_000..25_200);
    let stats = cache.stats();
    // Only the chunk from the edited line onward is parsed: the checkpoint at 25000 is reused, 200 lines re-parsed.
    assert_eq!(stats.parse_start, 25_000, "restart at the checkpoint of the changed line");
    assert_eq!(stats.lines_parsed, 200);
    assert!(spans_on(&spans, 25_000).iter().any(|s| s.class == HighlightClass::String));
}

#[test]
fn test7_syntax_set_is_loaded_once() {
    let buf = Buffer::from_text(&fixture("sample.rs"));
    let _ = highlight_lines(&buf, Language::Rust, 0..10);
    let _ = highlight_lines(&buf, Language::Rust, 0..10);
    assert_eq!(syntax_set_loads(), 1);
}

#[test]
fn test8_extension_match_is_case_insensitive() {
    let upper = WorkspacePath::new("src/MAIN.RS").expect("path");
    assert_eq!(Language::from_path(&upper), Language::Rust);
}
