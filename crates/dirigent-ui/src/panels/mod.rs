//! Prime panels shown in the session header when the agent advertises the matching capability: sub-agents, goal,
//! heartbeat, refinement and factory. Each panel keeps its logic in pure view-model functions tested natively.

pub mod factory;
pub mod goal;
pub mod heartbeat;
pub mod refinement;
pub mod subagents;

use dirigent_protocol::api::ExtensionRequest;
use dirigent_protocol::routes;
use dirigent_types::{AgentCapabilities, AgentFeature, ExtensionCommand, SessionDetail, SessionId};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::api::{post, post_empty};
use crate::app::Ctx;
use crate::panels::factory::FactoryPanel;
use crate::panels::goal::GoalPanel;
use crate::panels::heartbeat::HeartbeatPanel;
use crate::panels::refinement::RefinementPanel;
use crate::panels::subagents::SubagentsPanel;

/// Which Prime panels and header controls a session shows. A control the agent does not support is hidden, never
/// disabled, so the UI does not promise what the agent cannot do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct PanelSet {
    /// The sub-agent tree.
    pub subagents: bool,
    /// The goal panel.
    pub goal: bool,
    /// The autonomy control.
    pub autonomy: bool,
    /// The heartbeat panel.
    pub heartbeat: bool,
    /// The refinement panel.
    pub refinement: bool,
    /// The factory overview, an agent-level feature rather than a session capability.
    pub factory: bool,
    /// The compact button.
    pub compact: bool,
    /// The export menu.
    pub export: bool,
}

impl PanelSet {
    /// The panels for a session's capabilities and its agent's features.
    #[must_use]
    pub fn from_capabilities(caps: &AgentCapabilities, features: &[AgentFeature]) -> Self {
        Self {
            subagents: caps.subagents,
            goal: caps.goals,
            autonomy: caps.autonomy,
            heartbeat: caps.heartbeats,
            refinement: caps.refinement,
            factory: features.contains(&AgentFeature::Factory),
            compact: caps.compact,
            export: caps.export,
        }
    }

    /// Whether any panel is shown.
    #[must_use]
    pub fn any_panel(self) -> bool {
        self.subagents || self.goal || self.heartbeat || self.refinement || self.factory
    }
}

/// A rejected form entry with a message to show next to the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormError(pub String);

/// Parses an optional whole number. Empty text gives `None` (unlimited); anything else must be digits.
///
/// # Errors
///
/// Returns a [`FormError`] naming `label` when the text is not a non-negative whole number.
pub fn parse_optional_u64(label: &str, text: &str) -> Result<Option<u64>, FormError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    text.parse::<u64>().map(Some).map_err(|_| FormError(format!("{label} must be a whole number")))
}

/// Reads a value out of the open session's detail.
pub fn with_detail<T>(ctx: Ctx, read: impl FnOnce(&SessionDetail) -> T) -> Option<T> {
    ctx.state.with(|s| s.open.as_ref().and_then(|id| s.details.get(id)).map(read))
}

/// The panels the open session shows.
#[must_use]
pub fn open_panel_set(ctx: Ctx) -> PanelSet {
    ctx.state.with(|s| {
        let Some(id) = s.open.as_ref() else {
            return PanelSet::default();
        };
        let features = s
            .sessions
            .iter()
            .find(|info| &info.id == id)
            .and_then(|info| s.agents.iter().find(|agent| agent.id == info.agent_id))
            .and_then(|agent| agent.runtime.as_ref())
            .map_or_else(Vec::new, |runtime| runtime.features.clone());
        s.details.get(id).map_or_else(
            || PanelSet::from_capabilities(&AgentCapabilities::default(), &features),
            |detail| PanelSet::from_capabilities(&detail.capabilities, &features),
        )
    })
}

/// The id of the open session.
#[must_use]
pub fn open_id(ctx: Ctx) -> Option<SessionId> {
    ctx.state.with_untracked(|s| s.open.clone())
}

