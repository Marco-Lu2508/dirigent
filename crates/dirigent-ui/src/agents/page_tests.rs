//! Native tests of the agents page view model: load, job progress, actions per card, the reload refetch, the offline
//! banner and the status filter. Fixtures are the checked-in synthetic golden entry, edited in code.

use dirigent_protocol::api::CatalogResponse;
use dirigent_types::{
    AgentId, AuthState, Availability, CatalogEntry, CatalogEvent, InstallMethod, JobKind, JobPhase, JobState,
    JobView, MethodView, RegistryInfo, Trust, UpdateOffer,
};

use super::card::{CardAction, CardVm, Chip, StatusFilter, actions_for};
use super::state::{AgentsAction, AgentsState};

const GOLDEN: &str = include_str!("../../../dirigent-types/tests/golden/catalog_entry.json");

/// A synthetic entry named `name` with the given availability.
fn entry(name: &str, availability: Availability) -> CatalogEntry {
    let mut e: CatalogEntry = serde_json::from_str(GOLDEN).expect("golden catalog entry parses");
    e.info.id = AgentId::new(name);
    e.info.name = name.into();
    e.spec.id = AgentId::new(name);
    e.spec.name = name.into();
    e.status.agent_id = AgentId::new(name);
    e.status.availability = availability;
    e
}

fn registry(count: usize, offline: bool) -> RegistryInfo {
    RegistryInfo { fetched_at_ms: None, count, offline, error: None }
}

fn response(entries: Vec<CatalogEntry>, jobs: Vec<JobView>, offline: bool) -> CatalogResponse {
    let count = entries.len();
    CatalogResponse { entries, registry: registry(count, offline), jobs }
}

fn job(id: &str, agent: &str, state: JobState, done: u64) -> JobView {
    JobView {
        job_id: id.into(),
        agent_id: AgentId::new(agent),
        kind: JobKind::Install,
        state,
        phase: Some(JobPhase::Download),
        bytes_done: done,
        bytes_total: Some(100),
        message: None,
        error: None,
        started_at_ms: 1,
        finished_at_ms: None,
    }
}

fn card_of(e: &CatalogEntry) -> CardVm {
    CardVm::from_entry(e, None)
}

#[test]
fn load_of_22_entries_gives_22_cards_in_name_order_with_chips() {
    let entries: Vec<CatalogEntry> = (0..22)
        .rev()
        .map(|i| {
            let availability = match i % 3 {
                0 => Availability::NeedsInstall,
                1 => Availability::Ready,
                _ => Availability::Broken,
            };
            entry(&format!("agent-{i:02}"), availability)
        })
        .collect();
    let mut state = AgentsState::default();
    state.load(response(entries, vec![], false));
    let cards = state.cards();
    assert_eq!(cards.len(), 22);
    let names: Vec<&str> = cards.iter().map(|c| c.name.as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort_unstable();
    assert_eq!(names, sorted);
    assert_eq!(cards[0].chip, Chip::NeedsInstall);
    assert_eq!(cards[1].chip, Chip::Ready);
    assert_eq!(cards.iter().filter(|c| c.chip == Chip::Ready).count(), 7);
}

#[test]
fn job_events_move_progress_and_a_final_agent_event_refreshes_the_card() {
    let mut state = AgentsState::default();
    state.load(response(vec![entry("fake", Availability::NeedsInstall)], vec![], false));

    state.apply(CatalogEvent::Job(job("j1", "fake", JobState::Running, 10)));
    assert_eq!(state.cards()[0].progress.as_ref().and_then(super::card::Progress::percent), Some(10));

    state.apply(CatalogEvent::Job(job("j1", "fake", JobState::Running, 60)));
    assert_eq!(state.cards()[0].progress.as_ref().and_then(super::card::Progress::percent), Some(60));

    state.apply(CatalogEvent::Job(job("j1", "fake", JobState::Succeeded, 100)));
    assert!(state.cards()[0].progress.is_none(), "a finished job has no progress bar");

    let mut installed = entry("fake", Availability::Ready);
    installed.status.installed_version = Some("1.0".into());
    state.apply(CatalogEvent::Agent(Box::new(installed)));
    let card = &state.cards()[0];
    assert_eq!(card.chip, Chip::Ready);
    assert_eq!(card.installed_version.as_deref(), Some("1.0"));
}

#[test]
fn actions_for_each_card_state() {
    let not_installed = card_of(&entry("a", Availability::NeedsInstall));
    assert_eq!(actions_for(&not_installed), vec![CardAction::Install, CardAction::Check, CardAction::Remove]);

    let mut reviewed = entry("b", Availability::Ready);
    reviewed.status.update = Some(UpdateOffer { version: "2.0".into(), reviewed: true, channel: None });
    assert_eq!(
        actions_for(&card_of(&reviewed)),
        vec![
            CardAction::Update,
            CardAction::Pin,
            CardAction::Uninstall,
            CardAction::Check,
            CardAction::Remove
        ]
    );

    let mut unreviewed = entry("c", Availability::Ready);
    unreviewed.status.update = Some(UpdateOffer { version: "2.0".into(), reviewed: false, channel: None });
    assert_eq!(actions_for(&card_of(&unreviewed))[0], CardAction::UpdateUnreviewed);

    let mut community = entry("d", Availability::NeedsInstall);
    community.spec.trust = Trust::Community;
    community.status.methods = vec![MethodView {
        method: InstallMethod::Npm,
        version: None,
        size_bytes: None,
        checksum: dirigent_types::ChecksumState::None,
        confirm: Some("Runs code you have not reviewed.".into()),
    }];
    let card = card_of(&community);
    assert_eq!(card.confirm.as_deref(), Some("Runs code you have not reviewed."));
    assert_eq!(actions_for(&card)[0], CardAction::Install);

    let mut signed_out = entry("e", Availability::Ready);
    signed_out.status.auth = AuthState::Unauthenticated;
    assert_eq!(actions_for(&card_of(&signed_out)).last(), Some(&CardAction::SignIn));
}

#[test]
fn reload_event_asks_the_page_to_refetch_and_other_events_do_not() {
    let mut state = AgentsState::default();
    assert_eq!(state.apply(CatalogEvent::Reload), Some(AgentsAction::Refetch));
    assert_eq!(state.apply(CatalogEvent::Job(job("j2", "fake", JobState::Queued, 0))), None);
}

#[test]
fn offline_registry_shows_the_banner_and_online_does_not() {
    let mut state = AgentsState::default();
    state.load(response(vec![entry("fake", Availability::Ready)], vec![], true));
    assert!(state.summary().offline);
    state.load(response(vec![entry("fake", Availability::Ready)], vec![], false));
    assert!(!state.summary().offline);
}

#[test]
fn status_filter_keeps_only_matching_cards() {
    let ready = card_of(&entry("r", Availability::Ready));
    let missing = card_of(&entry("m", Availability::NeedsInstall));
    let broken = card_of(&entry("b", Availability::Broken));
    assert!(StatusFilter::All.matches(&broken));
    assert!(StatusFilter::Ready.matches(&ready) && !StatusFilter::Ready.matches(&missing));
    assert!(StatusFilter::NotInstalled.matches(&missing) && !StatusFilter::NotInstalled.matches(&ready));
    assert!(StatusFilter::NeedsAttention.matches(&broken) && !StatusFilter::NeedsAttention.matches(&ready));
}
