//! Catalog and roster state folded from `GlobalEvent::Catalog`, `GlobalEvent::Agent` and roster events. Pure logic;
//! the agents page and the roster read it.

use std::collections::HashMap;

use dirigent_protocol::api::CatalogResponse;
use dirigent_types::{
    AgentEvent, AgentEventKind, AgentId, CatalogEntry, CatalogEvent, JobView, LoginEvent, RegistryInfo,
    RosterEntry,
};

use super::card::CardVm;
use super::console::ConsoleState;

/// What the agents page must do after a catalog event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // Returned by `apply`; the page reacts to `reloads` through a memo, so no caller matches it yet.
pub enum AgentsAction {
    /// Refetch `catalog/list`: many entries changed at once.
    Refetch,
}

/// What the agents page shows about the catalog at a glance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogSummary {
    /// Catalog entries.
    pub entries: usize,
    /// Install jobs known.
    pub jobs: usize,
    /// The registry could not be reached; the list is the last snapshot.
    pub offline: bool,
    /// Times the server asked for a full catalog reload.
    pub reloads: u64,
}

/// The catalog, install jobs, roster and admin revisions as the UI has received them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentsState {
    /// Catalog entries, sorted by name.
    pub entries: Vec<CatalogEntry>,
    /// Registry snapshot status, once the server has sent one.
    pub registry: Option<RegistryInfo>,
    /// Install jobs, one per job id, in arrival order.
    pub jobs: Vec<JobView>,
    /// Roster entries per agent, as the agent reported them.
    pub roster: HashMap<AgentId, Vec<RosterEntry>>,
    /// Bumped when an agent's schedules or model inventory change; admin pages refetch when it grows.
    pub admin_revision: HashMap<AgentId, u64>,
    /// Bumped when the server reports that many catalog entries changed; the agents page refetches when it grows.
    pub reloads: u64,
    /// Sign-in console per login id, folded from `CatalogEvent::Login`.
    pub consoles: HashMap<String, ConsoleState>,
}

impl AgentsState {
    /// Folds one catalog event in. Sign-in output is left to the sign-in console (CAT-18).
    pub fn apply_catalog(&mut self, event: &CatalogEvent) {
        match event {
            CatalogEvent::Agent(entry) => {
                self.entries.retain(|known| known.info.id != entry.info.id);
                self.entries.push((**entry).clone());
                self.entries.sort_by(|a, b| a.info.name.cmp(&b.info.name));
            }
            CatalogEvent::AgentRemoved { agent_id } => {
                self.entries.retain(|known| &known.info.id != agent_id);
            }
            CatalogEvent::Job(job) => {
                self.jobs.retain(|known| known.job_id != job.job_id);
                self.jobs.push(job.clone());
            }
            CatalogEvent::Registry(info) => self.registry = Some(info.clone()),
            CatalogEvent::Login(login) => self.apply_login(login),
            CatalogEvent::Reload => self.reloads += 1,
        }
    }

    /// Folds one sign-in event into the console of its login.
    fn apply_login(&mut self, event: &LoginEvent) {
        let login_id = match event {
            LoginEvent::Output { login_id, .. }
            | LoginEvent::Link { login_id, .. }
            | LoginEvent::Finished { login_id, .. } => login_id.clone(),
        };
        self.consoles.entry(login_id).or_default().apply(event);
    }

    /// Folds one agent event in. Runtime status is stored on the agent by the server and reaches the UI with the
    /// bootstrap, so it is not kept here.
    pub fn apply_agent(&mut self, event: &AgentEvent) {
        match &event.kind {
            AgentEventKind::RosterUpdated { changed, removed, resync } => {
                let roster = self.roster.entry(event.agent_id.clone()).or_default();
                if *resync {
                    roster.clear();
                }
                roster.retain(|entry| !removed.contains(&entry.key));
                for entry in changed {
                    roster.retain(|known| known.key != entry.key);
                    roster.push(entry.clone());
                }
            }
            AgentEventKind::SchedulesChanged | AgentEventKind::ModelCatalogChanged => {
                *self.admin_revision.entry(event.agent_id.clone()).or_default() += 1;
            }
            AgentEventKind::Status(_) => {}
        }
    }

    /// Replaces the snapshot with a `catalog/list` response. Entries are kept in name order.
    pub fn load(&mut self, response: CatalogResponse) {
        self.entries = response.entries;
        self.entries.sort_by(|a, b| a.info.name.cmp(&b.info.name));
        self.registry = Some(response.registry);
        self.jobs = response.jobs;
    }

    /// Folds one catalog event in and reports what the page must do next.
    #[allow(dead_code, clippy::needless_pass_by_value)] // Spec signature takes the event by value; the app folds by reference.
    pub fn apply(&mut self, event: CatalogEvent) -> Option<AgentsAction> {
        let refetch = matches!(event, CatalogEvent::Reload);
        self.apply_catalog(&event);
        refetch.then_some(AgentsAction::Refetch)
    }

