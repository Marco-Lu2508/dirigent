//! Native tests of the controls view model and pending picks.

use dirigent_types::{
    ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue, SessionControls, SessionState,
};

use super::pending::PendingPicks;
use super::vm::{ControlsVm, SEARCH_THRESHOLD, Widget, filter_choices};

fn choice(value: &str, name: &str, group: Option<&str>) -> ControlChoice {
    ControlChoice {
        value: value.to_owned(),
        name: name.to_owned(),
        description: None,
        group: group.map(str::to_owned),
    }
}

fn select(id: &str, kind: ControlKind, value: &str, choices: Vec<ControlChoice>) -> ControlOption {
    ControlOption {
        id: id.to_owned(),
        name: id.to_owned(),
        description: None,
        kind,
        source: ControlSource::ConfigOption,
        value: ControlValue::Select(value.to_owned()),
        choices,
    }
}

fn toggle(id: &str, kind: ControlKind, on: bool) -> ControlOption {
    ControlOption {
        id: id.to_owned(),
        name: id.to_owned(),
        description: None,
        kind,
        source: ControlSource::Native,
        value: ControlValue::Toggle(on),
        choices: Vec::new(),
    }
}

fn controls(options: Vec<ControlOption>) -> SessionControls {
    SessionControls { options }
}

fn ids(vm: &ControlsVm) -> Vec<&str> {
    vm.items.iter().map(|item| item.id.as_str()).collect()
}

fn names(rows: &[super::vm::ChoiceVm]) -> Vec<&str> {
    rows.iter().map(|row| row.name.as_str()).collect()
}

#[test]
fn ordering_places_model_reasoning_mode_speed_then_others_and_hides_nothing_absent() {
    let c = controls(vec![
        toggle("other", ControlKind::Other, true),
        select("speed", ControlKind::Speed, "fast", vec![choice("fast", "Fast", None)]),
        select("mode", ControlKind::Mode, "plan", vec![choice("plan", "Plan", None)]),
        select("reason", ControlKind::Reasoning, "high", vec![choice("high", "High", None)]),
        select("model", ControlKind::Model, "deep-1", vec![choice("deep-1", "Deep", None)]),
    ]);
    let vm = ControlsVm::from(&c, &PendingPicks::default(), &SessionState::Idle);
    assert_eq!(ids(&vm), vec!["model", "reason", "mode", "speed", "other"]);
    assert_eq!(vm.items[3].name, "Fast");
    assert!(vm.items[..4].iter().all(|item| item.in_toolbar));
    assert!(!vm.items[4].in_toolbar, "Other goes under More");
}

#[test]
fn empty_controls_give_an_empty_toolbar() {
    let vm = ControlsVm::from(&SessionControls::default(), &PendingPicks::default(), &SessionState::Idle);
    assert_eq!(vm.items.len(), 0);
}

#[test]
fn filter_is_case_insensitive_over_name_description_and_group_and_keeps_headers() {
    let mut desc = choice("m3", "Plain", Some("Anthropic"));
    desc.description = Some("Fastest RESPONSES".to_owned());
    let choices = vec![
        choice("a", "Claude Opus", Some("Anthropic")),
        choice("b", "GPT-5", Some("OpenAI")),
        desc,
        choice("c", "Gemini", Some("Google")),
    ];
    assert_eq!(names(&filter_choices(&choices, "OPUS")), vec!["Anthropic", "Claude Opus"]);
    assert_eq!(names(&filter_choices(&choices, "responses")), vec!["Anthropic", "Plain"]);
    assert_eq!(names(&filter_choices(&choices, "google")), vec!["Google", "Gemini"]);
    assert_eq!(filter_choices(&choices, "zzz").len(), 0);
    // Four choices in four group runs (Anthropic, OpenAI, Anthropic, Google): four headings plus four choices.
    assert_eq!(filter_choices(&choices, "").len(), 8, "empty query keeps all choices and headings");
}

#[test]
fn large_selects_are_searchable_and_switches_are_switches() {
    let many: Vec<ControlChoice> =
        (0..=SEARCH_THRESHOLD).map(|n| choice(&n.to_string(), &n.to_string(), None)).collect();
    let c = controls(vec![
        select("big", ControlKind::Model, "0", many),
        toggle("fast", ControlKind::Speed, true),
    ]);
    let vm = ControlsVm::from(&c, &PendingPicks::default(), &SessionState::Idle);
    assert!(matches!(&vm.items[0].widget, Widget::Select { searchable: true, .. }));
    assert!(matches!(&vm.items[1].widget, Widget::Switch { on: true }));
}

#[test]
fn pick_shows_pending_until_a_confirming_snapshot_clears_it() {
    let c = controls(vec![select(
        "model",
        ControlKind::Model,
        "a",
        vec![choice("a", "A", None), choice("b", "B", None)],
    )]);
    let mut pending = PendingPicks::default();
    pending.pick("model", ControlValue::Select("b".to_owned()));
    let vm = ControlsVm::from(&c, &pending, &SessionState::Idle);
    assert!(vm.items[0].pending);
    assert!(matches!(&vm.items[0].widget, Widget::Select { value, .. } if value == "b"));

    let confirming = controls(vec![select("model", ControlKind::Model, "b", vec![choice("b", "B", None)])]);
    pending.confirm(&confirming);
    assert!(pending.get("model").is_none(), "confirming snapshot clears the pick");
}

#[test]
fn contradicting_snapshot_wins_over_the_pick() {
    let mut pending = PendingPicks::default();
    pending.pick("model", ControlValue::Select("b".to_owned()));
    let agent = controls(vec![select("model", ControlKind::Model, "a", vec![choice("a", "A", None)])]);
    pending.confirm(&agent);
    let vm = ControlsVm::from(&agent, &pending, &SessionState::Idle);
    assert!(!vm.items[0].pending);
    assert!(matches!(&vm.items[0].widget, Widget::Select { value, .. } if value == "a"));
}

#[test]
fn timeout_reverts_only_the_pick_that_started_it() {
    let mut pending = PendingPicks::default();
    let first = pending.pick("model", ControlValue::Select("b".to_owned()));
    let second = pending.pick("model", ControlValue::Select("c".to_owned()));
    assert!(!pending.expire("model", first), "an older timer does nothing");
    assert!(pending.expire("model", second));
    assert!(pending.get("model").is_none());
}

#[test]
fn read_only_while_starting_failed_or_closed() {
    let c = controls(vec![select("model", ControlKind::Model, "a", vec![choice("a", "A", None)])]);
    for state in
        [SessionState::Starting, SessionState::Closed, SessionState::Failed { reason: "boom".to_owned() }]
    {
        let vm = ControlsVm::from(&c, &PendingPicks::default(), &state);
        assert!(!vm.items[0].interactive);
    }
    let vm = ControlsVm::from(&c, &PendingPicks::default(), &SessionState::Running);
    assert!(vm.items[0].interactive, "a running session still accepts picks");
}

#[test]
fn toggle_pick_is_a_toggle_value() {
    let mut pending = PendingPicks::default();
    pending.pick("fast", ControlValue::Toggle(true));
    assert_eq!(pending.get("fast").map(|p| p.value.clone()), Some(ControlValue::Toggle(true)));
}
