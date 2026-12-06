//! Scenario files: the scripted content the fake plays back.

use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

/// Server capabilities announced in `daemon_hello` unless a scenario overrides them.
/// `factory_activity` is absent on purpose: Prime advertises it only when opted in.
const DEFAULT_CAPABILITIES: &[&str] = &[
    "attach_snapshot",
    "event_sequence",
    "slim_attach",
    "chunked_snapshot",
    "client_owned_sessions",
    "elide_snapshot_images",
    "windowed_snapshot",
    "delete_rlm_subagent",
    "heartbeat_catalog",
    "heartbeat_management",
    "model_catalog",
    "side_question_transcript",
    "transient_bash",
    "kernel_bash_activity",
    "persistent_shells",
    "session_input_admission",
    "prompt_admission_cancellation",
    "owned_prompt_cancellation",
    "queue_message_mutation",
    "authoritative_child_roster",
    "owned_session_recovery_context",
    "rlm_quiescence_barrier",
    "session_input_pause",
    "acp_mcp_servers",
    "abort_and_send_queued",
    "agent_roster",
    "direct_peer_transport",
];

/// Overrides for the `daemon_hello` frame.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct HelloOverrides {
    /// Protocol version in `daemon_hello`. Defaults to 7.
    pub version: Option<u64>,
    /// Server capabilities. Defaults to the Prime 0.10.5 list.
    pub capabilities: Option<Vec<String>>,
}

/// Everything the fake plays back. Loaded from JSON; every field is optional.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Scenario {
    /// Hello overrides.
    pub hello: HelloOverrides,
    /// Per-prompt turn scripts. Prompt `n` plays `turns[n]`; the last script repeats.
    /// Each script is a list of event objects. Every string value may contain `{text}`,
    /// replaced by the prompt message. Empty means the built-in turn.
    pub turns: Vec<Vec<Value>>,
    /// Saved sessions returned by `list_saved_sessions`.
    pub saved_sessions: Vec<Value>,
    /// Sub-agent family. Each entry is an RLM child object with `id` and `parentId`;
    /// they are emitted as `rlm_child_update` on the first turn, in order.
    pub family: Vec<Value>,
    /// Factory runs returned by `factory_activity overview`. Used only when the
    /// `factory_activity` capability is announced.
    pub factory_runs: Vec<Value>,
    /// Providers that `set_model` refuses with `model_provider_unauthenticated`.
    pub unauthenticated_providers: Vec<String>,
    /// Heartbeat jobs present at start, as bare job objects; `heartbeats_list` returns each wrapped as `{job}`.
    pub heartbeats: Vec<Value>,
}

/// The recorded S1 turn (T1 fixture `s1-basics.jsonl`), bundled at compile time.
const S1_BASICS_JSON: &str = include_str!("../scenarios/s1-basics.json");

/// Only the `turns` field of the bundled S1 file. A separate type avoids the
/// `Default`/`serde(default)` recursion that a full `Scenario` would cause.
#[derive(Deserialize)]
struct S1File {
    turns: Vec<Vec<Value>>,
}

impl Default for Scenario {
    /// The default scenario plays the recorded S1 turn and has no other content.
    /// A scenario file without `turns` therefore plays S1 too.
    fn default() -> Self {
        let s1: S1File = match serde_json::from_str(S1_BASICS_JSON) {
            Ok(s1) => s1,
            // The bundled file is checked in and covered by a test; falling back
            // to an empty turn list keeps this function free of panics.
            Err(_) => S1File { turns: Vec::new() },
        };
        Self {
            hello: HelloOverrides::default(),
            turns: s1.turns,
            saved_sessions: Vec::new(),
            family: Vec::new(),
            factory_runs: Vec::new(),
            unauthenticated_providers: Vec::new(),
            heartbeats: Vec::new(),
        }
    }
}

impl Scenario {
    /// Parses a scenario from JSON text.
    ///
    /// # Errors
    ///
    /// Returns the JSON error when the text is not a valid scenario.
    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    /// Reads and parses a scenario file.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the file cannot be read, or `InvalidData` when
    /// it is not a valid scenario.
    pub fn from_file(path: impl AsRef<Path>) -> std::io::Result<Self> {
        let text = std::fs::read_to_string(path)?;
        Self::from_json(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// Capabilities announced in `daemon_hello`.
    pub(crate) fn hello_capabilities(&self) -> Vec<String> {
        match &self.hello.capabilities {
            Some(list) => list.clone(),
            None => DEFAULT_CAPABILITIES.iter().map(ToString::to_string).collect(),
        }
    }

    /// Whether the scenario announces a capability.
    pub(crate) fn has_capability(&self, name: &str) -> bool {
        self.hello_capabilities().iter().any(|c| c == name)
    }
}