    /// One card per entry, in name order. Each card carries the agent's latest job, if any.
    #[must_use]
    pub fn cards(&self) -> Vec<CardVm> {
        self.entries
            .iter()
            .map(|entry| {
                let job = self.jobs.iter().rev().find(|job| job.agent_id == entry.info.id);
                CardVm::from_entry(entry, job)
            })
            .collect()
    }

    /// The counts and flags the agents page shows.
    #[must_use]
    pub fn summary(&self) -> CatalogSummary {
        CatalogSummary {
            entries: self.entries.len(),
            jobs: self.jobs.len(),
            offline: self.registry.as_ref().is_some_and(|registry| registry.offline),
            reloads: self.reloads,
        }
    }

    /// Roster entries over all agents, including nested ones.
    #[must_use]
    pub fn roster_len(&self) -> usize {
        self.roster.values().map(Vec::len).sum()
    }
}

#[cfg(test)]
mod tests {
    use dirigent_protocol::api::BootstrapResponse;
    use dirigent_protocol::ws::ServerMessage;
    use dirigent_types::{
        AgentEvent, AgentEventKind, AgentId, CatalogEvent, GlobalEvent, RegistryInfo, RosterEntry,
        RosterStatus,
    };

    use crate::state::{Action, AppState};

    fn bootstrapped() -> AppState {
        let mut state = AppState::default();
        state.load_bootstrap(&BootstrapResponse {
            server_version: "0.0.1".into(),
            protocol_version: 1,
            csrf_token: "t".into(),
            agents: vec![],
            sessions: vec![],
            event_seq: 1,
            projects: vec![],
            settings: dirigent_types::Settings::default(),
            runs: vec![],
        });
        state
    }

    fn global(seq: u64, event: GlobalEvent) -> ServerMessage {
        ServerMessage::Global { seq, event }
    }

    fn roster_entry(key: &str) -> RosterEntry {
        RosterEntry {
            key: key.into(),
            name: "worker".into(),
            status: RosterStatus::Idle,
            activity: String::new(),
            cwd: None,
            parent_key: None,
            depth: 0,
            model: None,
            last_activity_at_ms: None,
            handle: None,
            resume_path: None,
            session: None,
        }
    }

    #[test]
    fn registry_event_reaches_the_catalog_summary() {
        let mut state = bootstrapped();
        let info = RegistryInfo { fetched_at_ms: None, count: 0, offline: true, error: Some("down".into()) };
        let action = state.on_server_message(global(2, GlobalEvent::Catalog(CatalogEvent::Registry(info))));
        assert_eq!(action, Action::None);
        assert!(state.catalog.summary().offline);
    }

    #[test]
    fn reload_event_bumps_the_reload_counter() {
        let mut state = bootstrapped();
        state.on_server_message(global(2, GlobalEvent::Catalog(CatalogEvent::Reload)));
        state.on_server_message(global(3, GlobalEvent::Catalog(CatalogEvent::Reload)));
        assert_eq!(state.catalog.summary().reloads, 2);
    }

    #[test]
    fn roster_update_reaches_the_roster_and_resync_replaces_it() {
        let mut state = bootstrapped();
        let agent = AgentId::new("hermes");
        let update = |changed: Vec<RosterEntry>, resync: bool| {
            global(
                2,
                GlobalEvent::Agent(AgentEvent {
                    agent_id: agent.clone(),
                    kind: AgentEventKind::RosterUpdated { changed, removed: vec![], resync },
                }),
            )
        };
        state.on_server_message(update(vec![roster_entry("a"), roster_entry("b")], false));
        assert_eq!(state.catalog.roster_len(), 2);
        // A resync replaces the whole roster rather than merging into it.
        state.on_server_message(ServerMessage::Global {
            seq: 3,
            event: GlobalEvent::Agent(AgentEvent {
                agent_id: agent.clone(),
                kind: AgentEventKind::RosterUpdated {
                    changed: vec![roster_entry("c")],
                    removed: vec![],
                    resync: true,
                },
            }),
        });
        assert_eq!(state.catalog.roster_len(), 1);
        assert_eq!(state.catalog.roster[&agent][0].key, "c");
    }

    #[test]
    fn schedules_change_bumps_the_admin_revision() {
        let mut state = bootstrapped();
        let agent = AgentId::new("hermes");
        let event = AgentEvent { agent_id: agent.clone(), kind: AgentEventKind::SchedulesChanged };
        state.on_server_message(global(2, GlobalEvent::Agent(event)));
        assert_eq!(state.catalog.admin_revision.get(&agent), Some(&1));
    }

    #[test]
    fn out_of_order_global_event_asks_for_a_resync() {
        let mut state = bootstrapped();
        let action = state.on_server_message(global(5, GlobalEvent::Catalog(CatalogEvent::Reload)));
        assert_eq!(action, Action::Resync);
        assert_eq!(state.catalog.summary().reloads, 0);
    }
}
