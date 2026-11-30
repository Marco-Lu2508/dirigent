//! Acceptance tests of the history catalog (docs/plans/P1-history-tasks.md, task H20, tests 2 to 4 and 13) and
//! the behaviour around them: removal, the link to Dirigent sessions, the index binding.

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod h20_common;
mod support;

use std::collections::HashSet;

use dirigent_history::{
    HistoryCatalog, HistoryIndex, KnownStamps, ListCursor, ScanDiff, ScanEntry, SearchFilter, SessionKey,
    SourceStamp,
};
use h20_common::{agent, assert_none, meta, setup};
use support::{BASIC, EDGE, MINIMAL, ms, session_file};

fn keys(entries: &[dirigent_history::CatalogEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.meta.key.native_id.clone()).collect()
}

fn diff_of(metas: Vec<dirigent_history::SessionMeta>) -> ScanDiff {
    ScanDiff { changed: metas, ..ScanDiff::default() }
}

#[test]
fn h20_2_first_diff_lists_three_sessions_newest_first_with_every_field() {
    let setup = setup();
    let (listed, next) = setup.catalog.list(&SearchFilter::default(), None, 100).unwrap();
    assert_eq!(next, None);
    // The session without timestamps was given the newest modification time, the edge session is from March 2nd.
    assert_eq!(keys(&listed), [MINIMAL, EDGE, BASIC]);

    // Every field survives the round trip: the catalog returns exactly what the source read.
    for entry in &listed {
        let read = setup.first_diff.changed.iter().find(|meta| meta.key == entry.meta.key).unwrap();
        assert_eq!(&entry.meta, read);
        assert_eq!(entry.dirigent_session, None);
    }
    let basic = &listed[2];
    assert_eq!(basic.meta.title.as_deref(), Some("Demo README and typo"));
    assert_eq!(basic.meta.cwd.as_deref(), Some("/home/dev/demo"));
    assert_eq!(basic.meta.git_branch.as_deref(), Some("main"));
    assert_eq!(basic.meta.models, ["claude-sonnet-4-6", "claude-opus-4-1"]);
    assert_eq!(basic.meta.created_at_ms, ms("2026-03-01T10:00:00Z"));
    assert_eq!(basic.meta.updated_at_ms, ms("2026-03-01T10:01:04Z"));
    assert_eq!(basic.meta.message_count, 4);
    assert_eq!(basic.meta.usage.input_tokens, 1033);
    assert_eq!(basic.meta.usage.cache_write_tokens, 300);
    assert_eq!(basic.meta.location.path, session_file(&setup.projects, BASIC));
    assert_eq!(basic.meta.stamp.len, std::fs::metadata(&basic.meta.location.path).unwrap().len());
    assert_eq!(basic.project.as_deref(), Some("/home/dev/demo"));
    assert_eq!(listed[1].project.as_deref(), Some("/home/dev/demo"));
    assert_eq!(listed[0].project.as_deref(), Some("/home/dev/other/proj"));
    assert_eq!(listed[0].meta.updated_at_ms, ms(h20_common::MINIMAL_MODIFIED));

    // Four locations are known, the one without conversation included.
    let known = setup.catalog.known_stamps(&agent()).unwrap();
    assert_eq!(known.len(), 4);
    let expected: KnownStamps = setup.first_diff.new_stamps().map(|(l, s)| (l.clone(), s)).collect();
    assert_eq!(known, expected);

    // Reopening the file keeps both.
    drop(setup.catalog);
    let reopened = HistoryCatalog::open(&setup.guard.path().join("index/history.sqlite3")).unwrap();
    assert_eq!(keys(&reopened.list(&SearchFilter::default(), None, 100).unwrap().0), [MINIMAL, EDGE, BASIC]);
    assert_eq!(reopened.known_stamps(&agent()).unwrap(), expected);
    assert_eq!(reopened.revision().unwrap(), 1);
}

