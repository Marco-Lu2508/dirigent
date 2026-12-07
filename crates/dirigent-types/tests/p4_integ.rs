//! PI0 acceptance tests 1 to 5: round trips of the P4 contract types, golden files of the wire form, the token-free
//! shape of `ForgeConfig`, the `ForgeId` rule and the forge settings checks.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Serialises `value`, decodes it again and compares.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).unwrap();
    let back: T = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{text}: {e}"));
    assert_eq!(&back, value, "round trip of {text}");
}

fn forge(id: &str) -> ForgeId {
    ForgeId::parse(id).unwrap()
}

fn bucket(key: &str, cost: Option<i64>) -> UsageBucket {
    UsageBucket {
        key: key.to_owned(),
        label: "Example".to_owned(),
        input: 1200,
        output: 300,
        cache_read: 800,
        cache_write: 100,
        cost_micros: cost,
        sessions: 3,
    }
}

fn forge_config(kind: ForgeKind) -> ForgeConfig {
    ForgeConfig {
        id: forge("gitea-home"),
        kind,
        base_url: "http://127.0.0.1:3000".to_owned(),
        allow_private_hosts: vec!["ci.example.test".to_owned()],
        allow_insecure_loopback: true,
        max_pages: 20,
        has_token: true,
    }
}

// Test 1: every new type round-trips through serde_json.
#[test]
fn every_type_round_trips() {
    for kind in [ForgeKind::GitHub, ForgeKind::GitLab, ForgeKind::Gitea, ForgeKind::Forgejo] {
        round_trip(&kind);
        round_trip(&forge_config(kind));
    }
    round_trip(&ForgeItemKind::Issue);
    round_trip(&ForgeItemKind::Pull);
    round_trip(&ForgeRef {
        forge: forge("gitea-home"),
        owner: "example-org".to_owned(),
        repo: "example-repo".to_owned(),
        kind: ForgeItemKind::Pull,
        number: 7,
    });
    round_trip(&forge("gitea-home"));
    round_trip(&ForgeSettings {
        forges: vec![forge_config(ForgeKind::GitHub)],
        poll_interval_secs: 60,
        pickup: Vec::new(),
    });
    round_trip(&ForgeEvent::Updated { forge: forge("gitea-home") });
    round_trip(&IssueSummary {
        number: 12,
        title: "Example issue".to_owned(),
        state: ItemState::Closed,
        author: "example-user".to_owned(),
        updated_at_ms: 1_767_225_600_000,
        url: "https://forge.example.test/example-org/example-repo/issues/12".to_owned(),
        labels: vec!["bug".to_owned()],
    });
    for state in [ItemState::Open, ItemState::Closed, ItemState::Merged] {
        round_trip(&state);
    }
    round_trip(&PullSummary {
        number: 7,
        title: "Example pull".to_owned(),
        state: ItemState::Merged,
        author: "example-user".to_owned(),
        updated_at_ms: 1_767_225_600_000,
        url: "https://forge.example.test/example-org/example-repo/pulls/7".to_owned(),
        draft: true,
    });
    for state in [
        CheckState::Pending,
        CheckState::Success,
        CheckState::Failure,
        CheckState::Neutral,
        CheckState::Cancelled,
    ] {
        round_trip(&state);
        round_trip(&CheckRun { name: "unit".to_owned(), state, url: None });
    }
    for method in [MergeMethod::Merge, MergeMethod::Squash, MergeMethod::Rebase] {
        round_trip(&method);
    }
    round_trip(&MergeOutcome { merged: false, message: "Merge refused.".to_owned() });
    for group in [UsageGroup::Project, UsageGroup::Agent, UsageGroup::Model, UsageGroup::Session] {
        round_trip(&group);
    }
    round_trip(&bucket("total", Some(4200)));
    round_trip(&UsageSummary {
        from_day: "2026-12-01".to_owned(),
        to_day: "2026-12-06".to_owned(),
        totals: bucket("total", Some(4200)),
        cache_hit_rate_permille: 400,
        price_list_as_of: "2026-12-01".to_owned(),
        unpriced_models: vec!["example-model-x".to_owned()],
        groups: vec![bucket("example-agent", None)],
    });
    round_trip(&HeatmapCell { day: "2026-12-05".to_owned(), tokens: 1500 });
    round_trip(&UsageQuery {
        from_day: "2026-12-01".to_owned(),
        to_day: "2026-12-06".to_owned(),
        group: None,
    });
    round_trip(&UsageEvent::Changed { revision: 3 });
    round_trip(&AskRequest {
        agent: "example-agent".to_owned(),
        prompt: "Hello".to_owned(),
        session: Some("sess-1".to_owned()),
        model: None,
    });
    round_trip(&AskResponse { session: "sess-1".to_owned(), turn: "turn-1".to_owned() });
}

