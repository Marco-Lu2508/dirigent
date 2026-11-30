//! Acceptance tests of the full-text index (docs/plans/P1-history-tasks.md, task H20, tests 1 and 5 to 13).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use dirigent_history::sources::claude::{AGENT_ID, ClaudeCodeSource};
use dirigent_history::{HistorySource, SearchFilter, turn_chunks};
use dirigent_types::{MessageId, Transcript, TranscriptItem};
use h20_common::{claude, natives, search, search_with, setup};
use support::{BASIC, EDGE, MINIMAL, claude_fixtures, ms, session_file};

#[test]
fn h20_1_turn_chunks_of_the_basic_fixture() {
    let source = ClaudeCodeSource::with_projects_dir(claude_fixtures());
    let basic = source
        .load(&dirigent_history::SourceLocation::file(session_file(&claude_fixtures(), BASIC)))
        .unwrap();
    let chunks = turn_chunks(&basic.transcript);
    let shown: Vec<(u32, &str)> =
        chunks.iter().map(|chunk| (chunk.item_index, chunk.text.as_str())).collect();
    assert_eq!(
        shown,
        [
            (
                0,
                "Please read the README and summarise it.\nRead /home/dev/demo/README.md\n\
                 The README describes a tiny demo project."
            ),
            (
                5,
                "Now fix the typo in [main.rs](file:///home/dev/demo/src/main.rs)\n\
                 Edit /home/dev/demo/src/main.rs\nFixed."
            ),
        ]
    );
    for chunk in &chunks {
        assert!(!chunk.text.contains("The user wants a summary"), "thoughts are not indexed");
        assert!(!chunk.text.contains("# Demo"), "tool output is not indexed");
        assert!(!chunk.text.contains("pritnln"), "diffs are not indexed");
    }

    // A chunk over 32 KiB is cut on a character boundary: 'é' has two bytes, the leading 'x' shifts them.
    let long = format!("x{}", "é".repeat(40_000));
    let transcript = Transcript {
        items: vec![TranscriptItem::UserMessage {
            id: MessageId::new("u"),
            text: long,
            attachments: Vec::new(),
        }],
    };
    let chunks = turn_chunks(&transcript);
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].text.len(), 32 * 1024 - 1, "the last whole character that fits");
    assert!(chunks[0].text[1..].chars().all(|ch| ch == 'é'));
}

#[test]
fn h20_5_readme_finds_the_basic_session_at_item_zero_with_a_highlight() {
    let setup = setup();
    assert_eq!(setup.index_all(), 3);
    let hits = search(&setup.index, "README");
    assert_eq!(natives(&hits), [BASIC], "the title also contains README, but the session appears once");
    let hit = &hits[0];
    assert_eq!(hit.key, claude(BASIC));
    assert_eq!(hit.item_index, Some(0));
    assert!(hit.score > 0.0);
    let snippet = hit.snippet.as_ref().unwrap();
    assert!(snippet.text.contains("Please read the README and summarise it."), "{}", snippet.text);
    assert!(!snippet.highlights.is_empty(), "{snippet:?}");
    assert!(snippet.highlights.iter().all(|range| &snippet.text[range.clone()] == "README"), "{snippet:?}");

    let hits = search(&setup.index, "screenshot");
    assert_eq!(natives(&hits), [EDGE]);
    assert_eq!(hits[0].item_index, Some(10), "the last prompt of the edge session");
    let snippet = hits[0].snippet.as_ref().unwrap();
    assert!(snippet.highlights.iter().any(|range| &snippet.text[range.clone()] == "screenshot"));

    let codex = SearchFilter { agents: vec!["codex".into()], ..SearchFilter::default() };
    assert_eq!(natives(&search_with(&setup.index, "README", codex)), Vec::<&str>::new());
    let claude_only = SearchFilter { agents: vec!["claude-code".into()], ..SearchFilter::default() };
    assert_eq!(natives(&search_with(&setup.index, "README", claude_only)), [BASIC]);

    // Words from several turns and from the title: all must match, in any order.
    assert_eq!(natives(&search(&setup.index, "typo README")), [BASIC]);
    assert_eq!(natives(&search(&setup.index, "typo screenshot")), Vec::<&str>::new());
    assert_eq!(natives(&search(&setup.index, "\"fix the typo\"")), [BASIC], "phrases need adjacent words");
    assert_eq!(natives(&search(&setup.index, "\"typo the fix\"")), Vec::<&str>::new());
    assert!(
        search(&setup.index, "readme -demo").is_empty(),
        "every document with README also has demo: excluded"
    );
    assert_eq!(natives(&search(&setup.index, "readme -summarise")), [BASIC], "the title still qualifies");
    // A word of the title only: reported without an item.
    assert!(search(&setup.index, "archived").is_empty(), "the archive marker was removed from the title");
    let hits = search(&setup.index, "title:demo");
    assert_eq!(natives(&hits), [BASIC]);
    assert_eq!(hits[0].item_index, None, "only the title matched");
    let snippet = hits[0].snippet.as_ref().unwrap();
    assert_eq!(snippet.text, "Demo README and typo");
    let marked: Vec<&str> = snippet.highlights.iter().map(|range| &snippet.text[range.clone()]).collect();
    assert_eq!(marked, ["Demo"]);
}

