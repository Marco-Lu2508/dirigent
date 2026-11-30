//! Synthetic bodies of the typed gateway answers, written by hand after the shapes in the gateway contract. Every
//! body carries fields the client does not know, as a newer Hermes would send them. No real user data.

pub const RUNTIME_DESCRIBE: &str = r#"{
  "instance_id": "inst-0001", "profile_id": "default", "authority_epoch": 7,
  "capabilities": ["durable-admission-v1", "session-transcript-v1", "future-capability-v9"],
  "session_create": {"sources": ["acp", "tui"], "parameters": ["cwd", "editor"], "future": true},
  "skin": null, "future_field": {"a": 1}
}"#;

pub const PROFILES_LIST: &str = r#"{
  "profiles": [
    {"name": "default", "path": "/tmp/hermes-fixture", "is_default": true, "model": "model-a", "provider": "prov-a",
     "description": "", "display_name": "", "skill_count": 3, "previous_names": [], "ui_meta": {"x": 1}},
    {"name": "coder", "path": "/tmp/hermes-fixture/profiles/coder", "is_default": false, "model": null,
     "provider": null, "description": "writes code", "display_name": "Coder", "skill_count": 0, "has_avatar": true}
  ],
  "bot_mode_protocol": true, "install_id": "install-1"
}"#;

pub const SESSION_LIST: &str = r#"{
  "sessions": [
    {"session_id": "20260101_000000_aaaaaa", "id": "20260101_000000_aaaaaa", "title": "First", "source": "acp",
     "started_at": 1767225600.5, "message_count": 4, "running": false, "model": "model-a", "cwd": "/tmp/work",
     "last_active_at": 1767225700.0, "preview": "hello", "pinned": null, "future": 1},
    {"session_id": "20260102_000000_bbbbbb", "id": "20260102_000000_bbbbbb", "title": "", "source": null,
     "started_at": null, "message_count": 0, "running": true}
  ],
  "scope": "stored", "next_cursor": "20260102_000000_bbbbbb", "future_field": []
}"#;

pub const TRANSCRIPT_PAGE: &str = r#"{
  "session_id": "20260101_000000_aaaaaa",
  "rows": [
    {"role": "user", "row_kind": "message", "text": "hi", "timestamp": 1767225601.0, "row_id": 1, "future": 1},
    {"role": "assistant", "row_kind": "message", "text": "hello", "reasoning": "thinking", "content": [{"type": "text"}],
     "display_kind": "steer", "labels": [{"kind": "app", "text": "x"}], "truncated": false},
    {"role": "system", "row_kind": "compaction", "text": "summary", "compacted_messages": 12},
    {"role": "tool", "row_kind": "message", "name": "terminal", "tool_call_id": "call-1", "args": {"cmd": "ls"}}
  ],
  "next_cursor": null, "reset": false, "subagent_id": null, "available": null
}"#;

pub const SUBAGENT_LIST: &str = r#"{
  "subagents": [
    {"subagent_id": "sa-1", "parent_id": null, "depth": 0, "goal": "check the tests", "delegation_id": "d-1",
     "model": "model-a", "started_at": 1767225800.0, "status": "running", "tool_count": 3, "last_tool": "terminal",
     "accepting_steer": true, "child_session_id": "20260101_000100_cccccc", "future": "x"},
    {"subagent_id": "sa-2", "parent_id": "sa-1", "status": "something-new"}
  ],
  "delegations": []
}"#;

pub const MODEL_OPTIONS: &str = r#"{
  "providers": [
    {"slug": "prov-a", "name": "Provider A", "models": ["model-a", "model-b"], "total_models": 2, "is_current": true,
     "authenticated": true, "auth_type": "api_key", "warning": null, "pricing": {"model-a": {"input": 1}}},
    {"slug": "prov-b", "name": "Provider B", "models": [], "authenticated": false, "auth_type": "oauth"}
  ],
  "model": "model-a", "provider": "prov-a", "future": 1
}"#;

pub const SKILL_ROWS: &str = r#"[
  {"name": "plan", "description": "Write a plan", "category": "general", "enabled": true, "locked": false,
   "usage": 4, "provenance": "bundled", "future": 1},
  {"name": "tidy", "description": "", "category": null, "enabled": false, "locked": true, "provenance": "agent"}
]"#;

pub const SKILL_CONTENT: &str = r#"{"name": "plan", "content": "---\nname: plan\n---\nWrite a plan.\n", "path": "/tmp/hermes-fixture/skills/plan/SKILL.md", "future": 1}"#;

pub const LEARNING_GRAPH: &str = r#"{
  "nodes": [
    {"id": "plan", "label": "plan", "kind": "skill", "timestamp": 1767225600, "category": "general", "useCount": 2,
     "state": "active", "createdBy": "agent", "pinned": false},
    {"id": "memory:memory:0:0123456789ab", "label": "Prefers short answers", "kind": "memory", "memorySource": "memory",
     "timestamp": 1767225650, "category": "memory", "useCount": 0, "state": "active", "createdBy": "memory", "pinned": false}
  ],
  "edges": [{"source": "memory:memory:0:0123456789ab", "target": "plan"}],
  "clusters": [{"category": "general", "count": 1}],
  "memory": [{"source": "memory", "timestamp": 1767225650, "title": "Prefers short answers", "body": "Prefers short answers.", "fingerprint": "0123456789ab"}],
  "stats": {"nodes": 2}
}"#;

pub const MEMORY_NODE: &str = r#"{"ok": true, "kind": "memory", "id": "memory:memory:0:0123456789ab", "label": "Prefers short answers", "content": "Prefers short answers.", "future": 1}"#;

pub const CRON_JOBS: &str = r#"[
  {"id": "job-0001", "name": "Morning summary", "prompt": "Summarise the news", "skills": ["plan"], "skill": "plan",
   "schedule": {"kind": "cron", "expr": "0 8 * * *", "display": "0 8 * * *"}, "schedule_display": "0 8 * * *",
   "repeat": {"times": null, "completed": 2}, "enabled": true, "state": "scheduled", "deliver": "local", "model": null,
   "created_at": "2026-01-01T00:00:00+00:00", "next_run_at": "2026-01-02T08:00:00+00:00", "last_run_at": null,
   "last_status": null, "last_error": null, "failure_streak": 0, "future": 1},
  {"id": "job-0002", "name": "Paused one", "enabled": false, "state": "paused"}
]"#;

pub const CRON_RUNS: &str = r#"{
  "runs": [
    {"id": "20260101_080000_dddddd", "title": "Morning summary", "preview": null, "source": "cron", "started_at": 1767254400.0,
     "ended_at": 1767254460.0, "last_active": 1767254460.0, "input_tokens": 10, "output_tokens": 5, "message_count": 3,
     "tool_call_count": 0, "model": null, "cwd": null, "archived": false, "is_active": false, "cron_job_id": "job-0001"}
  ],
  "limit": 20
}"#;
