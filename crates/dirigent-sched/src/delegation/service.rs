//! The delegation service (CO3): `start`, `stop` and `progress`.
//!
//! Concurrency rules, all enforced here:
//! - The registry is a `std::sync::Mutex` that is never held across an `.await`; every critical section is plain code.
//! - A delegation ends exactly once: whoever removes its entry from the registry (the forwarder on a terminal event or
//!   `stop`) owns the end. The loser sees no entry and does nothing, so there is one terminal state, one audit entry
//!   and one summary even when `stop` races a terminal child event.
//! - Every running delegation has one forwarder task. It ends when the delegation ends, when `stop` cancels it (`stop`
//!   awaits it), or when the service is dropped (its tasks are aborted). `live_forwarders` exposes the count.
//! - No unbounded channel: the child channel is bounded by the spawner (see `spawn`), progress to the sink is lossy,
//!   the summary is never dropped (it waits for the sink).
//! - Time comes from the injected [`Clock`]; the service never sleeps.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use dirigent_drivers::ask::Clock;
use dirigent_store::Store;
use dirigent_store::orch::{AuditAction, NewDelegation};
use dirigent_types::{
    Actor, DelegationId, DelegationProgress, DelegationRequest, Origin, SessionId, SessionState, TaskBudget,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::end::Ended;
use super::forward::{LiveGuard, Tracker, run};
use super::guard;
use super::types::DelegationSink;
use crate::error::{DelegationError, OrchError};
use crate::spawn::{SessionSpawner, SessionSpec, SpawnError, StopReason};

/// Whether the global halt is engaged. CO8 implements it; the tests use a fake.
pub trait HaltCheck: Send + Sync + 'static {
    /// `true` while new delegations must be refused.
    fn is_engaged(&self) -> bool;
}

/// A running delegation in the registry.
pub(super) struct Entry {
    pub parent: SessionId,
    pub child: SessionId,
    pub budget: TaskBudget,
    pub tracker: Tracker,
    pub cancel: Option<oneshot::Sender<()>>,
    pub handle: Option<JoinHandle<()>>,
}

/// What the forwarder tasks share with the service.
pub(super) struct Inner<S: SessionSpawner, C: Clock> {
    pub store: Arc<Store>,
    pub spawner: S,
    pub halt: Arc<dyn HaltCheck>,
    pub sink: Arc<dyn DelegationSink>,
    pub clock: C,
    pub max_depth: u32,
    registry: Mutex<HashMap<DelegationId, Entry>>,
    pub live: Arc<AtomicUsize>,
}

impl<S: SessionSpawner, C: Clock> Inner<S, C> {
    /// Locks the registry. Never call `.await` while the guard is alive.
    pub(super) fn lock(&self) -> MutexGuard<'_, HashMap<DelegationId, Entry>> {
        self.registry.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts, stops and reports delegations: child sessions of a parent agent session.
pub struct DelegationService<S: SessionSpawner, C: Clock> {
    inner: Arc<Inner<S, C>>,
}

impl<S: SessionSpawner, C: Clock> DelegationService<S, C> {
    /// A service over `store`, creating sessions through `spawner` and publishing to `sink`.
    /// `max_depth` bounds delegation chains (clamped to `1..=8`); the historic default was 3, the Codeg-parity
    /// default is 1 (no nested delegation unless the operator raises it).
    pub fn new(
        store: Arc<Store>,
        spawner: S,
        halt: Arc<dyn HaltCheck>,
        sink: Arc<dyn DelegationSink>,
        clock: C,
    ) -> Self {
        Self::with_depth(store, spawner, halt, sink, clock, guard::MAX_DEPTH)
    }

    /// Like [`Self::new`], with an explicit chain depth cap.
    pub fn with_depth(
        store: Arc<Store>,
        spawner: S,
        halt: Arc<dyn HaltCheck>,
        sink: Arc<dyn DelegationSink>,
        clock: C,
        max_depth: u32,
    ) -> Self {
        let inner = Inner {
            store,
            spawner,
            halt,
            sink,
            clock,
            max_depth: guard::clamp_depth(max_depth),
            registry: Mutex::new(HashMap::new()),
            live: Arc::new(AtomicUsize::new(0)),
        };
        Self { inner: Arc::new(inner) }
    }

