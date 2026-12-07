//! Script run tabs (TERMW2): the pure parts of the read-only tab kind, opening a run's terminal and closing it.

use dirigent_types::{
    ProjectId, ScriptId, ScriptRun, ScriptRunId, ScriptRunStatus, TerminalEvent, TerminalId,
};

use super::script::run_terminal;
use super::state::TerminalsState;
use super::stream::{Phase, StreamEvent};
use super::tabs::{ClosePlan, TabKind, Tabs, close_plan};

fn id(name: &str) -> TerminalId {
    TerminalId::new(name)
}

fn run(terminal: Option<&str>) -> ScriptRun {
    ScriptRun {
        id: ScriptRunId::new("r1"),
        project_id: ProjectId::new("p1"),
        script_id: ScriptId::new("s1"),
        name: "<b>build</b>".to_owned(),
        status: ScriptRunStatus::Running,
        started_at_ms: 1,
        ended_at_ms: None,
        exit_code: None,
        output_len: 0,
        terminal_id: terminal.map(TerminalId::new),
    }
}

#[test]
fn only_a_shell_tab_is_writable() {
    assert!(TabKind::Shell.writable());
    assert!(!TabKind::Script.writable());
    assert_eq!(TabKind::default(), TabKind::Shell);
}

#[test]
fn script_tab_is_titled_with_the_script_name_and_read_only() {
    let mut tabs = Tabs::default();
    tabs.add(id("sh"), "shell".to_owned());
    assert!(tabs.active_writable(), "a shell tab takes input");
    tabs.add_script(id("run"), "build".to_owned());
    assert_eq!(tabs.active, Some(id("run")));
    assert_eq!(tabs.items[1].title, "build");
    assert_eq!(tabs.kind_of(&id("run")), Some(TabKind::Script));
    assert_eq!(tabs.kind_of(&id("sh")), Some(TabKind::Shell));
    assert!(!tabs.active_writable(), "no input listeners for a script tab");
    assert!(tabs.activate(&id("sh")));
    assert!(tabs.active_writable());
}

#[test]
fn no_active_tab_is_not_writable() {
    assert!(!Tabs::default().active_writable());
    assert_eq!(Tabs::default().kind_of(&id("x")), None);
}

#[test]
fn adding_an_existing_tab_keeps_its_kind() {
    let mut tabs = Tabs::default();
    tabs.add(id("t"), "shell".to_owned());
    tabs.add_script(id("t"), "build".to_owned());
    assert_eq!(tabs.items.len(), 1);
    assert_eq!(
        tabs.kind_of(&id("t")),
        Some(TabKind::Shell),
        "a shell tab never becomes read-only by accident"
    );
}

#[test]
fn closing_a_script_tab_never_asks_the_server() {
    assert_eq!(close_plan(Some(TabKind::Script)), ClosePlan::TabOnly);
    assert_eq!(close_plan(Some(TabKind::Shell)), ClosePlan::Server);
    assert_eq!(close_plan(None), ClosePlan::Server);
}

#[test]
fn opening_a_run_adds_a_script_tab_and_asks_for_the_stream_once() {
    let mut state = TerminalsState::default();
    assert!(state.open_script(id("t1"), "build".to_owned()), "the first open starts the stream");
    assert_eq!(state.tabs.kind_of(&id("t1")), Some(TabKind::Script));
    assert_eq!(state.tabs.active, Some(id("t1")));
    assert!(state.entries.contains_key(&id("t1")));

    // The glue starts the stream; a second open only switches to the tab.
    let entry = state.entries.get_mut(&id("t1")).unwrap();
    entry.stream.apply(StreamEvent::Start);
    assert_eq!(entry.stream.phase, Phase::Connecting);
    state.tabs.add(id("other"), "shell".to_owned());
    assert!(!state.open_script(id("t1"), "build".to_owned()));
    assert_eq!(state.tabs.items.len(), 2);
    assert_eq!(state.tabs.active, Some(id("t1")));
}

#[test]
fn a_run_without_a_terminal_has_nothing_to_open() {
    assert_eq!(run_terminal(&run(None)), None);
    assert_eq!(run_terminal(&run(Some("t9"))), Some(&id("t9")));
}

#[test]
fn the_server_closing_the_terminal_drops_the_script_tab() {
    let mut state = TerminalsState::default();
    state.open_script(id("t1"), "build".to_owned());
    state.apply_event(&TerminalEvent::Closed(id("t1")));
    assert_eq!(state.tabs.items.len(), 0);
    assert!(!state.entries.contains_key(&id("t1")));
}
