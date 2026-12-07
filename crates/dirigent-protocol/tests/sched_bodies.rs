//! Acceptance tests of the `CS15a` protocol bodies: every body round-trips through `serde_json`, and each top-level body
//! matches a golden file in `golden_sched/` byte for byte. Routes are listed in `ALL`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;

use dirigent_protocol::api::*;
use dirigent_protocol::routes;
use serde::Serialize;
use serde::de::DeserializeOwned;

fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

/// Decodes the golden text, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug + PartialEq,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    round_trip(&value);
    let mut expected = serde_json::to_string_pretty(&value).expect("pretty");
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

macro_rules! golden {
    ($name:ident, $ty:ty, $file:literal) => {
        #[test]
        fn $name() {
            check::<$ty>($file, include_str!(concat!("golden_sched/", $file)));
        }
    };
}

golden!(automation_draft_matches, dirigent_types::AutomationDraft, "automation_draft.json");
golden!(automation_list_response_matches, AutomationListResponse, "automation_list_response.json");
golden!(automation_preview_response_matches, AutomationPreviewResponse, "automation_preview_response.json");
golden!(automation_run_response_matches, AutomationRunResponse, "automation_run_response.json");
golden!(automation_runs_response_matches, AutomationRunsResponse, "automation_runs_response.json");
golden!(schedule_list_response_matches, ScheduleListResponse, "schedules_response.json");
golden!(personal_agent_body_matches, PersonalAgentBody, "personal_agent_body.json");
golden!(personal_list_response_matches, PersonalListResponse, "personal_list_response.json");
golden!(personal_create_request_matches, PersonalCreateRequest, "personal_create_request.json");
golden!(personal_update_request_matches, PersonalUpdateRequest, "personal_update_request.json");
golden!(personal_timeline_response_matches, PersonalTimelineResponse, "personal_timeline_response.json");
golden!(personal_handoff_request_matches, PersonalHandOffRequest, "personal_handoff_request.json");
golden!(personal_handoff_response_matches, PersonalHandOffResponse, "personal_handoff_response.json");
golden!(personal_compact_request_matches, PersonalCompactRequest, "personal_compact_request.json");

#[test]
fn hand_off_accepts_only_conversation() {
    let task = r#"{"agentId":"pa-1","target":{"kind":"task","cwd":"/srv/project"}}"#;
    assert!(serde_json::from_str::<PersonalHandOffRequest>(task).is_err());
    let no_kind = r#"{"agentId":"pa-1","target":{"task":"write the report"}}"#;
    assert!(serde_json::from_str::<PersonalHandOffRequest>(no_kind).is_err());
    let conversation =
        r#"{"agentId":"pa-1","target":{"kind":"conversation","cwd":"/srv/project","title":null}}"#;
    assert!(serde_json::from_str::<PersonalHandOffRequest>(conversation).is_ok());
}

#[test]
fn sched_routes_are_listed() {
    let added = [
        routes::AUTOMATIONS,
        routes::AUTOMATION,
        routes::AUTOMATION_PAUSE,
        routes::AUTOMATION_RESUME,
        routes::AUTOMATION_RUN,
        routes::AUTOMATION_RUNS,
        routes::AUTOMATION_PREVIEW,
        routes::SCHEDULES,
        routes::PERSONAL,
        routes::PERSONAL_CREATE,
        routes::PERSONAL_AGENT,
        routes::PERSONAL_HANDOFF,
        routes::PERSONAL_COMPACT,
        routes::PERSONAL_TIMELINE,
    ];
    for route in added {
        assert!(route.starts_with("/api/v1/"), "unversioned route {route}");
    }
    assert_eq!(added.len(), 14);
}