#[test]
fn h20_6_filters_include_and_exclude() {
    let setup = setup();
    setup.index_all();
    let any = "README OR hello OR screenshot";
    assert_eq!(search(&setup.index, any).len(), 3);
    let run = |filter: SearchFilter| {
        let mut found = natives(&search_with(&setup.index, any, filter))
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        found.sort();
        found
    };
    let sorted = |ids: &[&str]| {
        let mut ids: Vec<String> = ids.iter().map(|id| (*id).to_owned()).collect();
        ids.sort();
        ids
    };

    let project = |project: &str| SearchFilter { project: Some(project.into()), ..SearchFilter::default() };
    assert_eq!(run(project("/home/dev/demo")), sorted(&[BASIC, EDGE]));
    assert_eq!(run(project("/home/dev/other/proj")), sorted(&[MINIMAL]));
    assert_eq!(
        run(project("/home/dev")),
        sorted(&[BASIC, EDGE, MINIMAL]),
        "a directory includes what is below it"
    );
    assert_eq!(run(project("/home/dev/dem")), Vec::<String>::new());
    assert_eq!(run(project("/nowhere")), Vec::<String>::new());

    let model = |models: &[&str]| SearchFilter {
        models: models.iter().map(|m| (*m).to_owned()).collect(),
        ..SearchFilter::default()
    };
    assert_eq!(run(model(&["claude-opus-4-1"])), sorted(&[BASIC]));
    assert_eq!(run(model(&["claude-sonnet-4-6"])), sorted(&[BASIC, EDGE]));
    assert_eq!(run(model(&["claude-opus-4-1", "gpt-9"])), sorted(&[BASIC]), "any of the models");
    assert_eq!(run(model(&["gpt-9"])), Vec::<String>::new());

    let between = |from: Option<&str>, to: Option<&str>| SearchFilter {
        updated_from_ms: from.map(ms),
        updated_to_ms: to.map(ms),
        ..SearchFilter::default()
    };
    assert_eq!(run(between(Some("2026-03-02T00:00:00Z"), None)), sorted(&[EDGE, MINIMAL]));
    assert_eq!(run(between(None, Some("2026-03-01T23:59:59Z"))), sorted(&[BASIC]));
    assert_eq!(run(between(Some("2026-03-02T09:00:14Z"), Some("2026-03-02T09:00:14Z"))), sorted(&[EDGE]));
    assert_eq!(run(between(Some("2026-04-01T00:00:00Z"), None)), Vec::<String>::new());
    assert!(
        run(between(Some("2026-03-02T00:00:00Z"), Some("2026-03-01T00:00:00Z"))).is_empty(),
        "an empty range"
    );

    // Filters combine.
    let combined = SearchFilter {
        project: Some("/home/dev/demo".into()),
        models: vec!["claude-sonnet-4-6".into()],
        updated_from_ms: Some(ms("2026-03-02T00:00:00Z")),
        agents: vec![AGENT_ID.into()],
        ..SearchFilter::default()
    };
    assert_eq!(run(combined), sorted(&[EDGE]));
}
