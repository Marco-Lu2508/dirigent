//! CAT-13 acceptance tests: the catalog service, the agent directory, secrets and catalog events. A temporary data
//! directory and a file-backed store; fake scripts for agents; no network, no real agent binaries.
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "catalog_service/support.rs"]
mod support;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dirigent_catalog::{Catalog, InstallError, InstallEvents};
use dirigent_protocol::api::{ErrorCode, UpdateAgentRequest, UpdatesRequest};
use dirigent_server::app::AppState;
use dirigent_server::catalog::events::{JobCoalescer, forward_jobs};
use dirigent_server::catalog::secrets::env_var_name;
use dirigent_server::catalog::{AgentDirectory, CatalogDirectory, CatalogOptions, DirectoryError};
use dirigent_types::{AgentId, AgentSource, CatalogEvent, JobKind, JobPhase, JobState, JobView};
use support::{FakeClock, Rig, catalog_events, command_request, npm_agent_and_counting_registry};

fn id(text: &str) -> AgentId {
    AgentId::new(text)
}

fn update(agent: &str) -> UpdateAgentRequest {
    UpdateAgentRequest {
        agent_id: id(agent),
        name: None,
        enabled: None,
        args: None,
        env: None,
        secrets: None,
        source_preference: None,
        method: None,
    }
}

fn job(job_id: &str, state: JobState, phase: Option<JobPhase>) -> JobView {
    JobView {
        job_id: job_id.to_owned(),
        agent_id: id("fixture"),
        kind: JobKind::Install,
        state,
        phase,
        bytes_done: 0,
        bytes_total: None,
        message: None,
        error: None,
        started_at_ms: 0,
        finished_at_ms: None,
    }
}

// Test 3: 22 built-ins plus the file entries, unique ids; the file entry is read-only.
#[tokio::test]
async fn start_lists_builtins_and_file_entries_with_unique_ids() {
    let rig = Rig::new();
    let file = dirigent_server::agents_config::catalog_spec(&dirigent_server::agents_config::AgentSpec {
        id: "from-file".into(),
        name: "From file".into(),
        command: "/bin/true".into(),
        args: vec![],
        env: vec![],
        description: None,
    });
    let mut options = rig.options();
    options.file_agents = vec![file];
    let service = dirigent_server::catalog::CatalogService::with_options(
        &rig.config,
        rig.store(),
        Arc::clone(&rig.hub),
        options,
    );
    let entries = service.entries();
    assert_eq!(Catalog::builtin().agents().len(), 22);
    assert_eq!(entries.len(), 23);
    let ids: std::collections::HashSet<&str> = entries.iter().map(|e| e.spec.id.as_str()).collect();
    assert_eq!(ids.len(), 23, "ids are unique");
    let from_file = entries.iter().find(|e| e.spec.id.as_str() == "from-file").expect("file entry");
    assert!(!from_file.editable);
    assert_eq!(from_file.spec.source, AgentSource::File);
    assert!(entries.iter().filter(|e| e.spec.source == AgentSource::Builtin).all(|e| !e.editable));
}

// Test 4: a command agent survives a rebuild of the service on the same database, and its add was announced.
#[tokio::test]
async fn added_command_agent_is_listed_again_after_a_rebuild() {
    let rig = Rig::new();
    let program = rig.script("mine-agent");
    let since = rig.hub.server_seq();
    let service = rig.service();
    let added = service.add(&command_request("mine", &program)).expect("add");
    assert!(added.editable);
    assert_eq!(added.spec.source, AgentSource::Command);
    assert!(
        catalog_events(&rig.hub, since)
            .iter()
            .any(|e| matches!(e, CatalogEvent::Agent(entry) if entry.spec.id.as_str() == "mine"))
    );
    drop(service);
    let again = rig.service();
    let entry = again.entry(&id("mine")).expect("still listed");
    assert!(entry.editable);
    assert_eq!(entry.spec.launch.program.as_deref(), program.to_str());
    again.remove(&id("mine")).expect("remove");
    assert!(rig.service().entry(&id("mine")).is_err(), "removal persists");
}