#[test]
fn h20_3_a_changed_format_version_drops_the_stamps() {
    let setup = setup();
    let (catalog, registry) = (&setup.catalog, &setup.registry);
    assert!(catalog.check_format_version(&agent(), 1).unwrap(), "the first version is simply recorded");
    assert!(catalog.check_format_version(&agent(), 1).unwrap());
    let known = catalog.known_stamps(&agent()).unwrap();
    assert_eq!(known.len(), 4);
    let quiet = registry.refresh(&agent(), &known).unwrap();
    assert_eq!(
        (quiet.changed.len(), quiet.unchanged),
        (0, 4),
        "nothing is read again while the version holds"
    );

    assert!(
        !catalog.check_format_version(&agent(), 2).unwrap(),
        "a new version reports that stamps were dropped"
    );
    assert_eq!(catalog.known_stamps(&agent()).unwrap(), KnownStamps::new());
    let again = registry.refresh(&agent(), &catalog.known_stamps(&agent()).unwrap()).unwrap();
    assert_eq!(
        (again.changed.len(), again.empty.len(), again.unchanged),
        (3, 1, 0),
        "every session is read again"
    );
    // The sessions come back with the next apply; the keys dropped in between are not removals any more.
    assert_eq!(catalog.pending_removals(100).unwrap().len(), 3);
    catalog.apply(&agent(), &again).unwrap();
    assert_none(&catalog.pending_removals(100).unwrap());
    assert_eq!(catalog.list(&SearchFilter::default(), None, 10).unwrap().0.len(), 3);
    assert!(catalog.check_format_version(&agent(), 2).unwrap());
}

#[test]
fn h20_4_list_pages_with_a_keyset_cursor_while_sessions_are_inserted() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = HistoryCatalog::open(&dir.path().join("history.sqlite3")).unwrap();
    // 450 sessions, three of each sharing their time: the key has to break ties, and the first page of 200 ends
    // inside such a group.
    let originals: Vec<_> =
        (0..450).map(|n| meta("agent", &format!("s{n:03}"), 1_000_000 + i64::from(n / 3) * 10)).collect();
    catalog.apply(&agent(), &diff_of(originals.clone())).unwrap();

    let mut seen: Vec<String> = Vec::new();
    let mut cursor: Option<ListCursor> = None;
    let mut inserted = 0;
    loop {
        let (page, next) = catalog.list(&SearchFilter::default(), cursor.as_ref(), 200).unwrap();
        seen.extend(page.iter().map(|entry| entry.meta.key.native_id.clone()));
        // Between the pages: new sessions arrive, newer than the cursor and older than it.
        if inserted < 2 {
            let fresh: Vec<_> = (0..20)
                .map(|n| {
                    meta(
                        "agent",
                        &format!("new{inserted}-{n:02}"),
                        if n % 2 == 0 { 9_000_000 } else { 1_000_005 + i64::from(n) },
                    )
                })
                .collect();
            catalog.apply(&agent(), &diff_of(fresh)).unwrap();
            inserted += 1;
        }
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let unique: HashSet<&String> = seen.iter().collect();
    assert_eq!(unique.len(), seen.len(), "no session appears twice");
    for original in &originals {
        assert!(unique.contains(&original.key.native_id), "{} is missing", original.key.native_id);
    }
    let original_order: Vec<&String> = seen.iter().filter(|key| key.starts_with('s')).collect();
    assert_eq!(original_order.len(), 450);
    // Within the pages the order is newest first, then by key descending.
    let expected: Vec<String> = {
        let mut sorted = originals.clone();
        sorted.sort_by_key(|meta| std::cmp::Reverse((meta.updated_at_ms, meta.key.to_string())));
        sorted.into_iter().map(|meta| meta.key.native_id).collect()
    };
    assert_eq!(original_order, expected.iter().collect::<Vec<_>>());
    assert!(ListCursor { updated_at_ms: 5, key: "a:b".into() }.to_string().parse::<ListCursor>().is_ok());
}

