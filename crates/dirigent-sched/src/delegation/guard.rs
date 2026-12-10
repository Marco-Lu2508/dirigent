//! The delegation rules (CO3): an agent never delegates to itself or to one of its ancestors, and chains are short.

use dirigent_store::Store;
use dirigent_types::{AgentRef, SessionId};

use crate::error::{DelegationError, OrchError};

/// How many sessions a delegation chain may contain, counting the delegating
/// session and the child it would create — in other words, how many delegation
/// *levels* are allowed under the root session. The default 1 allows one level:
/// a session may delegate, but the child it creates may not delegate further.
/// Configurable per server (`ServerConfig::delegation_depth`, clamped to
/// `1..=MAX_DEPTH_LIMIT`); the historic hard-coded cap allowed 3 levels, i.e. a
/// chain of up to 3 delegating sessions.
pub const MAX_DEPTH: u32 = 1;

/// The deepest delegation chain a server may allow (Codeg parity bound).
pub const MAX_DEPTH_LIMIT: u32 = 8;

/// Clamps a configured delegation depth into `1..=MAX_DEPTH_LIMIT`.
#[must_use]
pub fn clamp_depth(depth: u32) -> u32 {
    depth.clamp(1, MAX_DEPTH_LIMIT)
}

/// One session of the chain above a delegation: the session and the agent it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainLink {
    /// The session.
    pub session: SessionId,
    /// The agent and profile it runs.
    pub agent: AgentRef,
}

/// Checks a delegation. `chain` starts with the delegating session and continues with its ancestors.
///
/// # Errors
///
/// [`DelegationError::Cycle`] when `target` is the agent (and profile) of an ancestor of the delegating session (the
/// delegating session itself may start a helper of its own kind; the depth cap bounds that),
/// [`DelegationError::TooDeep`] when `chain` already holds `max_depth` sessions: the child would sit one level
/// deeper than allowed (depth 1 therefore refuses a child that itself wants to delegate).
pub fn check(chain: &[ChainLink], target: &AgentRef, max_depth: u32) -> Result<(), DelegationError> {
    if chain.iter().skip(1).any(|link| &link.agent == target) {
        return Err(DelegationError::Cycle);
    }
    if chain.len() > max_depth as usize {
        return Err(DelegationError::TooDeep { max: max_depth });
    }
    Ok(())
}

/// Reads the chain of `parent` from the store: the session, then its parent through `parent_session_id`, and so on.
/// The walk stops after [`MAX_DEPTH_LIMIT`] sessions or at the first repeated or missing session, so the check
/// always sees the full chain (cycle detection needs the ancestors even at depth 1).
///
/// # Errors
///
/// [`OrchError::NotFound`] if `parent` does not exist, [`OrchError::Store`] if the store fails.
pub fn load_chain(store: &Store, parent: &SessionId, _max_depth: u32) -> Result<Vec<ChainLink>, OrchError> {
    let mut chain: Vec<ChainLink> = Vec::new();
    let mut next = Some(parent.clone());
    while let Some(id) = next.take() {
        if chain.len() >= MAX_DEPTH_LIMIT as usize || chain.iter().any(|link| link.session == id) {
            break;
        }
        let info = store.get_session(&id).map_err(|e| OrchError::Store(e.to_string()))?;
        let Some(info) = info else {
            if chain.is_empty() {
                return Err(OrchError::NotFound);
            }
            break;
        };
        chain.push(ChainLink {
            session: id.clone(),
            agent: AgentRef { agent: info.agent_id, profile: info.profile },
        });
        next = store.session_origin(&id).map_err(|e| OrchError::Store(e.to_string()))?.parent;
    }
    Ok(chain)
}