// Test 5: a built-in id or alias, a file id and an id already added are refused as BadRequest.
#[tokio::test]
async fn taken_ids_and_aliases_are_bad_requests() {
    let rig = Rig::new();
    let program = rig.script("x-agent");
    let mut options = rig.options();
    options.file_agents =
        vec![dirigent_server::agents_config::catalog_spec(&dirigent_server::agents_config::AgentSpec {
            id: "from-file".into(),
            name: "From file".into(),
            command: "/bin/true".into(),
            args: vec![],
            env: vec![],
            description: None,
        })];
    let service = dirigent_server::catalog::CatalogService::with_options(
        &rig.config,
        rig.store(),
        Arc::clone(&rig.hub),
        options,
    );
    let builtin =
        Catalog::builtin().agents().iter().find(|a| !a.aliases.is_empty()).expect("a built-in with aliases");
    let mut as_id = builtin.clone();
    as_id.id = builtin.id.clone();
    let mut as_alias = builtin.clone();
    as_alias.id = id(&builtin.aliases[0]);
    as_alias.aliases = vec![];
    let mut as_file = builtin.clone();
    as_file.id = id("from-file");
    as_file.aliases = vec![];
    for spec in [as_id, as_alias, as_file] {
        let name = spec.id.to_string();
        let err = service.add_spec(spec, AgentSource::Command).expect_err(&name);
        assert_eq!(err.0.code, ErrorCode::BadRequest, "{name}");
    }
    let err = service.add(&command_request(builtin.id.as_str(), &program)).expect_err("import level");
    assert_eq!(err.0.code, ErrorCode::BadRequest);
    service.add(&command_request("fresh", &program)).expect("a free id is accepted");
    let twice = service.add(&command_request("fresh", &program)).expect_err("second add");
    assert_eq!(twice.0.code, ErrorCode::BadRequest);
    assert_eq!(service.entries().len(), 24, "nothing was added by the refused requests");
}

// Test 6: `available` comes from the last level-0 status; unknown is NotFound; a disabled agent is unavailable.
#[tokio::test]
async fn directory_reports_availability_from_the_last_check() {
    let rig = Rig::new();
    let service = rig.service();
    let program = rig.script("ready-agent");
    service.add(&command_request("ready", &program)).expect("add ready");
    service.add(&command_request("missing", &rig.bin.join("no-such-program"))).expect("add missing");
    let directory = CatalogDirectory::new(vec![], Arc::clone(&service));
    let available = |dir: &CatalogDirectory, agent: &str| {
        dir.list().into_iter().find(|i| i.id.as_str() == agent).map(|i| i.available)
    };
    assert_eq!(available(&directory, "ready"), Some(false), "unknown before the first check");
    service.spawn_preflight();
    service.preflight_finished().await;
    assert_eq!(available(&directory, "ready"), Some(true));
    assert_eq!(available(&directory, "missing"), Some(false));
    assert_eq!(available(&directory, "codex"), Some(false), "a built-in that is not installed");

    let cwd = rig.dir.path();
    let prepared = directory.prepare(&id("ready"), cwd, None).await.expect("prepare");
    assert_eq!(prepared.start.cwd, cwd);
    assert!(matches!(directory.prepare(&id("nobody"), cwd, None).await, Err(DirectoryError::NotFound(_))));
    assert!(matches!(
        directory.prepare(&id("missing"), cwd, None).await,
        Err(DirectoryError::Unavailable(_))
    ));

    let mut off = update("ready");
    off.enabled = Some(false);
    service.update(off).expect("disable");
    assert_eq!(available(&directory, "ready"), Some(false), "a disabled agent is unavailable");
    assert!(matches!(directory.prepare(&id("ready"), cwd, None).await, Err(DirectoryError::Unavailable(_))));
}

// Test 7a: the coalescer lets four events per second per job through, in order, and always the final one.
#[test]
fn coalescer_admits_four_per_second_per_job_and_the_final_event() {
    let mut coalescer = JobCoalescer::new();
    let mut sent = Vec::new();
    for step in 0..40_u64 {
        let ms = Duration::from_millis(step * 50);
        if coalescer.admit(&job("job-1", JobState::Running, Some(JobPhase::Download)), ms) {
            sent.push(ms);
        }
        if coalescer.admit(&job("job-2", JobState::Running, Some(JobPhase::Verify)), ms) {
            sent.push(ms);
        }
    }
    assert_eq!(sent.len(), 16, "eight per job over two seconds");
    for start in &sent {
        let window = sent.iter().filter(|t| *t >= start && **t < *start + Duration::from_secs(1)).count();
        assert!(window <= 8, "at most four per job in any second, got {window}");
    }
    let close = Duration::from_millis(1_800);
    assert!(coalescer.admit(&job("job-1", JobState::Succeeded, None), close), "the final one is always sent");
    assert!(!coalescer.admit(&job("job-2", JobState::Running, None), close), "job-2 was sent 1 ms ago");
}

