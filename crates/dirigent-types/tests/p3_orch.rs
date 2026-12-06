//! Acceptance tests 1 to 5 and 9 of CO0 (P3 orchestration): golden wire forms of the orchestration types, the budget
//! defaults, the sandbox wire form, the agent origin shape and the task draft defaults.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fmt::Debug;
use std::path::Path;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

macro_rules! golden {
    ($($test:ident: $ty:ty => $file:literal,)*) => {
        /// Every golden file that the tests below cover.
        const GOLDEN: &[&str] = &[$($file),*];

        $(
            #[test]
            fn $test() {
                check::<$ty>($file, include_str!(concat!("golden_orch/", $file)));
            }
        )*
    };
}

golden! {
    task_state: TaskState => "task_state.json",
    task_budget: TaskBudget => "task_budget.json",
    ask_policy: AskPolicy => "ask_policy.json",
    sandbox_policy: SandboxPolicy => "sandbox_policy.json",
    origin_agent: Origin => "origin_agent.json",
    origin_task: Origin => "origin_task.json",
    actor_user: Actor => "actor_user.json",
    agent_ref: AgentRef => "agent_ref.json",
    delegation_progress: DelegationProgress => "delegation_progress.json",
    task_summary: TaskSummary => "task_summary.json",
    task_draft: TaskDraft => "task_draft.json",
    orch_event_delegation_progress: OrchEvent => "orch_event_delegation_progress.json",
    orch_event_task_state: OrchEvent => "orch_event_task_state.json",
    orch_event_question_asked: OrchEvent => "orch_event_question_asked.json",
    orch_event_question_resolved: OrchEvent => "orch_event_question_resolved.json",
    orch_event_halted: OrchEvent => "orch_event_halted.json",
}

/// Every golden file on disk must be listed above, so a new file cannot go untested.
#[test]
fn every_golden_file_is_covered() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden_orch");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| Path::new(name).extension().is_some_and(|ext| ext == "json"))
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = GOLDEN.iter().map(|name| (*name).to_owned()).collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}

/// Test 3: the budget defaults are 1800 seconds, 40 turns and no cost limit.
#[test]
fn task_budget_defaults() {
    let budget = TaskBudget::default();
    assert_eq!(budget.max_runtime_secs, 1800);
    assert_eq!(budget.max_turns, 40);
    assert_eq!(budget.max_cost_micro, None);
}

/// Test 4: only the lowercase wire form of the sandbox policy decodes.
#[test]
fn sandbox_policy_wire_form_is_lowercase_only() {
    let off: SandboxPolicy = serde_json::from_str("\"off\"").unwrap();
    assert_eq!(off, SandboxPolicy::Off);
    assert!(serde_json::from_str::<SandboxPolicy>("\"Off\"").is_err());
}

/// Test 5: an agent origin without a delegation has `kind` set and no `delegation` key, and round-trips.
#[test]
fn origin_agent_omits_absent_delegation() {
    let origin = Origin::Agent { session: SessionId::new("s1"), delegation: None };
    let text = serde_json::to_string(&origin).unwrap();
    assert!(text.contains(r#""kind":"agent""#), "{text}");
    assert!(!text.contains("delegation"), "{text}");
    let back: Origin = serde_json::from_str(&text).unwrap();
    assert_eq!(back, origin);
}

/// Test 9: the default sandbox policy of a task is `required`, and a draft without the field decodes to it.
#[test]
fn task_draft_default_sandbox_is_required() {
    assert_eq!(TaskDraft::default_sandbox(), SandboxPolicy::Required);
    let draft: TaskDraft =
        serde_json::from_str(r#"{"project":"p1","title":"Fix","prompt":"Fix it","base_branch":"main"}"#)
            .unwrap();
    assert_eq!(draft.sandbox, SandboxPolicy::Required);
    assert_eq!(draft.ask, AskPolicy::FailClosed);
    assert_eq!(draft.budget, TaskBudget::default());
}