    /// The chain depth cap this service enforces.
    #[must_use]
    pub fn max_depth(&self) -> u32 {
        self.inner.max_depth
    }

    /// How many forwarder tasks are alive. Zero when every delegation has ended.
    #[must_use]
    pub fn live_forwarders(&self) -> usize {
        self.inner.live.load(Ordering::SeqCst)
    }

    /// The counter behind [`Self::live_forwarders`], for a check that outlives the service.
    #[must_use]
    pub fn live_counter(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.inner.live)
    }

    /// Starts a delegation: refuses it while halted, on a cycle or a chain that is too deep; otherwise records the
    /// row (`running`) with its `delegated` audit entry, requests the child session and starts forwarding its events.
    /// Returns without waiting for the child's first turn.
    ///
    /// # Errors
    ///
    /// `OrchError::Delegation` for the refusals, `OrchError::NotFound` for an unknown parent, `OrchError::Store`, and
    /// the spawner's error (after the row was set to `failed` with an audit entry carrying the error code).
    pub async fn start(&self, req: DelegationRequest) -> Result<DelegationId, OrchError> {
        let inner = &self.inner;
        if inner.halt.is_engaged() {
            return Err(DelegationError::Halted.into());
        }
        let chain = guard::load_chain(&inner.store, &req.parent, inner.max_depth)?;
        guard::check(&chain, &req.target, inner.max_depth)?;
        let id = DelegationId::new(uuid::Uuid::new_v4().to_string());
        let payload = json!({
            "target": req.target.agent.as_str(), "depth": chain.len(), "ask": req.ask, "sandbox": req.sandbox,
        });
        let row = NewDelegation {
            id: id.clone(),
            parent: req.parent.clone(),
            target_agent: req.target.agent.as_str().to_owned(),
            prompt_hash: hash_hex(req.prompt.as_bytes()),
            budget: req.budget,
            ask: req.ask,
            sandbox: req.sandbox,
        };
        let parent_actor = Actor::Session(req.parent.clone());
        inner.store.orch().insert_delegation(&row, parent_actor, &payload).map_err(|e| store_err(&e))?;
        let spec = SessionSpec {
            origin: Origin::Agent { session: req.parent.clone(), delegation: Some(id.clone()) },
            parent: req.parent.clone(),
            target: req.target,
            prompt: req.prompt,
            budget: req.budget,
            ask: req.ask,
            sandbox: req.sandbox,
            cwd: None,
        };
        let child = match inner.spawner.spawn(spec).await {
            Ok(child) => child,
            Err(error) => return Err(self.fail_start(&id, None, &error).await),
        };
        if let Err(error) = inner.store.orch().set_delegation_child(&id, &child) {
            let error = SpawnError::Failed(error.to_string());
            return Err(self.fail_start(&id, Some(&child), &error).await);
        }
        let events = match inner.spawner.subscribe(child.clone()).await {
            Ok(events) => events,
            Err(error) => return Err(self.fail_start(&id, Some(&child), &error).await),
        };
        let (cancel_tx, cancel_rx) = oneshot::channel();
        let now = inner.clock.now_ms();
        let mut registry = inner.lock();
        let live = LiveGuard::new(&inner.live);
        let handle = tokio::spawn(run(Arc::clone(inner), id.clone(), events, cancel_rx, live));
        registry.insert(
            id.clone(),
            Entry {
                parent: req.parent,
                child,
                budget: req.budget,
                tracker: Tracker::new(now),
                cancel: Some(cancel_tx),
                handle: Some(handle),
            },
        );
        drop(registry);
        Ok(id)
    }

    /// Stops a delegation on behalf of `by` with `StopReason::User`. See [`DelegationService::stop_with`].
    ///
    /// # Errors
    ///
    /// As [`DelegationService::stop_with`].
    pub async fn stop(&self, id: &DelegationId, by: Actor) -> Result<(), OrchError> {
        self.stop_with(id, by, StopReason::User).await
    }