// Test 7b: through the forwarder with a fake clock: phases keep their order and the final state arrives.
#[tokio::test]
async fn forwarder_keeps_phases_in_order_and_sends_the_final_state() {
    let rig = Rig::new();
    let clock = Arc::new(FakeClock::default());
    let (tx, rx) = tokio::sync::broadcast::channel(64);
    let since = rig.hub.server_seq();
    let task = tokio::spawn(forward_jobs(rx, Arc::clone(&rig.hub), clock.clone()));
    let steps = [
        (0, JobState::Queued, None),
        (100, JobState::Running, Some(JobPhase::Resolve)),
        (200, JobState::Running, Some(JobPhase::Download)),
        (300, JobState::Running, Some(JobPhase::Verify)),
        (400, JobState::Running, Some(JobPhase::Install)),
        (450, JobState::Succeeded, Some(JobPhase::Install)),
    ];
    for (ms, state, phase) in steps {
        clock.set_ms(ms);
        tx.send(job("job-1", state, phase)).expect("send");
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    drop(tx);
    task.await.expect("forwarder ends when the channel closes");
    let seen: Vec<JobView> = catalog_events(&rig.hub, since)
        .into_iter()
        .filter_map(|e| if let CatalogEvent::Job(view) = e { Some(view) } else { None })
        .collect();
    let phases: Vec<_> = seen.iter().map(|v| (v.state, v.phase)).collect();
    assert_eq!(
        phases,
        vec![
            (JobState::Queued, None),
            (JobState::Running, Some(JobPhase::Verify)),
            (JobState::Succeeded, Some(JobPhase::Install)),
        ],
        "the events at 100 and 200 ms fall inside the 250 ms gap, the one at 400 ms too; the final one is sent"
    );
}

// Test 7c: a receiver that fell behind makes the hub send Reload; a real job's last event is its final state.
#[tokio::test]
async fn lagging_receiver_gets_reload_and_real_jobs_end_with_their_final_state() {
    let rig = Rig::new();
    let (tx, rx) = tokio::sync::broadcast::channel(2);
    for n in 0..10 {
        tx.send(job(&format!("job-{n}"), JobState::Running, None)).expect("send");
    }
    drop(tx);
    let since = rig.hub.server_seq();
    forward_jobs(rx, Arc::clone(&rig.hub), Arc::new(FakeClock::default())).await;
    assert_eq!(catalog_events(&rig.hub, since).first(), Some(&CatalogEvent::Reload));

    let service = rig.service();
    let since = rig.hub.server_seq();
    let handle = service.jobs().submit(id("fixture"), JobKind::Install, |ctx| async move {
        ctx.phase(JobPhase::Resolve);
        ctx.phase(JobPhase::Download);
        Err::<dirigent_catalog::InstalledRecord, _>(InstallError::Busy)
    });
    let _ = handle.wait().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let last = catalog_events(&rig.hub, since)
        .into_iter()
        .filter_map(|e| if let CatalogEvent::Job(view) = e { Some(view) } else { None })
        .next_back()
        .expect("job events");
    assert_eq!(last.state, JobState::Failed, "the final state is never coalesced away");
}

// Test 8: the constructor is fast; the checks run afterwards and are announced.
#[tokio::test]
async fn constructor_returns_fast_and_preflight_finishes_afterwards() {
    let rig = Rig::new();
    let store = rig.store();
    let options = rig.options();
    let started = Instant::now();
    let service = dirigent_server::catalog::CatalogService::with_options(
        &rig.config,
        store,
        Arc::clone(&rig.hub),
        options,
    );
    let took = started.elapsed();
    assert!(took < Duration::from_millis(100), "constructor took {took:?}");
    let entries = service.entries();
    assert_eq!(entries.len(), 22);
    assert!(entries.iter().all(|e| e.status.checked_at_ms.is_none()), "nothing checked yet");
    let since = rig.hub.server_seq();
    service.spawn_preflight();
    service.preflight_finished().await;
    assert!(service.entries().iter().all(|e| e.status.checked_at_ms.is_some()));
    let announced =
        catalog_events(&rig.hub, since).iter().filter(|e| matches!(e, CatalogEvent::Agent(_))).count();
    assert_eq!(announced, 22, "one Agent event per entry whose status changed");
}

// Test 9: a secret value reaches the resolver and the encrypted file only; entries() shows names.
#[tokio::test]
async fn secret_values_never_appear_in_entries() {
    use dirigent_catalog::SecretResolver;
    use std::os::unix::fs::PermissionsExt;
    let rig = Rig::new();
    let service = rig.service();
    let program = rig.script("secret-agent");
    service.add(&command_request("keeper", &program)).expect("add");
    let value = "s3cr3t-value-ZXY-123";
    let mut req = update("keeper");
    req.secrets = Some(BTreeMap::from([("API_KEY".to_owned(), value.to_owned())]));
    let entry = service.update(req).expect("update");
    assert_eq!(entry.state.secret_names, vec!["API_KEY".to_owned()]);
    let json = serde_json::to_string(&service.entries()).expect("json");
    assert!(!json.contains(value), "the value is not in the serialised entries");
    assert!(json.contains("API_KEY"), "the name is");
    assert_eq!(rig.secrets().get(&id("keeper"), "API_KEY").as_deref(), Some(value), "the resolver finds it");
    let stored = std::fs::read(rig.dir.path().join("secrets").join("values.enc")).expect("values file");
    assert!(!String::from_utf8_lossy(&stored).contains(value), "stored encrypted");
    let mode =
        std::fs::metadata(rig.dir.path().join("secrets").join("key")).expect("key").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let mut bad = update("keeper");
    bad.secrets = Some(BTreeMap::from([("not a name".to_owned(), "x".to_owned())]));
    assert_eq!(service.update(bad).expect_err("bad name").0.code, ErrorCode::BadRequest);
    assert_eq!(env_var_name(&id("my-agent"), "api-token"), "DIRIGENT_SECRET_MY_AGENT_API_TOKEN");
    let env = dirigent_server::catalog::secrets::ServerSecrets::with_env(rig.dir.path(), |name| {
        (name == "DIRIGENT_SECRET_KEEPER_API_KEY").then(|| "from-env".to_owned())
    });
    assert_eq!(env.get(&id("keeper"), "API_KEY").as_deref(), Some("from-env"), "the environment wins");
}

// Test 10: `catalog.update_check = never` offers nothing and sends no request; the default does ask.
#[tokio::test]
async fn update_check_never_makes_no_request() {
    use std::sync::atomic::Ordering;
    let rig = Rig::new();
    let (url, hits) = npm_agent_and_counting_registry(&rig).await;
    let mut options: CatalogOptions = rig.options();
    options.npm_registry = Some(url);
    let service = dirigent_server::catalog::CatalogService::with_options(
        &rig.config,
        rig.store(),
        Arc::clone(&rig.hub),
        options,
    );
    assert!(service.entry(&id("npmish")).is_ok());
    let asked = service.updates(UpdatesRequest::default()).await;
    assert_eq!(asked.offers.len(), 0);
    assert!(hits.load(Ordering::SeqCst) >= 1, "the default setting does ask the registry");
    let before = hits.load(Ordering::SeqCst);
    rig.store().set_setting("catalog.update_check", &serde_json::json!("never")).expect("setting");
    let never = service.updates(UpdatesRequest::default()).await;
    assert_eq!(never.offers.len(), 0);
    assert!(!never.offline);
    assert_eq!(hits.load(Ordering::SeqCst), before, "no request with update_check = never");
}

// The session manager lists and starts agents through the directory.
#[tokio::test]
async fn sessions_use_the_directory() {
    let rig = Rig::new();
    let state = AppState::new_with_catalog(rig.config.clone(), open_store(&rig), vec![], rig.options());
    assert_eq!(state.sessions.agents().len(), 22);
    let unknown = state.sessions.create(id("nobody"), None).await.expect_err("unknown agent");
    assert_eq!(unknown.0.code, ErrorCode::NotFound);
    let not_installed = state.sessions.create(id("codex"), None).await.expect_err("not installed");
    assert_eq!(not_installed.0.code, ErrorCode::AgentUnavailable);
}

fn open_store(rig: &Rig) -> dirigent_store::Store {
    dirigent_store::Store::open(&rig.config.database_path()).expect("store")
}