// Test 2: the wire form of each listed type equals its committed golden file, byte for byte.
fn check_golden<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

#[test]
fn golden_files_match_the_wire_form() {
    check_golden::<Vec<ForgeRef>>("forge_ref.json", include_str!("golden_integ/forge_ref.json"));
    check_golden::<Vec<ForgeConfig>>("forge_config.json", include_str!("golden_integ/forge_config.json"));
    check_golden::<Vec<PullSummary>>("pull_summary.json", include_str!("golden_integ/pull_summary.json"));
    check_golden::<Vec<CheckRun>>("check_run.json", include_str!("golden_integ/check_run.json"));
    check_golden::<Vec<MergeOutcome>>("merge_outcome.json", include_str!("golden_integ/merge_outcome.json"));
    check_golden::<UsageSummary>("usage_summary.json", include_str!("golden_integ/usage_summary.json"));
    check_golden::<Vec<HeatmapCell>>("heatmap_cell.json", include_str!("golden_integ/heatmap_cell.json"));
    check_golden::<Vec<AskRequest>>("ask_request.json", include_str!("golden_integ/ask_request.json"));
}

// Test 3: a `ForgeConfig` with every field set has no key named token, secret or password, at any depth.
fn collect_keys(value: &Value, keys: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                keys.push(key.clone());
                collect_keys(child, keys);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_keys(item, keys)),
        _ => {}
    }
}

#[test]
fn forge_config_has_no_secret_keys() {
    let value = serde_json::to_value(forge_config(ForgeKind::GitLab)).unwrap();
    let mut keys = Vec::new();
    collect_keys(&value, &mut keys);
    assert!(keys.contains(&"has_token".to_owned()), "{value}");
    for forbidden in ["token", "secret", "password"] {
        assert!(!keys.iter().any(|key| key == forbidden), "forbidden key {forbidden} in {value}");
    }
}

// Test 4: the forge identifier rule, enforced by deserialisation too.
#[test]
fn forge_id_rule() {
    for bad in ["Bad_ID", "", &"a".repeat(33)] {
        assert!(ForgeId::parse(bad).is_err(), "parse accepted {bad:?}");
        let json = serde_json::to_string(bad).unwrap();
        assert!(serde_json::from_str::<ForgeId>(&json).is_err(), "deserialise accepted {json}");
    }
    for good in ["gitea-home", &"a".repeat(32)] {
        assert!(ForgeId::parse(good).is_ok(), "parse refused {good:?}");
        let json = serde_json::to_string(good).unwrap();
        assert!(serde_json::from_str::<ForgeId>(&json).is_ok(), "deserialise refused {json}");
    }
}

// Test 5: the forge settings default when absent, and the poll interval and page bounds are checked.
#[test]
fn forge_settings_defaults_and_bounds() {
    let settings: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings.forge, ForgeSettings::default());
    assert_eq!(settings.forge.poll_interval_secs, 300);

    let mut forge_settings = ForgeSettings { forges: Vec::new(), poll_interval_secs: 59, pickup: Vec::new() };
    assert!(forge_settings.validate().is_err());
    forge_settings.poll_interval_secs = 60;
    assert!(forge_settings.validate().is_ok());

    let mut config = forge_config(ForgeKind::GitHub);
    config.max_pages = 51;
    forge_settings.forges = vec![config.clone()];
    assert!(forge_settings.validate().is_err());
    config.max_pages = 50;
    forge_settings.forges = vec![config];
    assert!(forge_settings.validate().is_ok());
}
