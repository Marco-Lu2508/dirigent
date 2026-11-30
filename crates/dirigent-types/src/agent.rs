//! Agents as Dirigent knows them: what is configured and what each one can do.

use serde::{Deserialize, Serialize};

use crate::ids::AgentId;

/// The protocol Dirigent uses to drive an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProtocol {
    /// Agent Client Protocol over stdio.
    Acp,
    /// Prime Agent's daemon protocol.
    Prime,
    /// Hermes Agent: ACP plus Hermes' own interfaces.
    Hermes,
    /// Pi and oh-my-pi JSONL RPC.
    PiRpc,
}

/// A configured agent as shown in the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInfo {
    /// Stable identifier from the configuration.
    pub id: AgentId,
    /// Human-readable name.
    pub name: String,
    /// How Dirigent talks to it.
    pub protocol: AgentProtocol,
    /// Whether the agent's executable was found and passed its preflight check.
    pub available: bool,
    /// Optional one-line description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// State of the agent's long-lived service (Prime daemon, Hermes gateway) for drivers that have one. The
    /// server keeps the latest [`crate::AgentEventKind::Status`] here; `None` for agents without such a service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<AgentRuntimeStatus>,
}

/// What a running agent session supports. Capabilities an agent lacks are reported as `false`, never faked;
/// the UI hides or disables the matching controls. Every flag is `false` when absent from JSON.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)]
#[serde(default)]
pub struct AgentCapabilities {
    /// The agent can reload an earlier session with its history (`session/load` in ACP).
    pub load_session: bool,
    /// Prompts may contain images.
    pub image_prompts: bool,
    /// Prompts may embed file contents as resources.
    pub embedded_context: bool,
    /// A running turn can be cancelled.
    pub cancel: bool,
    /// A model can be picked mid-session: a settable [`crate::ControlKind::Model`] control exists.
    pub set_model: bool,
    /// Messages can be sent into a running turn (`SessionCommand::Steer`).
    pub steer: bool,
    /// The agent can restore an earlier session's context without replaying it (`session/resume` in ACP).
    pub resume_session: bool,
    /// The session keeps running inside the agent's own service across a Dirigent restart and the driver can
    /// attach to it again, so the server must not fail it on restart.
    pub reattach: bool,
    /// The driver compacts the context itself (`SessionCommand::Compact`, optionally with instructions).
    pub compact: bool,
    /// The agent pursues goals with budgets ([`crate::GoalInfo`]).
    pub goals: bool,
    /// The agent can continue on its own within limits ([`crate::AutonomyInfo`]).
    pub autonomy: bool,
    /// The session reports a tree of sub-agents ([`crate::SubagentInfo`]).
    pub subagents: bool,
    /// The session can carry a heartbeat, a scheduled prompt of its own ([`crate::ScheduledJob`]).
    pub heartbeats: bool,
    /// The agent can refine its own instructions ([`crate::RefinementInfo`]).
    pub refinement: bool,
    /// The session can be exported as a file ([`crate::ExportFormat`]).
    pub export: bool,
}

/// State of an agent's long-lived service, as its driver last reported it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRuntimeStatus {
    /// Whether Dirigent is connected to the service right now.
    pub connected: bool,
    /// The service's version, if it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Agent-level features the service offers; the UI shows the matching pages only for these.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<AgentFeature>,
    /// Why the service is not usable, safe to show (for example "Hermes was updated; its gateway must restart").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// An agent-level feature, served through `AgentDriver::agent_request` and the `/api/v1/admin/*` routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFeature {
    /// Every session the agent's service runs, including ones started elsewhere ([`crate::RosterEntry`]).
    Roster,
    /// Scheduled prompts: Prime heartbeats, Hermes cron jobs ([`crate::ScheduledJob`]).
    Schedules,
    /// Sessions the agent saved to disk and can resume ([`crate::SavedSession`]).
    SavedSessions,
    /// Factory runs ([`crate::FactoryOverview`]).
    Factory,
    /// Named configuration profiles ([`crate::AgentProfile`]).
    Profiles,
    /// Skills ([`crate::SkillSummary`]).
    Skills,
    /// Memory entries ([`crate::MemorySnapshot`]).
    Memory,
    /// The provider and model inventory with sign-in state ([`crate::ModelCatalog`]).
    Models,
    /// A feature this build does not know.
    #[serde(other)]
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p0_capabilities_decode_with_every_new_flag_false() {
        let p0 = r#"{"load_session":true,"image_prompts":false,"embedded_context":false,"cancel":true,"set_model":false,"steer":false}"#;
        let caps: AgentCapabilities = serde_json::from_str(p0).unwrap();
        assert_eq!(
            caps,
            AgentCapabilities { load_session: true, cancel: true, ..AgentCapabilities::default() }
        );
    }

    #[test]
    fn p0_agent_info_decodes_without_runtime_and_reencodes_identically() {
        let p0 = r#"{"id":"fake","name":"Fake","protocol":"acp","available":true}"#;
        let info: AgentInfo = serde_json::from_str(p0).unwrap();
        assert_eq!(info.runtime, None);
        assert_eq!(serde_json::to_string(&info).unwrap(), p0);
    }

    #[test]
    fn runtime_status_round_trips_and_tolerates_unknown_features() {
        let status = AgentRuntimeStatus {
            connected: true,
            version: Some("0.10.5".into()),
            features: vec![AgentFeature::Roster, AgentFeature::Schedules],
            message: None,
        };
        let json = serde_json::to_string(&status).unwrap();
        assert_eq!(json, r#"{"connected":true,"version":"0.10.5","features":["roster","schedules"]}"#);
        assert_eq!(serde_json::from_str::<AgentRuntimeStatus>(&json).unwrap(), status);
        let newer: AgentRuntimeStatus =
            serde_json::from_str(r#"{"connected":false,"features":["teleport"]}"#).unwrap();
        assert_eq!(newer.features, vec![AgentFeature::Other]);
    }
}