    /// Stops a delegation with `reason` (`User` and `Halt` end it as `stopped`, `Budget` as `budget_exceeded`).
    /// The user and the system may stop any delegation; a session only the delegations it started. A delegation
    /// that already ended is left as it is (`Ok`).
    ///
    /// # Errors
    ///
    /// `OrchError::NotFound` for an unknown delegation, `OrchError::Forbidden` for a session that did not create it,
    /// and the spawner's error when the child could not be stopped (the delegation is ended regardless).
    pub async fn stop_with(&self, id: &DelegationId, by: Actor, reason: StopReason) -> Result<(), OrchError> {
        let inner = &self.inner;
        let row =
            inner.store.orch().delegation_row(id).map_err(|e| store_err(&e))?.ok_or(OrchError::NotFound)?;
        if matches!(&by, Actor::Session(session) if *session != row.parent) {
            return Err(OrchError::Forbidden);
        }
        let removed = inner.lock().remove(id);
        let Some(mut entry) = removed else { return Ok(()) };
        if let Some(cancel) = entry.cancel.take() {
            let _ = cancel.send(());
        }
        if let Some(handle) = entry.handle.take() {
            // Join: when `stop` returns the forwarder is gone. A panicked forwarder is not our error here.
            let _ = handle.await;
        }
        inner.conclude(Ended::stopped(id, entry, by, reason)).await.map_err(OrchError::from)
    }

    /// The progress of a delegation: live while it runs. After it ended only the stored child state is known
    /// (`turns` 0, no excerpt); the summary item in the parent holds the final counts.
    ///
    /// # Errors
    ///
    /// `OrchError::NotFound` for an unknown delegation.
    #[allow(clippy::unused_async, clippy::unused_async_trait_impl)] // the published contract is async (P3-orch.md); a later store may await
    pub async fn progress(&self, id: &DelegationId) -> Result<DelegationProgress, OrchError> {
        if let Some(entry) = self.inner.lock().get(id) {
            return Ok(entry.tracker.snapshot());
        }
        let row = self
            .inner
            .store
            .orch()
            .delegation_row(id)
            .map_err(|e| store_err(&e))?
            .ok_or(OrchError::NotFound)?;
        Ok(DelegationProgress {
            status: row.state,
            turns: 0,
            last_message_excerpt: None,
            updated_at_ms: row.ended_at_ms.unwrap_or(row.created_at_ms),
        })
    }

    /// Records that the start failed: stops a child that already exists, ends the row as `failed` with the error code
    /// and returns the error to the caller.
    async fn fail_start(
        &self,
        id: &DelegationId,
        child: Option<&SessionId>,
        error: &SpawnError,
    ) -> OrchError {
        let inner = &self.inner;
        if let Some(child) = child {
            // The service stops the child on behalf of the parent that asked for it.
            if let Err(stop_error) = inner.spawner.stop(child.clone(), StopReason::User).await {
                tracing::warn!(delegation = id.as_str(), error = %stop_error, "stopping the child of a failed start failed");
            }
        }
        let code = error.code();
        let state = SessionState::Failed { reason: code.to_owned() };
        let payload = json!({ "code": code });
        let ended = inner.store.orch().end_delegation(
            id,
            &state,
            Some((Actor::System, AuditAction::Failed, &payload)),
        );
        if let Err(store_error) = ended {
            tracing::warn!(delegation = id.as_str(), error = %store_error, "recording a failed start failed");
        }
        OrchError::from(error.clone())
    }
}

impl<S: SessionSpawner, C: Clock> Drop for DelegationService<S, C> {
    /// Aborts the forwarders: nothing outlives the service. A delegation still running stays `running` in the store;
    /// the restart reconciliation (CO8) interrupts it.
    fn drop(&mut self) {
        let entries: Vec<Entry> = self.inner.lock().drain().map(|(_, entry)| entry).collect();
        for entry in entries {
            if let Some(handle) = entry.handle {
                handle.abort();
            }
        }
    }
}

fn store_err(error: &dirigent_store::StoreError) -> OrchError {
    OrchError::Store(error.to_string())
}

/// Lower-case hex SHA-256 of `bytes`; the store keeps only this hash of a prompt.
fn hash_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}