#[test]
fn h20_filters_of_the_catalog_listing() {
    let setup = setup();
    let list = |filter: SearchFilter| keys(&setup.catalog.list(&filter, None, 100).unwrap().0);
    let by_project =
        |project: &str| list(SearchFilter { project: Some(project.into()), ..SearchFilter::default() });
    assert_eq!(by_project("/home/dev/demo"), [EDGE, BASIC]);
    assert_eq!(by_project("/home/dev/demo/"), [EDGE, BASIC], "a trailing slash does not matter");
    assert_eq!(by_project("/home/dev"), [MINIMAL, EDGE, BASIC], "a directory includes everything below it");
    assert_eq!(by_project("/home/dev/other/proj"), [MINIMAL]);
    assert!(by_project("/home/dev/dem").is_empty(), "a name prefix is not a directory");
    assert_none(&by_project("/nowhere"));
    let by_model = |model: &str| list(SearchFilter { models: vec![model.into()], ..SearchFilter::default() });
    assert_eq!(by_model("claude-opus-4-1"), [BASIC]);
    assert_eq!(by_model("claude-sonnet-4-6"), [EDGE, BASIC]);
    assert!(by_model("claude-opus").is_empty(), "a model name must match whole");
    let between = |from: Option<&str>, to: Option<&str>| {
        list(SearchFilter {
            updated_from_ms: from.map(ms),
            updated_to_ms: to.map(ms),
            ..SearchFilter::default()
        })
    };
    assert_eq!(between(Some("2026-03-02T00:00:00Z"), None), [MINIMAL, EDGE]);
    assert_eq!(between(None, Some("2026-03-01T23:59:59Z")), [BASIC]);
    assert_eq!(
        between(Some("2026-03-01T10:01:04Z"), Some("2026-03-01T10:01:04Z")),
        [BASIC],
        "both ends are inclusive"
    );
    assert_none(&between(Some("2027-01-01T00:00:00Z"), None));
    let by_agent = |agents: &[&str]| {
        list(SearchFilter { agents: agents.iter().map(|a| (*a).into()).collect(), ..SearchFilter::default() })
    };
    assert_eq!(by_agent(&["claude-code", "codex"]).len(), 3);
    assert_none(&by_agent(&["codex"]));
}

#[test]
fn h20_removed_and_emptied_locations_leave_the_catalog_and_the_index_is_told() {
    let setup = setup();
    let (catalog, registry) = (&setup.catalog, &setup.registry);
    setup.index_all();
    assert_none(&catalog.pending_index(10).unwrap());
    let revision = catalog.revision().unwrap();

    std::fs::remove_file(session_file(&setup.projects, MINIMAL)).unwrap();
    std::fs::write(session_file(&setup.projects, BASIC), b"").unwrap(); // truncated: no conversation any more
    let known = catalog.known_stamps(&agent()).unwrap();
    let diff = registry.refresh(&agent(), &known).unwrap();
    assert_eq!((diff.removed.len(), diff.empty.len()), (1, 1));
    catalog.apply(&agent(), &diff).unwrap();
    assert!(catalog.revision().unwrap() > revision);
    assert_eq!(keys(&catalog.list(&SearchFilter::default(), None, 10).unwrap().0), [EDGE]);
    assert_eq!(
        catalog.known_stamps(&agent()).unwrap().len(),
        3,
        "the removed location is forgotten, the empty one kept"
    );

    let mut gone = catalog.pending_removals(10).unwrap();
    gone.sort();
    assert_eq!(gone, [SessionKey::new("claude-code", BASIC), SessionKey::new("claude-code", MINIMAL)]);
    catalog.mark_removed(&gone).unwrap();
    assert_none(&catalog.pending_removals(10).unwrap());
}

#[test]
fn h20_the_link_to_a_dirigent_session_survives_a_rescan_and_get_many_keeps_the_order() {
    let setup = setup();
    setup.index_all();
    // The link is stored by the service; here it is set directly to see that `apply` leaves it alone.
    let connection = rusqlite::Connection::open(setup.catalog_path()).unwrap();
    let key = format!("claude-code:{BASIC}");
    connection
        .execute("UPDATE history_session SET dirigent_session = 'dirigent-1' WHERE key = ?1", [&key])
        .unwrap();
    drop(connection);

    let path = session_file(&setup.projects, BASIC);
    std::fs::write(&path, b"{\"type\":\"user\",\"message\":{\"content\":\"rewritten\"}}\n").unwrap();
    let known = setup.catalog.known_stamps(&agent()).unwrap();
    let diff = setup.registry.refresh(&agent(), &known).unwrap();
    setup.catalog.apply(&agent(), &diff).unwrap();
    assert_eq!(
        keys(&setup.catalog.pending_index(10).unwrap()),
        [BASIC],
        "only the changed session is pending again"
    );

    let wanted = [
        SessionKey::new("claude-code", MINIMAL),
        SessionKey::new("claude-code", BASIC),
        SessionKey::new("nobody", "x"),
    ];
    let found = setup.catalog.get_many(&wanted).unwrap();
    assert_eq!(keys(&found), [MINIMAL, BASIC], "requested order, unknown keys skipped");
    assert_eq!(found[1].dirigent_session.as_deref(), Some("dirigent-1"));
    assert_eq!(found[1].meta.title.as_deref(), Some("rewritten"), "the rest of the row is replaced");
}

