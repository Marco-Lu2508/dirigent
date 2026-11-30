//! Catalog types (A4 contract sections A to D): the reviewed built-in data parses, and status, state and jobs
//! round-trip.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

const BUILTIN: &str = include_str!("../../../docs/plans/data/p1-catalog-builtin.jsonl");

fn round_trip<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> serde_json::Value {
    let json = serde_json::to_value(value).unwrap();
    let back: T = serde_json::from_value(json.clone()).unwrap_or_else(|e| panic!("{json}: {e}"));
    assert_eq!(&back, value, "{json}");
    json
}

fn specs() -> Vec<AgentSpec> {
    BUILTIN
        .lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).unwrap();
            // Runtime lines (`kind: runtime`) are the installer's data, not agents.
            if value.get("kind").is_some_and(|kind| kind == "runtime") {
                return None;
            }
            Some(serde_json::from_value(value.clone()).unwrap_or_else(|e| panic!("{}: {e}", value["id"])))
        })
        .collect()
}

#[test]
fn every_builtin_agent_parses_and_round_trips() {
    let specs = specs();
    assert_eq!(specs.len(), 22);
    for spec in &specs {
        round_trip(spec);
        assert_eq!(spec.protocol, AgentProtocol::Acp, "{}", spec.id);
        assert_eq!(spec.source, AgentSource::Builtin, "{}", spec.id);
    }
}

fn status() -> AgentStatus {
    AgentStatus {
        agent_id: AgentId::new("fake"),
        availability: Availability::NeedsRuntime,
        auth: AuthState::Unauthenticated,
        origin: Some(LaunchOrigin::Managed),
        installed_version: None,
        pinned_version: Some("1.0.0".into()),
        update: Some(UpdateOffer { version: "1.1.0".into(), reviewed: true, channel: None }),
        methods: vec![],
        checks: vec![CheckItem {
            id: "node".into(),
            status: CheckStatus::Fail,
            message: "needs node >=20".into(),
            fix: Some(Fix::InstallRuntime { runtime: "node".into() }),
        }],
        login: vec![LoginOption {
            id: "env".into(),
            label: "API key".into(),
            kind: LoginKind::Env { name: "FAKE_API_KEY".into() },
            description: None,
            tui: false,
        }],
        checked_at_ms: Some(1),
    }
}

#[test]
fn status_state_and_auth_round_trip() {
    let json = round_trip(&status());
    assert_eq!(json["availability"], "needs_runtime");
    let state = AgentState {
        enabled: true,
        pinned_version: None,
        hold: true,
        source_preference: SourcePreference::System,
        method: Some(InstallMethod::Npm),
        args: Some(vec!["--acp".into()]),
        env: [("LOG".to_owned(), "1".to_owned())].into(),
        secret_names: vec!["FAKE_API_KEY".into()],
    };
    round_trip(&state);
    let older: AgentState = serde_json::from_value(json!({"enabled": false})).unwrap();
    assert!(!older.hold && older.secret_names.is_empty(), "{older:?}");
    let auth = AuthInfo {
        state: AuthState::Unauthenticated,
        methods: vec![AuthMethodView {
            id: "login".into(),
            name: "Log in".into(),
            description: None,
            terminal: true,
        }],
        login: vec![],
        can_logout: false,
    };
    round_trip(&auth);
}

#[test]
fn catalog_events_carry_full_state() {
    let job = JobView {
        job_id: "j1".into(),
        agent_id: AgentId::new("fake"),
        kind: JobKind::Install,
        state: JobState::Running,
        phase: Some(JobPhase::Download),
        bytes_done: 10,
        bytes_total: Some(100),
        message: None,
        error: None,
        started_at_ms: 1,
        finished_at_ms: None,
    };
    assert_eq!(round_trip(&CatalogEvent::Job(job))["data"]["phase"], "download");
    let removed = CatalogEvent::AgentRemoved { agent_id: AgentId::new("fake") };
    assert_eq!(round_trip(&removed), json!({"type": "agent_removed", "data": {"agent_id": "fake"}}));
    let registry =
        RegistryInfo { fetched_at_ms: None, count: 0, offline: true, error: Some("offline".into()) };
    round_trip(&CatalogEvent::Registry(registry));
    let finished = LoginEvent::Finished { login_id: "l1".into(), ok: true, message: "signed in".into() };
    let json = round_trip(&CatalogEvent::Login(finished));
    assert_eq!(json["data"]["type"], "finished");
}
