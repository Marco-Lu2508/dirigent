//! Typed subset of the native HTTP routes (reference §3.3): skills, the learning graph with its memory nodes, and cron
//! jobs with their runs. Same rules as `types`: unknown fields are ignored and a missing field decodes to its default.

use serde::Deserialize;
use serde_json::Value;

fn yes() -> bool {
    true
}

/// One row of `GET /api/skills`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct SkillRow {
    /// Name that `GET /api/skills/content` accepts.
    pub name: String,
    /// One-line description.
    pub description: String,
    /// Category folder of the skill.
    pub category: Option<String>,
    /// False when the skill is switched off.
    pub enabled: bool,
    /// True when edits by the agent are locked.
    pub locked: bool,
    /// `hub`, `bundled`, `external` or `agent`.
    pub provenance: Option<String>,
}

impl Default for SkillRow {
    fn default() -> Self {
        Self {
            name: String::new(),
            description: String::new(),
            category: None,
            enabled: yes(),
            locked: false,
            provenance: None,
        }
    }
}

/// `GET /api/skills/content`: the text of one `SKILL.md`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SkillContent {
    /// Skill name.
    pub name: String,
    /// The whole `SKILL.md`.
    pub content: String,
    /// Path on the Hermes host.
    pub path: String,
}

/// `GET /api/learning/graph`: learned skills and memory entries as nodes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct LearningGraph {
    /// Skill nodes and memory nodes.
    pub nodes: Vec<GraphNode>,
    /// Links between nodes.
    pub edges: Vec<GraphEdge>,
    /// The memory entries in file order (`MEMORY.md` first, then `USER.md`).
    pub memory: Vec<MemoryCard>,
}

/// One node of the learning graph.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GraphNode {
    /// Node id; memory nodes use `memory:<source>:<index>:<fingerprint>`. Accepted by `learning/node`.
    pub id: String,
    /// Name to show.
    pub label: String,
    /// `skill` or `memory`.
    pub kind: String,
    /// For memory nodes `memory` (`MEMORY.md`) or `profile` (`USER.md`).
    #[serde(rename = "memorySource")]
    pub memory_source: Option<String>,
    /// Category of a skill node.
    pub category: Option<String>,
    /// Time in Unix seconds.
    pub timestamp: Option<i64>,
}

/// A link between two graph nodes.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct GraphEdge {
    /// Id of one end.
    pub source: String,
    /// Id of the other end.
    pub target: String,
}

/// One entry of `MEMORY.md` or `USER.md`; `body` is cut at 1,200 characters, the full text is `MemoryNode::content`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MemoryCard {
    /// `memory` or `profile`.
    pub source: String,
    /// First line, at most 80 characters.
    pub title: String,
    /// Start of the entry.
    pub body: String,
    /// First 12 hex digits of the SHA-256 of the entry: names the entry even after others were removed.
    pub fingerprint: String,
}

/// `GET /api/learning/node`: the current content of one node, for editing.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MemoryNode {
    /// True when the node was found.
    pub ok: bool,
    /// `memory` or `skill`.
    pub kind: String,
    /// The id that was asked for.
    pub id: String,
    /// First line of the content.
    pub label: String,
    /// The full text.
    pub content: String,
}

/// One job of `GET /api/cron/jobs`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(default)]
pub struct CronJob {
    /// Job id.
    pub id: String,
    /// Name to show.
    pub name: String,
    /// What the agent is asked to do.
    pub prompt: String,
    /// Skills loaded for the run.
    pub skills: Vec<String>,
    /// The schedule as Hermes stores it (`kind`, `display`, ...).
    pub schedule: Value,
    /// The schedule in words.
    pub schedule_display: String,
    /// False while the job is paused.
    pub enabled: bool,
    /// `scheduled`, `paused`, `completed`...
    pub state: String,
    /// Where results go: `local`, `origin` or a platform target.
    pub deliver: Option<String>,
    /// Model pinned for the job.
    pub model: Option<String>,
    /// Next run, ISO 8601.
    pub next_run_at: Option<String>,
    /// Last run, ISO 8601.
    pub last_run_at: Option<String>,
    /// Outcome of the last run.
    pub last_status: Option<String>,
    /// Error of the last run.
    pub last_error: Option<String>,
}

impl Default for CronJob {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            prompt: String::new(),
            skills: Vec::new(),
            schedule: Value::Null,
            schedule_display: String::new(),
            enabled: yes(),
            state: String::new(),
            deliver: None,
            model: None,
            next_run_at: None,
            last_run_at: None,
            last_status: None,
            last_error: None,
        }
    }
}

/// `GET /api/cron/jobs/{id}/runs`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CronRunPage {
    /// Runs, newest first.
    pub runs: Vec<CronRun>,
    /// The page size Hermes applied.
    pub limit: u64,
}

/// One execution of a cron job.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct CronRun {
    /// Session id of the run, when it left one.
    pub id: Option<String>,
    /// Title of the run.
    pub title: Option<String>,
    /// Start of the output or the error text.
    pub preview: Option<String>,
    /// Start in Unix seconds.
    pub started_at: Option<f64>,
    /// End in Unix seconds.
    pub ended_at: Option<f64>,
    /// Messages of the run's session.
    pub message_count: Option<u64>,
    /// True while the run is going.
    pub is_active: bool,
}