#[test]
fn h20_pending_work_follows_the_index_binding_and_stamps() {
    let setup = setup();
    let (catalog, index) = (&setup.catalog, &setup.index);
    assert_eq!(
        catalog.pending_index(10).unwrap().len(),
        3,
        "three sessions wait for the index, newest first"
    );
    assert_eq!(keys(&catalog.pending_index(2).unwrap()), [MINIMAL, EDGE]);
    assert_eq!(setup.index_all(), 3);
    assert_none(&catalog.pending_index(10).unwrap());
    assert!(!catalog.bind_index(index.id()).unwrap(), "same index: nothing to do");

    // A mark for a stamp the catalog has moved on from is ignored: the session stays pending.
    let key = SessionKey::new("claude-code", BASIC);
    let moved = SourceStamp { len: 1, modified_ms: 1 };
    let entry = catalog.get_many(std::slice::from_ref(&key)).unwrap().remove(0);
    assert_ne!(entry.meta.stamp, moved);
    let connection = rusqlite::Connection::open(setup.catalog_path()).unwrap();
    connection
        .execute("UPDATE history_session SET indexed_len = NULL WHERE key = ?1", [key.to_string()])
        .unwrap();
    drop(connection);
    catalog.mark_indexed(&key, moved).unwrap();
    assert_eq!(keys(&catalog.pending_index(10).unwrap()), [BASIC]);
    catalog.mark_indexed(&key, entry.meta.stamp).unwrap();
    assert_none(&catalog.pending_index(10).unwrap());

    // Another index (deleted directory): every session is pending again.
    let other = HistoryIndex::in_memory().unwrap();
    assert!(catalog.bind_index(other.id()).unwrap());
    assert_eq!(catalog.pending_index(10).unwrap().len(), 3);
}

#[test]
fn h20_an_unusable_catalog_file_is_recreated() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/history.sqlite3");
    {
        let catalog = HistoryCatalog::open(&path).unwrap();
        catalog.apply(&agent(), &diff_of(vec![meta("a", "one", 5)])).unwrap();
    }
    // A catalog written by a newer build is replaced by an empty one.
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection.execute("UPDATE history_meta SET value = '99' WHERE key = 'schema_version'", []).unwrap();
    drop(connection);
    let catalog = HistoryCatalog::open(&path).unwrap();
    assert_none(&catalog.list(&SearchFilter::default(), None, 10).unwrap().0);
    catalog.apply(&agent(), &diff_of(vec![meta("a", "two", 6)])).unwrap();
    drop(catalog);
    // So is a file that is no database at all.
    std::fs::write(&path, "this is not a sqlite database, only text\n".repeat(200)).unwrap();
    let catalog = HistoryCatalog::open(&path).unwrap();
    assert_none(&catalog.list(&SearchFilter::default(), None, 10).unwrap().0);
    assert_eq!(catalog.revision().unwrap(), 0);
}

#[test]
fn h20_a_failed_read_keeps_the_last_known_session_and_remembers_the_stamp() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = HistoryCatalog::open(&dir.path().join("history.sqlite3")).unwrap();
    let before = meta("claude-code", "one", 5_000);
    catalog.apply(&agent(), &diff_of(vec![before.clone()])).unwrap();

    let stamp = SourceStamp { len: 77, modified_ms: 9_999 };
    let entry = ScanEntry { location: before.location.clone(), stamp };
    let failed = ScanDiff { failed: vec![(entry, "permission denied".into())], ..ScanDiff::default() };
    catalog.apply(&agent(), &failed).unwrap();
    let listed = catalog.list(&SearchFilter::default(), None, 10).unwrap().0;
    assert_eq!(keys(&listed), ["one"]);
    assert_eq!(listed[0].meta, before, "the last good summary is still shown");
    assert_eq!(
        catalog.known_stamps(&agent()).unwrap()[&before.location],
        stamp,
        "not retried until it changes"
    );
    assert_none(&catalog.pending_removals(10).unwrap());

    // The next successful read replaces the row.
    let mut after = before.clone();
    after.title = Some("recovered".into());
    after.stamp = SourceStamp { len: 80, modified_ms: 10_000 };
    catalog.apply(&agent(), &diff_of(vec![after.clone()])).unwrap();
    assert_eq!(catalog.list(&SearchFilter::default(), None, 10).unwrap().0[0].meta, after);
}
