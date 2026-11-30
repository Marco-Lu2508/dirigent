//! The built-in catalog: the agent entries and runtimes embedded in the binary from `data/builtin.jsonl`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use dirigent_types::catalog::AgentSpec;
use dirigent_types::ids::AgentId;

use crate::runtime::{RuntimeId, RuntimeSpec};
use crate::validate::SpecError;

/// The embedded built-in data, one JSON object per line.
const EMBEDDED: &str = include_str!("../data/builtin.jsonl");

/// A set of agents and runtimes, with lookups by id, alias and registry id.
#[derive(Debug, Clone, PartialEq)]
pub struct Catalog {
    agents: Vec<AgentSpec>,
    runtimes: Vec<RuntimeSpec>,
}

impl Catalog {
    /// The built-in catalog. The data is fixed at build time, and the tests parse and validate every entry.
    #[must_use]
    #[allow(clippy::expect_used)]
    pub fn builtin() -> &'static Catalog {
        static BUILTIN: OnceLock<Catalog> = OnceLock::new();
        BUILTIN.get_or_init(|| {
            // INVARIANT: EMBEDDED is a fixed build input; tests/catalog_core.rs parses it and validates every entry.
            Self::from_jsonl(EMBEDDED).expect("embedded builtin.jsonl parses")
        })
    }

    /// Builds a catalog from JSON Lines text.
    ///
    /// # Errors
    ///
    /// Returns [`SpecError`] when a line is not valid for its kind or a name is claimed twice.
    pub fn from_jsonl(text: &str) -> Result<Self, SpecError> {
        let (agents, runtimes) = parse_jsonl(text)?;
        Ok(Self { agents, runtimes })
    }

    /// Every agent, in file order.
    #[must_use]
    pub fn agents(&self) -> &[AgentSpec] {
        &self.agents
    }

    /// The agent with this id.
    #[must_use]
    pub fn get(&self, id: &AgentId) -> Option<&AgentSpec> {
        self.agents.iter().find(|agent| &agent.id == id)
    }

    /// The agent that a registry id (or an alias) names. Also matches the entry's own id.
    #[must_use]
    pub fn by_registry_id(&self, name: &str) -> Option<&AgentSpec> {
        self.agents.iter().find(|agent| {
            agent.id.as_str() == name
                || agent.registry_id.as_deref() == Some(name)
                || agent.aliases.iter().any(|alias| alias == name)
        })
    }

    /// The runtime with this id.
    #[must_use]
    pub fn runtime(&self, id: RuntimeId) -> Option<&RuntimeSpec> {
        self.runtimes.iter().find(|runtime| runtime.id == id)
    }
}

/// Parses JSON Lines into agents and runtimes. Lines with `"kind": "runtime"` are runtimes; the rest are agents.
///
/// # Errors
///
/// Returns [`SpecError::Line`] for a line that does not parse, and [`SpecError::Collision`] when two entries
/// claim the same id, alias or registry id.
pub fn parse_jsonl(text: &str) -> Result<(Vec<AgentSpec>, Vec<RuntimeSpec>), SpecError> {
    let mut agents = Vec::new();
    let mut runtimes = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let line_no = index + 1;
        let to_error = |e: serde_json::Error| SpecError::Line { line: line_no, message: e.to_string() };
        let value: serde_json::Value = serde_json::from_str(line).map_err(to_error)?;
        if value.get("kind").and_then(serde_json::Value::as_str) == Some("runtime") {
            runtimes.push(serde_json::from_value(value).map_err(to_error)?);
        } else {
            agents.push(serde_json::from_value(value).map_err(to_error)?);
        }
    }
    check_names(&agents)?;
    Ok((agents, runtimes))
}

/// Refuses a name (id, registry id or alias) that two different entries both claim.
fn check_names(agents: &[AgentSpec]) -> Result<(), SpecError> {
    let mut owner: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, agent) in agents.iter().enumerate() {
        let names = std::iter::once(agent.id.as_str())
            .chain(agent.registry_id.as_deref())
            .chain(agent.aliases.iter().map(String::as_str));
        for name in names {
            if owner.get(name).is_some_and(|&other| other != index) {
                return Err(SpecError::Collision { name: name.to_owned() });
            }
            owner.insert(name, index);
        }
    }
    Ok(())
}
