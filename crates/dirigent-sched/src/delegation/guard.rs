//! The delegation rules (CO3): an agent never delegates to itself or to one of its ancestors, and chains are short.

use dirigent_store::Store;
use dirigent_types::{AgentRef, SessionId};

use crate::error::{DelegationError, OrchError};

/// The longest allowed chain of sessions, counting the child a delegation would create: a delegating session whose
/// chain (itself plus its ancestors) already has this many sessions is refused.
pub const MAX_DEPTH: u32 = 3;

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
/// [`DelegationError::TooDeep`] when the chain already has [`MAX_DEPTH`] sessions (the child would be the fourth).
pub fn check(chain: &[ChainLink], target: &AgentRef) -> Result<(), DelegationError> {
    if chain.iter().skip(1).any(|link| &link.agent == target) {
        return Err(DelegationError::Cycle);
    }
    if chain.len() >= MAX_DEPTH as usize {
        return Err(DelegationError::TooDeep { max: MAX_DEPTH });
    }
    Ok(())
}

/// Reads the chain of `parent` from the store: the session, then its parent through `parent_session_id`, and so on.
/// The walk stops after [`MAX_DEPTH`] sessions (enough to refuse) and at the first repeated or missing session.
///
/// # Errors
///
/// [`OrchError::NotFound`] if `parent` does not exist, [`OrchError::Store`] if the store fails.
pub fn load_chain(store: &Store, parent: &SessionId) -> Result<Vec<ChainLink>, OrchError> {
    let mut chain: Vec<ChainLink> = Vec::new();
    let mut next = Some(parent.clone());
    while let Some(id) = next.take() {
        if chain.len() >= MAX_DEPTH as usize || chain.iter().any(|link| link.session == id) {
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
