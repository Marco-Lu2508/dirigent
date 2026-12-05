//! Acceptance tests 1, 3 and 4 of TERM0 (P2 plan `P2-term-tasks-1.md`): round trips of every new type, the settings
//! compatibility rule, and the settings validation rules for terminals and layouts.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and checks that the result is equal.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

fn cursor() -> CursorState {
    CursorState { row: 1, col: 2, visible: true }
}

fn run() -> CellRun {
    CellRun { col: 0, text: "red".to_owned(), fg: Color::Indexed(1), bg: Color::Rgb(1, 2, 3), flags: 1 }
}

fn row() -> RowDamage {
    RowDamage { row: 0, runs: vec![run()] }
}

fn frame() -> TermFrame {
    TermFrame { seq: 4, rows: vec![row()], cursor: cursor(), alt_screen: false }
}

fn info() -> TerminalInfo {
    TerminalInfo {
        id: TerminalId::new("t1"),
        session: SessionId::new("s1"),
        project: Some(ProjectId::new("p1")),
        title: "sh".to_owned(),
        cwd_rel: String::new(),
        cols: 80,
        rows: 24,
        state: TerminalState::Exited,
        exit_code: Some(3),
        sandbox: false,
        created_at_ms: 1_700_000_000_000,
    }
}

fn log_entry() -> LogEntry {
    LogEntry {
        seq: 7,
        time_ms: 1_700_000_000_123,
        level: LogLevel::Warn,
        target: "dirigent_server::term".to_owned(),
        message: "terminal closed".to_owned(),
        fields: [("id".to_owned(), "t1".to_owned())].into_iter().collect(),
    }
}

/// Test 1: every new type round-trips through `serde_json` with a hand-built value.
#[test]
fn every_new_type_round_trips() {
    round_trip(&TerminalId::new("t1"));
    round_trip(&info());
    round_trip(&TerminalState::Running);
    round_trip(&TerminalState::Closed);
    round_trip(&TermSize { cols: 100, rows: 30 });
    round_trip(&Color::Default);
    round_trip(&Color::Indexed(196));
    round_trip(&Color::Rgb(1, 2, 3));
    round_trip(&cursor());
    round_trip(&run());
    round_trip(&row());
    round_trip(&frame());
    round_trip(&TermSnapshot {
        seq: 4,
        cols: 80,
        rows: 24,
        rows_content: vec![row()],
        cursor: cursor(),
        alt_screen: true,
        history_lines: 12,
    });
    round_trip(&AttachExcerpt {
        terminal: TerminalId::new("t1"),
        bytes: 5,
        truncated: true,
        text: "hello".to_owned(),
    });
    round_trip(&TerminalEvent::Created(info()));
    round_trip(&TerminalEvent::StateChanged(TerminalId::new("t1"), TerminalState::Exited));
    round_trip(&TerminalEvent::Frame(TerminalId::new("t1"), frame()));
    round_trip(&TerminalEvent::Closed(TerminalId::new("t1")));
    round_trip(&TerminalSettings::default());
    round_trip(&LogLevel::Trace);
    round_trip(&log_entry());
    round_trip(&LogEvent::Appended(log_entry()));
    round_trip(&Axis::Vertical);
    round_trip(&PanelId::Logs);
    round_trip(&LayoutState::default());
    round_trip(&GlobalEvent::Terminal(TerminalEvent::Closed(TerminalId::new("t1"))));
    round_trip(&GlobalEvent::Logs(LogEvent::Appended(log_entry())));
}

/// Test 3: a `Settings` document without `terminal` or `layout` keys decodes to the defaults.
#[test]
fn settings_without_terminal_or_layout_take_the_defaults() {
    let mut value = serde_json::to_value(Settings::default()).expect("serialise");
    let object = value.as_object_mut().expect("object");
    object.remove("terminal");
    object.remove("layout");
    let decoded: Settings = serde_json::from_value(value).expect("decode");
    assert_eq!(decoded.terminal, TerminalSettings::default());
    assert_eq!(decoded.layout, LayoutState::default());
}

/// The defaults match the values the plan names.
#[test]
fn default_terminal_and_layout_settings_match_the_plan() {
    let terminal = TerminalSettings::default();
    assert_eq!(terminal.scrollback, 10_000);
    assert_eq!(terminal.idle_minutes, 30);
    assert_eq!(terminal.shell, None);
    let layout = LayoutState::default();
    let LayoutNode::Split { axis, ratio, a, b } = &layout.root else {
        panic!("default layout is not a split: {:?}", layout.root);
    };
    assert_eq!(*axis, Axis::Horizontal);
    assert_eq!(*ratio, 0.25);
    assert_eq!(**a, LayoutNode::Pane { panel: PanelId::Sessions, tabs: Vec::new() });
    assert_eq!(**b, LayoutNode::Pane { panel: PanelId::Terminal, tabs: Vec::new() });
}

/// Test 4: the settings ranges reject the values just outside and accept the boundaries.
#[test]
fn validate_rejects_terminal_and_layout_values_outside_their_ranges() {
    let mut settings = Settings::default();
    settings.terminal.scrollback = 999;
    assert!(settings.validate().is_err(), "scrollback 999");
    settings.terminal.scrollback = 10_001;
    assert!(settings.validate().is_err(), "scrollback 10001");
    settings.terminal.scrollback = 10_000;
    settings.terminal.idle_minutes = 4;
    assert!(settings.validate().is_err(), "idle_minutes 4");
    settings.terminal.idle_minutes = 30;
    settings.layout = LayoutState {
        root: LayoutNode::Split {
            axis: Axis::Vertical,
            ratio: 0.05,
            a: Box::new(LayoutNode::Pane { panel: PanelId::Files, tabs: Vec::new() }),
            b: Box::new(LayoutNode::Pane { panel: PanelId::Diff, tabs: Vec::new() }),
        },
    };
    assert!(settings.validate().is_err(), "layout ratio 0.05");
}

#[test]
fn validate_accepts_terminal_and_layout_boundary_values() {
    let mut settings = Settings::default();
    for scrollback in [1_000, 10_000] {
        settings.terminal.scrollback = scrollback;
        assert!(settings.validate().is_ok(), "scrollback {scrollback}");
    }
    settings.terminal.scrollback = 10_000;
    for idle in [5, 1_440] {
        settings.terminal.idle_minutes = idle;
        assert!(settings.validate().is_ok(), "idle_minutes {idle}");
    }
    settings.terminal.idle_minutes = 30;
    for ratio in [0.1_f32, 0.9] {
        settings.layout = LayoutState {
            root: LayoutNode::Split {
                axis: Axis::Horizontal,
                ratio,
                a: Box::new(LayoutNode::Pane { panel: PanelId::Sessions, tabs: Vec::new() }),
                b: Box::new(LayoutNode::Pane { panel: PanelId::Terminal, tabs: Vec::new() }),
            },
        };
        assert!(settings.validate().is_ok(), "layout ratio {ratio}");
    }
}

#[test]
fn validate_rejects_a_nan_layout_ratio() {
    let layout = LayoutState {
        root: LayoutNode::Split {
            axis: Axis::Horizontal,
            ratio: f32::NAN,
            a: Box::new(LayoutNode::Pane { panel: PanelId::Sessions, tabs: Vec::new() }),
            b: Box::new(LayoutNode::Pane { panel: PanelId::Terminal, tabs: Vec::new() }),
        },
    };
    let settings = Settings { layout, ..Settings::default() };
    assert!(settings.validate().is_err(), "NaN ratio must be refused");
}
