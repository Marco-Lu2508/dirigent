//! Incremental discovery through the registry (docs/plans/P1-history-tasks.md, task H0, tests 12 to 15).

#![allow(clippy::expect_used, clippy::unwrap_used)]

mod support;

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use dirigent_history::sources::claude::{AGENT_ID, ClaudeCodeSource};
use dirigent_history::{HistoryError, KnownStamps, ScanDiff, SourceEnv, SourceRegistry};
use dirigent_types::AgentId;
use support::{BASIC, EMPTY, MINIMAL, claude_fixtures_copy, session_file};

fn registry_for(projects: &std::path::Path) -> SourceRegistry {
    let mut registry = SourceRegistry::new();
    registry.register(Arc::new(ClaudeCodeSource::with_projects_dir(projects))).unwrap();
    registry
}

fn remember(known: &mut KnownStamps, diff: &ScanDiff) {
    for location in &diff.removed {
        known.remove(location);
    }
    for (location, stamp) in diff.new_stamps() {
        known.insert(location.clone(), stamp);
    }
}

fn agent() -> AgentId {
    AgentId::new(AGENT_ID)
}

#[test]
fn h0_12_refresh_reads_only_what_changed() {
    let (_guard, projects) = claude_fixtures_copy();
    let registry = registry_for(&projects);
    let mut known = KnownStamps::new();

    let first = registry.refresh(&agent(), &known).unwrap();
    assert_eq!(first.changed.len(), 3);
    assert_eq!(first.empty.len(), 1, "the snapshot-only file holds no conversation");
    assert_eq!(first.empty[0].location.path, session_file(&projects, EMPTY));
    assert!(first.removed.is_empty(), "{:?}", first.removed);
    assert!(first.failed.is_empty(), "{:?}", first.failed);
    remember(&mut known, &first);
    assert_eq!(known.len(), 4);

    let second = registry.refresh(&agent(), &known).unwrap();
    assert_eq!((second.changed.len(), second.empty.len(), second.unchanged), (0, 0, 4));

    let basic = session_file(&projects, BASIC);
    let before = first.changed.iter().find(|meta| meta.location.path == basic).unwrap().message_count;
    let mut file = std::fs::OpenOptions::new().append(true).open(&basic).unwrap();
    writeln!(file, r#"{{"type":"user","uuid":"u-9","message":{{"role":"user","content":"one more"}}}}"#)
        .unwrap();
    drop(file);
    let third = registry.refresh(&agent(), &known).unwrap();
    assert_eq!(third.changed.len(), 1);
    assert_eq!(third.changed[0].message_count, before + 1);
    assert_eq!(third.unchanged, 3);
    remember(&mut known, &third);

    std::fs::remove_file(session_file(&projects, MINIMAL)).unwrap();
    let fourth = registry.refresh(&agent(), &known).unwrap();
    assert_eq!(fourth.removed.len(), 1);
    assert_eq!(fourth.removed[0].path, session_file(&projects, MINIMAL));
}

#[test]
fn h0_13_refresh_paths_touches_only_the_named_sessions() {
    let (_guard, projects) = claude_fixtures_copy();
    let registry = registry_for(&projects);
    let mut known = KnownStamps::new();
    let first = registry.refresh(&agent(), &known).unwrap();
    remember(&mut known, &first);

    let basic = session_file(&projects, BASIC);
    std::fs::write(&basic, b"{\"type\":\"user\",\"message\":{\"content\":\"rewritten\"}}\n").unwrap();
    let diff = registry.refresh_paths(&agent(), std::slice::from_ref(&basic), &known).unwrap();
    assert_eq!(diff.changed.len(), 1);
    assert_eq!(diff.unchanged, 0, "no other session was looked at");
    assert_eq!(diff.changed[0].title.as_deref(), Some("rewritten"));
    remember(&mut known, &diff);

    std::fs::remove_file(&basic).unwrap();
    let gone = registry.refresh_paths(&agent(), std::slice::from_ref(&basic), &known).unwrap();
    assert_eq!(gone.removed.len(), 1);

    // A path the source cannot map (a project directory) falls back to a full refresh.
    let full = registry.refresh_paths(&agent(), &[projects.join("-home-dev-demo")], &known).unwrap();
    assert_eq!(full.unchanged + full.changed.len() + full.empty.len(), 3);
}

#[test]
fn h0_14_registry_rejects_duplicates_and_unknown_agents() {
    let (_guard, projects) = claude_fixtures_copy();
    let mut registry = registry_for(&projects);
    let again = registry.register(Arc::new(ClaudeCodeSource::with_projects_dir(&projects)));
    assert!(matches!(again, Err(HistoryError::DuplicateSource(_))));
    let unknown = registry.refresh(&AgentId::new("nobody"), &KnownStamps::new());
    assert!(matches!(unknown, Err(HistoryError::UnknownSource(_))));
    assert_eq!(registry.agent_ids(), vec![agent()]);
    assert_eq!(registry.agents_watching(&session_file(&projects, BASIC)), vec![agent()]);
    let elsewhere = registry.agents_watching(std::path::Path::new("/somewhere/else"));
    assert!(elsewhere.is_empty(), "{elsewhere:?}");
}

#[test]
fn h0_15_builtin_sources_follow_the_environment_and_refresh_in_parallel() {
    let (guard, _projects) = claude_fixtures_copy();
    let env = SourceEnv::new(Some(guard.path().join("no-home"))).with_var("CLAUDE_CONFIG_DIR", guard.path());
    let registry = SourceRegistry::with_builtin_sources(&env);
    assert!(registry.agent_ids().contains(&agent()));
    let results = registry.refresh_all(&HashMap::new(), 4);
    assert_eq!(results.len(), registry.agent_ids().len());
    let (_, claude) = results.into_iter().find(|(id, _)| *id == agent()).unwrap();
    assert_eq!(claude.unwrap().changed.len(), 3);
}