/// Posts `body` to `route` and shows a failure in the error banner. The result arrives as events.
pub fn fire<B: Serialize>(ctx: Ctx, route: &'static str, body: &B) {
    // One shared request path for every body type: only the JSON conversion is per type.
    match serde_json::to_value(body) {
        Ok(value) => spawn_local(async move {
            let token = ctx.csrf.get_untracked();
            if let Err(err) = post_empty(route, Some(token.as_str()), &value).await {
                ctx.error.set(Some(err.message));
            }
        }),
        Err(err) => ctx.error.set(Some(err.to_string())),
    }
}

/// Posts `body` to `route` and decodes the reply, through the same shared request path as [`fire`]. A failure is
/// shown in the error banner and gives `None`.
pub async fn call<B: Serialize, R: DeserializeOwned>(ctx: Ctx, route: &'static str, body: &B) -> Option<R> {
    let reply = match serde_json::to_value(body) {
        Ok(value) => {
            let token = ctx.csrf.get_untracked();
            post::<serde_json::Value, serde_json::Value>(route, Some(token.as_str()), &value)
                .await
                .map_err(|err| err.message)
        }
        Err(err) => Err(err.to_string()),
    };
    match reply.and_then(|value| serde_json::from_value(value).map_err(|err| err.to_string())) {
        Ok(decoded) => Some(decoded),
        Err(message) => {
            ctx.error.set(Some(message));
            None
        }
    }
}

/// Sends a goal, autonomy, refinement or heartbeat command to the open session.
pub fn send_extension(ctx: Ctx, command: ExtensionCommand) {
    if let Some(session_id) = open_id(ctx) {
        fire(ctx, routes::SESSION_EXTENSION, &ExtensionRequest { session_id, command });
    }
}

/// The Prime panels of the open session, each shown only when its capability is true.
#[component]
pub fn PrimePanels(ctx: Ctx) -> impl IntoView {
    let set = Memo::new(move |_| open_panel_set(ctx));
    view! {
        {move || (set.get().any_panel()).then(|| view! { <div class="prime-panels">
                {move || (set.get().goal).then(|| view! { <GoalPanel ctx=ctx /> }.into_any())}
                {move || (set.get().subagents).then(|| view! { <SubagentsPanel ctx=ctx /> }.into_any())}
                {move || (set.get().heartbeat).then(|| view! { <HeartbeatPanel ctx=ctx /> }.into_any())}
                {move || (set.get().refinement).then(|| view! { <RefinementPanel ctx=ctx /> }.into_any())}
                {move || (set.get().factory).then(|| view! { <FactoryPanel ctx=ctx /> }.into_any())}
            </div> }.into_any())}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panels_are_hidden_when_their_capability_is_false() {
        let none = PanelSet::from_capabilities(&AgentCapabilities::default(), &[]);
        assert_eq!(none, PanelSet::default());
        assert!(!none.any_panel());
        let caps = AgentCapabilities { goals: true, subagents: true, export: true, ..Default::default() };
        let set = PanelSet::from_capabilities(&caps, &[AgentFeature::Roster]);
        assert!(set.goal && set.subagents && set.export);
        assert!(!set.heartbeat && !set.refinement && !set.factory && !set.autonomy && !set.compact);
        let with_factory =
            PanelSet::from_capabilities(&AgentCapabilities::default(), &[AgentFeature::Factory]);
        assert!(with_factory.factory && with_factory.any_panel());
    }

    #[test]
    fn optional_numbers_are_empty_none_or_digits() {
        assert_eq!(parse_optional_u64("Turns", "  "), Ok(None));
        assert_eq!(parse_optional_u64("Turns", " 12 "), Ok(Some(12)));
        assert_eq!(
            parse_optional_u64("Turns", "twelve"),
            Err(FormError("Turns must be a whole number".into()))
        );
        assert!(parse_optional_u64("Turns", "-1").is_err());
        assert!(parse_optional_u64("Turns", "1.5").is_err());
    }
}
