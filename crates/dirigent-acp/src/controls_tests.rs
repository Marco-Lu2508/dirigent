//! Unit tests of the controls normalisation, the tolerant legacy parser and `apply_picks`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use agent_client_protocol::v1::schema::{
    SessionConfigBoolean, SessionConfigGroupId, SessionConfigKind, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelect, SessionConfigSelectGroup, SessionConfigSelectOption,
    SessionMode, SessionModeState,
};
use serde_json::{Value, json};

use super::*;

fn select(id: &str, category: Option<SessionConfigOptionCategory>) -> SessionConfigOption {
    let choices = vec![SessionConfigSelectOption::new("a", "A"), SessionConfigSelectOption::new("b", "B")];
    let kind = SessionConfigKind::Select(SessionConfigSelect::new("a", choices));
    let option = SessionConfigOption::new(id.to_owned(), id.to_owned(), kind);
    match category {
        Some(category) => option.category(category),
        None => option,
    }
}

fn kinds(controls: &SessionControls) -> Vec<(String, ControlKind)> {
    controls.options.iter().map(|o| (o.id.clone(), o.kind)).collect()
}

fn modes() -> SessionModeState {
    SessionModeState::new("ask", vec![SessionMode::new("ask", "Ask"), SessionMode::new("code", "Code")])
}

fn legacy() -> LegacyModels {
    parse_legacy_models(&json!({"models": {"currentModelId": "m1", "availableModels": [{"modelId": "m1"}]}}))
        .unwrap()
}

/// Test 1: categories, `Other("speed")`, the id fallback, groups and booleans.
#[test]
fn normalise_maps_every_category_and_fallback() {
    use SessionConfigOptionCategory as C;
    let options = vec![
        select("x1", Some(C::Model)),
        select("x2", Some(C::ThoughtLevel)),
        select("x3", Some(C::Mode)),
        select("x4", Some(C::ModelConfig)),
        select("x5", Some(C::Other("speed".to_owned()))),
        select("x6", Some(C::Other("whatever".to_owned()))),
        select("effort", None),
        select("fast_mode", None),
        select("model", None),
        select("odd", None),
    ];
    let got = kinds(&normalise(None, Some(&options), None));
    let want = [
        ControlKind::Model,
        ControlKind::Reasoning,
        ControlKind::Mode,
        ControlKind::ModelSetting,
        ControlKind::Speed,
        ControlKind::Other,
        ControlKind::Reasoning,
        ControlKind::Speed,
        ControlKind::Model,
        ControlKind::Other,
    ];
    assert_eq!(got.iter().map(|(_, k)| *k).collect::<Vec<_>>(), want);
}

#[test]
fn normalise_keeps_groups_and_toggles() {
    let groups = vec![
        SessionConfigSelectGroup::new(
            SessionConfigGroupId::new("g1"),
            "Fast",
            vec![SessionConfigSelectOption::new("a", "A")],
        ),
        SessionConfigSelectGroup::new(
            SessionConfigGroupId::new("g2"),
            "Slow",
            vec![SessionConfigSelectOption::new("b", "B")],
        ),
    ];
    let grouped = SessionConfigOption::new(
        "model",
        "Model",
        SessionConfigKind::Select(SessionConfigSelect::new("a", groups)),
    );
    let flag = SessionConfigOption::new(
        "stream",
        "Stream",
        SessionConfigKind::Boolean(SessionConfigBoolean::new(true)),
    );
    let controls = normalise(None, Some(&[grouped, flag]), None);
    let model = controls.get("model").unwrap();
    assert_eq!(model.value, ControlValue::Select("a".into()));
    let found: Vec<_> = model.choices.iter().map(|c| (c.value.as_str(), c.group.as_deref())).collect();
    assert_eq!(found, [("a", Some("Fast")), ("b", Some("Slow"))]);
    let stream = controls.get("stream").unwrap();
    assert_eq!(
        (stream.value.clone(), stream.choices.len(), stream.source),
        (ControlValue::Toggle(true), 0, ControlSource::ConfigOption)
    );
}

/// Test 2: a mode option hides the modes, a model option hides the legacy list; otherwise both show.
#[test]
fn normalise_dedupes_modes_and_legacy_models() {
    let modes = modes();
    let legacy = legacy();
    let plain = normalise(Some(&modes), None, Some(&legacy));
    assert_eq!(kinds(&plain), [("mode".into(), ControlKind::Mode), ("model".into(), ControlKind::Model)]);
    assert_eq!(plain.get("mode").unwrap().source, ControlSource::Mode);
    assert_eq!(plain.get("model").unwrap().source, ControlSource::LegacyModel);
    let both = [select("mode", None), select("model", None)];
    let merged = normalise(Some(&modes), Some(&both), Some(&legacy));
    assert_eq!(merged.options.len(), 2);
    assert!(merged.options.iter().all(|o| o.source == ControlSource::ConfigOption));
}

/// Test 3: 200 seeded random JSON values never panic; partial entries are skipped.
#[test]
fn parse_legacy_models_is_tolerant() {
    fn value(next: &mut dyn FnMut() -> u64, depth: u32) -> Value {
        match next() % 8 {
            0 => Value::Null,
            1 => json!(next() % 100),
            2 => json!(format!("s{}", next() % 5)),
            3 if depth < 3 => Value::Array((0..next() % 4).map(|_| value(next, depth + 1)).collect()),
            4 | 5 if depth < 3 => {
                let keys = ["models", "currentModelId", "availableModels", "modelId", "name", "description"];
                Value::Object(
                    (0..next() % 5)
                        .map(|_| (keys[(next() % 6) as usize].to_owned(), value(next, depth + 1)))
                        .collect(),
                )
            }
            _ => json!(true),
        }
    }
    let mut seed: u64 = 0x5eed;
    let mut next = move || {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        seed >> 33
    };
    for _ in 0..200 {
        let raw = value(&mut next, 0);
        if let Some(parsed) = parse_legacy_models(&raw) {
            assert!(!parsed.available.is_empty() && parsed.available.iter().all(|m| !m.id.is_empty()));
        }
    }
    let partial = json!({"currentModelId": "a", "availableModels": [{"name": "no id"}, 5, {"modelId": "a"}, {"modelId": "b", "name": "B"}]});
    let parsed = parse_legacy_models(&partial).unwrap();
    let ids: Vec<_> = parsed.available.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect();
    assert_eq!(ids, [("a", "a"), ("b", "B")]);
    assert!(parse_legacy_models(&json!({"models": {"availableModels": []}})).is_none());
}

/// Test 9: picks of vanished ids and values are dropped; the order is the one of the current options.
#[test]
fn apply_picks_drops_what_vanished() {
    let current = normalise(Some(&modes()), Some(&[select("model", None), select("effort", None)]), None);
    let mut picks = BTreeMap::new();
    picks.insert("effort".to_owned(), ControlValue::Select("b".into()));
    picks.insert("model".to_owned(), ControlValue::Select("b".into()));
    picks.insert("mode".to_owned(), ControlValue::Select("gone".into()));
    picks.insert("vanished".to_owned(), ControlValue::Select("a".into()));
    picks.insert("model2".to_owned(), ControlValue::Toggle(true));
    let applied = apply_picks(&picks, &current);
    assert_eq!(
        applied,
        [
            ("model".to_owned(), ControlValue::Select("b".into())),
            ("effort".to_owned(), ControlValue::Select("b".into()))
        ]
    );
    picks.insert("effort".to_owned(), ControlValue::Toggle(true));
    assert_eq!(apply_picks(&picks, &current).len(), 1);
}
