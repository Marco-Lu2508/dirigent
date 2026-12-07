//! Paths of the HTTP API. All commands are `POST` with a JSON body and the CSRF header unless noted; errors are
//! [`crate::api::ApiError`] bodies. Every path is also re-exported at this module's root.
//!
//! Namespaces: `sessions/*` act on one Dirigent session; `agents/*`, `catalog/*`, `logins/*`, `jobs/*` and
//! `sandbox/*` manage the agent catalog; `admin/*` reaches agent-owned state through the agent's driver;
//! `history/*` reads every agent's history; `projects/*`, `attachments/*`, `activity/*` and `settings/*` are
//! Dirigent's own state.

mod admin;
mod browser;
mod catalog;
mod chat;
mod conversation;
mod files;
mod git;
mod history;
mod logs;
mod media;
mod orch;
mod p4;
mod push;
mod sched;
mod term;

pub use admin::*;
pub use browser::*;
pub use catalog::*;
pub use chat::*;
pub use conversation::*;
pub use files::*;
pub use git::*;
pub use history::*;
pub use logs::*;
pub use media::*;
pub use orch::*;
pub use p4::*;
pub use push::*;
pub use sched::*;
pub use term::*;

/// `GET`: liveness probe, no authentication. Returns `ok`.
pub const HEALTH: &str = "/healthz";
/// Exchange the access token for a session cookie. Body: [`crate::api::PairRequest`].
pub const PAIR: &str = "/api/v1/pair";
/// End the browser session. Body: empty object.
pub const LOGOUT: &str = "/api/v1/logout";
/// Server info, CSRF token, agents, sessions, projects, settings and runs. Body: empty object. Response:
/// [`crate::api::BootstrapResponse`].
pub const BOOTSTRAP: &str = "/api/v1/bootstrap";
/// Configured agents. Body: empty object. Response: [`crate::api::AgentsResponse`].
pub const LIST_AGENTS: &str = "/api/v1/agents/list";
/// Sessions. Body: [`crate::api::ListSessionsRequest`] (`{}` lists active sessions). Response:
/// [`crate::api::SessionsResponse`].
pub const LIST_SESSIONS: &str = "/api/v1/sessions/list";
/// Start a session. Body: [`crate::api::CreateSessionRequest`]. Response: [`dirigent_types::SessionInfo`].
pub const CREATE_SESSION: &str = "/api/v1/sessions/create";
/// Full transcript and detail of a session. Body: [`crate::api::SessionRef`]. Response:
/// [`crate::api::TranscriptResponse`].
pub const GET_TRANSCRIPT: &str = "/api/v1/sessions/transcript";
/// Send a prompt. Body: [`crate::api::PromptRequest`]. Response: [`crate::api::Ack`].
pub const PROMPT: &str = "/api/v1/sessions/prompt";
/// Cancel the running turn or compaction. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const CANCEL: &str = "/api/v1/sessions/cancel";
/// Answer a permission request. Body: [`crate::api::PermissionAnswerRequest`]. Response: [`crate::api::Ack`].
pub const ANSWER_PERMISSION: &str = "/api/v1/sessions/permission";
/// Rename a session. Body: [`crate::api::RenameSessionRequest`]. Response: [`crate::api::Ack`].
pub const RENAME_SESSION: &str = "/api/v1/sessions/rename";
/// Close a session and stop its agent. Body: [`crate::api::SessionRef`]. Response: [`crate::api::Ack`].
pub const CLOSE_SESSION: &str = "/api/v1/sessions/close";
/// Syntax-highlight a code block. Body: [`crate::api::HighlightRequest`]. Response: [`crate::api::HighlightResponse`].
pub const HIGHLIGHT: &str = "/api/v1/highlight";
/// `GET`, upgrades to the event WebSocket.
pub const EVENTS: &str = "/api/v1/events";
/// Configured forges. Body: empty object. Response: [`crate::api::ForgeListResponse`].
pub const FORGE_LIST: &str = "/api/v1/forge/list";
/// Add a forge, or replace the one with the same `id`. Body: [`crate::api::ForgeAddRequest`]. Response: [`crate::api::Ack`].
pub const FORGE_ADD: &str = "/api/v1/forge/add";
/// Remove a forge and its stored token. Body: [`crate::api::ForgeRemoveRequest`]. Response: [`crate::api::Ack`].
pub const FORGE_REMOVE: &str = "/api/v1/forge/remove";
/// Store or remove a forge's token (write-only). Body: [`crate::api::ForgeTokenSetRequest`]. Response:
/// [`crate::api::ForgeTokenResponse`].
pub const FORGE_TOKEN_SET: &str = "/api/v1/forge/token/set";
/// Open issues of a repository. Body: [`crate::api::ForgeRepoRequest`]. Response: [`crate::api::ForgeIssuesResponse`].
pub const FORGE_ISSUES: &str = "/api/v1/forge/issues/list";
/// Open pull requests of a repository. Body: [`crate::api::ForgeRepoRequest`]. Response: [`crate::api::ForgePullsResponse`].
pub const FORGE_PULLS: &str = "/api/v1/forge/pulls/list";
/// Check runs of a pull request. Body: [`crate::api::ForgeChecksRequest`]. Response: [`crate::api::ForgeChecksResponse`].
pub const FORGE_CHECKS: &str = "/api/v1/forge/checks/list";
/// Merge a pull request. Body: [`crate::api::ForgeMergeRequest`]. Response: [`dirigent_types::MergeOutcome`].
pub const FORGE_MERGE: &str = "/api/v1/forge/pulls/merge";
/// Make a task of an issue or pull request. Body: [`crate::api::ForgeToTaskRequest`]. Response: [`crate::api::Ack`].
pub const FORGE_TO_TASK: &str = "/api/v1/forge/to-task";
/// Totals, cache hit rate and cost of a day range. Body: [`dirigent_types::UsageQuery`]. Response:
/// [`dirigent_types::UsageSummary`].
pub const USAGE_SUMMARY: &str = "/api/v1/usage/summary";
/// Tokens per calendar day of a range. Body: [`dirigent_types::UsageQuery`]. Response:
/// [`crate::api::UsageHeatmapResponse`].
pub const USAGE_HEATMAP: &str = "/api/v1/usage/heatmap";
/// Totals per group; `group` must be set. Body: [`dirigent_types::UsageQuery`]. Response:
/// [`crate::api::UsageBreakdownResponse`].
pub const USAGE_BREAKDOWN: &str = "/api/v1/usage/breakdown";
/// `POST` with a JSON body: one prompt to one agent. Body: [`dirigent_types::AskRequest`]. Response:
/// [`dirigent_types::AskResponse`].
pub const CLI_ASK: &str = "/api/v1/cli/ask";
/// `GET` and `PUT`: the appearance settings (P5 PFL7). Body of `PUT`: the appearance patch.
pub const APPEARANCE: &str = "/api/v1/appearance";
/// `POST`: upload a wallpaper image (P5 PFL8). Response: the stored wallpaper id.
pub const WALLPAPERS: &str = "/api/v1/wallpapers";
/// `GET`: the preview of one document (P5 PFP0). Response: `DocPreview`. `{id}` is the document id.
pub const DOC_PREVIEW: &str = "/api/v1/docs/{id}/preview";
/// `GET`: the raw bytes of one document, served with the sandboxed headers of the files service (P5 PFP0).
pub const DOC_RAW: &str = "/api/v1/docs/{id}/raw";
/// `POST`: write a backup of the chosen scopes (P5 PFP0). Response: `BackupReport`.
pub const BACKUP_CREATE: &str = "/api/v1/backup";
/// `POST`: plan a restore of a backup file (P5 PFP0). Response: `RestorePlan`.
pub const BACKUP_RESTORE_PLAN: &str = "/api/v1/backup/restore/plan";
/// `POST`: apply a restore plan; the body carries the plan id (P5 PFP0).
pub const BACKUP_RESTORE: &str = "/api/v1/backup/restore";
/// `GET`: the update state, `UpdateStatus` (P5 PFP0).
pub const UPDATE_STATUS: &str = "/api/v1/update/status";
/// `POST`: look for a newer release on the configured channel (P5 PFP0).
pub const UPDATE_CHECK: &str = "/api/v1/update/check";
/// `POST`: apply the offered update (P5 PFP0).
pub const UPDATE_APPLY: &str = "/api/v1/update/apply";
/// `POST`: return to the previous version (P5 PFP0).
pub const UPDATE_ROLLBACK: &str = "/api/v1/update/rollback";
/// `POST`: create a project from a template. Body: `{ template, name, parent_dir }` (P5 PFP0).
pub const SCAFFOLD_CREATE: &str = "/api/v1/scaffold";
/// `GET`: the templates scaffolding can create, as `ScaffoldTemplate` values (P5 PFP0).
pub const SCAFFOLD_TEMPLATES: &str = "/api/v1/scaffold/templates";

#[cfg(test)]
mod tests {
    use super::*;

    /// Every route constant, for the uniqueness and prefix checks.
    const ALL: &[&str] = &[
        HEALTH,
        PAIR,
        LOGOUT,
        BOOTSTRAP,
        LIST_AGENTS,
        LIST_SESSIONS,
        CREATE_SESSION,
        GET_TRANSCRIPT,
        PROMPT,
        CANCEL,
        ANSWER_PERMISSION,
        RENAME_SESSION,
        CLOSE_SESSION,
        EVENTS,
        RESUME_SESSION,
        ARCHIVE_SESSION,
        RESTORE_SESSION,
        DELETE_SESSION,
        FORK_SESSION,
        COMPACT_SESSION,
        STEER,
        QUEUE_ADD,
        QUEUE_UPDATE,
        QUEUE_REMOVE,
        QUEUE_REORDER,
        QUEUE_CLEAR,
        QUEUE_RESUME,
        ATTACHMENT_UPLOAD,
        ATTACHMENT_GET,
        ACTIVITY_CLEAR,
        PROJECT_ADD,
        PROJECT_UPDATE,
        PROJECT_REMOVE,
        SCRIPT_SAVE,
        SCRIPT_DELETE,
        SCRIPT_RUN,
        SCRIPT_STOP,
        SCRIPT_OUTPUT,
        SETTINGS_GET,
        SETTINGS_UPDATE,
        SESSION_CONTROL,
        ANSWER_QUESTION,
        SUBAGENT_ACTION,
        SESSION_EXTENSION,
        SESSION_EXPORT,
        EXPORT_DOWNLOAD,
        CATALOG_LIST,
        CATALOG_REFRESH,
        CATALOG_REGISTRY,
        AGENTS_VALIDATE,
        AGENTS_ADD,
        AGENTS_UPDATE,
        AGENTS_REMOVE,
        AGENTS_INSTALL,
        AGENTS_UNINSTALL,
        AGENTS_PIN,
        AGENTS_UPDATES,
        AGENTS_PREFLIGHT,
        AGENTS_CONTROLS,
        AUTH_INFO,
        AUTH_AUTHENTICATE,
        AUTH_LOGOUT,
        LOGIN_START,
        LOGIN_INPUT,
        LOGIN_CANCEL,
        LOGIN_STATUS,
        JOBS_LIST,
        JOBS_CANCEL,
        SANDBOX_STATUS,
        SANDBOX_CHECK,
        SANDBOX_STOP,
        HISTORY_LIST,
        HISTORY_SEARCH,
        HISTORY_TRANSCRIPT,
        HISTORY_STATUS,
        HISTORY_REFRESH,
        HISTORY_OPEN,
        ADMIN_ROSTER,
        ADMIN_SAVED_SESSIONS,
        ADMIN_FACTORY,
        ADMIN_SCHEDULES,
        ADMIN_SCHEDULE_SAVE,
        ADMIN_SCHEDULE_ACTION,
        ADMIN_SCHEDULE_RUNS,
        ADMIN_PROFILES,
        ADMIN_PROFILE_SAVE,
        ADMIN_PROFILE_DELETE,
        ADMIN_SKILLS,
        ADMIN_SKILL,
        ADMIN_SKILL_SAVE,
        ADMIN_SKILL_TOGGLE,
        ADMIN_MEMORY,
        ADMIN_MEMORY_SAVE,
        ADMIN_MEMORY_DELETE,
        ADMIN_MODELS,
        GIT_STATUS,
        GIT_INIT,
        GIT_DIFF_FILES,
        GIT_DIFF_FILE,
        GIT_BLOB,
        GIT_STAGE,
        GIT_UNSTAGE,
        GIT_STAGE_HUNKS,
        GIT_UNSTAGE_HUNKS,
        GIT_DISCARD,
        GIT_DISCARD_HUNKS,
        GIT_COMMIT,
        GIT_COMMIT_MESSAGE,
        GIT_COMMIT_MESSAGE_CANCEL,
        GIT_LOG,
        GIT_COMMIT_FILES,
        GIT_RESET,
        GIT_BRANCHES,
        GIT_BRANCH_CREATE,
        GIT_CHECKOUT,
        GIT_BRANCH_DELETE,
        GIT_STASH_LIST,
        GIT_STASH_PUSH,
        GIT_STASH_APPLY,
        GIT_STASH_POP,
        GIT_STASH_DROP,
        GIT_STASH_CLEAR,
        GIT_WORKTREES,
        GIT_WORKTREE_ADD,
        GIT_WORKTREE_OPEN,
        GIT_WORKTREE_REMOVE,
        GIT_MERGE,
        GIT_REBASE,
        GIT_ABORT,
        GIT_CONTINUE,
        GIT_CONFLICTS,
        GIT_CONFLICT_MODEL,
        GIT_CONFLICT_RESOLVE,
        GIT_CONFLICT_SIDE,
        GIT_INFO,
        GIT_IGNORE_FILE,
        GIT_TRUST,
        TERM_LIST,
        TERM_CREATE,
        TERM_GET,
        TERM_CLOSE,
        TERM_INPUT,
        TERM_RESIZE,
        TERM_SNAPSHOT,
        TERM_STREAM,
        TERM_EXTRACT,
        TERM_ATTACH_CLEAR,
        LOG_QUERY,
        LOG_CLEAR,
        LOG_DOWNLOAD,
        FILES_LIST,
        FILES_STAT,
        FILES_OPEN,
        FILES_PREVIEW,
        FILES_MARKDOWN,
        FILES_OFFICE,
        FILES_DOWNLOAD,
        FILES_SAVE,
        FILES_HIGHLIGHT,
        SEARCH_FILES,
        SEARCH_CONTENT_START,
        SEARCH_CONTENT_CANCEL,
        SEARCH_INDEX_STATUS,
        SEARCH_INDEX_REBUILD,
        QUICK_MESSAGES,
        QUICK_MESSAGE_CREATE,
        QUICK_MESSAGE_UPDATE,
        QUICK_MESSAGE_DELETE,
        SESSION_TAGS,
        TAGS_LIST,
        SESSIONS_BY_TAG,
        SESSION_MENTIONS,
        MENTION_CANDIDATES,
        SHARE_CREATE,
        SHARE_LIST,
        SHARE_REVOKE,
        SHARED_VIEW,
        SESSION_IMPORT,
        DELEGATION_START,
        DELEGATION_STOP,
        TASKS_LIST,
        TASK_CREATE,
        TASK_RUN,
        TASK_DIFF,
        TASK_APPROVE,
        TASK_REJECT,
        TASK_ANSWER,
        ORCH_HALT,
        FORGE_LIST,
        FORGE_ADD,
        FORGE_REMOVE,
        FORGE_TOKEN_SET,
        FORGE_ISSUES,
        FORGE_PULLS,
        FORGE_CHECKS,
        FORGE_MERGE,
        FORGE_TO_TASK,
        USAGE_SUMMARY,
        USAGE_HEATMAP,
        USAGE_BREAKDOWN,
        CLI_ASK,
        APPEARANCE,
        WALLPAPERS,
        BROWSER_TABS,
        BROWSER_TAB_ACTION,
        BROWSER_TAB_CLOSE,
        BROWSER_TAKEOVER,
        BROWSER_ANNOTATE,
        BROWSER_SHARE,
        CANVAS_BOARDS,
        CANVAS_ITEMS,
        CANVAS_ITEM,
        PUSH_SUBSCRIPTIONS,
        PUSH_SUBSCRIPTION,
        PUSH_VAPID_PUBLIC_KEY,
        CAPABILITIES_LIST,
        CAPABILITIES_REFRESH,
        MCP_SERVERS,
        MCP_SERVER,
        MCP_CONFIRM,
        SKILLS_PACKS,
        SKILLS_PACK,
        SKILLS_ADOPT,
        SKILLS_PACK_BACKUP,
        DESKTOP_STATUS,
        DESKTOP_START,
        DESKTOP_STOP,
        DESKTOP_INPUT,
        VOICE_TRANSCRIBE,
        VOICE_REALTIME,
        VOICE_STATUS,
        VOICE_LOCAL_MODEL,
        DOC_PREVIEW,
        DOC_RAW,
        BACKUP_CREATE,
        BACKUP_RESTORE_PLAN,
        BACKUP_RESTORE,
        UPDATE_STATUS,
        UPDATE_CHECK,
        UPDATE_APPLY,
        UPDATE_ROLLBACK,
        SCAFFOLD_CREATE,
        SCAFFOLD_TEMPLATES,
        AUTOMATIONS,
        AUTOMATIONS,
        AUTOMATION,
        AUTOMATION,
        AUTOMATION_PAUSE,
        AUTOMATION_RESUME,
        AUTOMATION_RUN,
        AUTOMATION_RUNS,
        AUTOMATION_PREVIEW,
        SCHEDULES,
        PERSONAL,
        PERSONAL,
        PERSONAL_CREATE,
        PERSONAL_AGENT,
        PERSONAL_HANDOFF,
        PERSONAL_COMPACT,
        PERSONAL_TIMELINE,
    ];

    /// Paths that serve two methods (list and create, get and close, query and clear, the chat collections, the
    /// orchestration task list and create). The method tells them apart, so the path alone is not unique for these;
    /// every other path must appear once.
    const SHARED_PATHS: &[&str] = &[
        "/api/v1/terminals",
        "/api/v1/terminals/{id}",
        "/api/v1/logs",
        "/api/v1/quick-messages",
        "/api/v1/quick-messages/{id}",
        "/api/v1/sessions/{id}/shares",
        "/api/v1/tasks",
        "/api/v1/automations",
        "/api/v1/automations/{id}",
        "/api/v1/personal",
    ];

    #[test]
    fn routes_are_unique_and_versioned() {
        let mut seen = std::collections::HashSet::new();
        for route in ALL {
            if !seen.insert(*route) {
                assert!(SHARED_PATHS.contains(route), "duplicate route {route}");
            }
            assert!(*route == HEALTH || route.starts_with("/api/v1/"), "unversioned route {route}");
        }
        assert_eq!(seen.len(), ALL.len() - SHARED_PATHS.len());
        assert_eq!(ALL.len(), 260);
    }

    /// The forge, usage and CLI routes of P4 (PI0): each is versioned and listed in `ALL`.
    #[test]
    fn forge_usage_and_cli_routes_are_listed() {
        let added = [
            FORGE_LIST,
            FORGE_ADD,
            FORGE_REMOVE,
            FORGE_TOKEN_SET,
            FORGE_ISSUES,
            FORGE_PULLS,
            FORGE_CHECKS,
            FORGE_MERGE,
            FORGE_TO_TASK,
            USAGE_SUMMARY,
            USAGE_HEATMAP,
            USAGE_BREAKDOWN,
            CLI_ASK,
        ];
        assert_eq!(added.len(), 13);
        for route in added {
            assert!(route.starts_with("/api/v1/"), "unversioned route {route}");
            assert!(ALL.contains(&route), "route missing from ALL: {route}");
        }
    }

    #[test]
    fn git_routes_live_under_the_git_namespace() {
        let git: Vec<&str> = ALL.iter().copied().filter(|r| r.contains("/git")).collect();
        assert_eq!(git.len(), 42);
        for route in git {
            assert!(route.starts_with("/api/v1/git/"), "git route outside namespace: {route}");
        }
    }

    #[test]
    fn term_and_log_routes_use_their_namespaces() {
        let term = [
            TERM_LIST,
            TERM_CREATE,
            TERM_GET,
            TERM_CLOSE,
            TERM_INPUT,
            TERM_RESIZE,
            TERM_SNAPSHOT,
            TERM_STREAM,
            TERM_EXTRACT,
        ];
        for route in term {
            assert!(route.starts_with("/api/v1/terminals"), "terminal route outside namespace: {route}");
            assert!(ALL.contains(&route), "terminal route missing from ALL: {route}");
        }
        // The pending-attachment clear acts on the session, so it lives under `sessions` by design.
        assert!(TERM_ATTACH_CLEAR.starts_with("/api/v1/sessions/"));
        assert!(ALL.contains(&TERM_ATTACH_CLEAR));
        for route in [LOG_QUERY, LOG_CLEAR, LOG_DOWNLOAD] {
            assert!(route.starts_with("/api/v1/logs"), "log route outside namespace: {route}");
            assert!(ALL.contains(&route), "log route missing from ALL: {route}");
        }
        assert_eq!(term.len() + 1 + 3, 13);
    }

    #[test]
    fn files_and_search_routes_are_listed_and_namespaced() {
        let files = [
            FILES_LIST,
            FILES_STAT,
            FILES_OPEN,
            FILES_PREVIEW,
            FILES_MARKDOWN,
            FILES_OFFICE,
            FILES_DOWNLOAD,
            FILES_SAVE,
            FILES_HIGHLIGHT,
        ];
        let search = [
            SEARCH_FILES,
            SEARCH_CONTENT_START,
            SEARCH_CONTENT_CANCEL,
            SEARCH_INDEX_STATUS,
            SEARCH_INDEX_REBUILD,
        ];
        assert_eq!(files.len() + search.len(), 14);
        for route in files {
            assert!(ALL.contains(&route), "files route missing from ALL: {route}");
            assert!(route.starts_with("/api/v1/files/"), "files route outside namespace: {route}");
        }
        for route in search {
            assert!(ALL.contains(&route), "search route missing from ALL: {route}");
            assert!(route.starts_with("/api/v1/search/"), "search route outside namespace: {route}");
        }
    }

    /// The P5 platform routes (PFP0): the strings of the design file's section 4, under the `/api/v1/` prefix every
    /// route uses, and listed in `ALL`.
    #[test]
    fn platform_routes_match_design_section_4() {
        let expected = [
            ("/api/v1/docs/{id}/preview", DOC_PREVIEW),
            ("/api/v1/docs/{id}/raw", DOC_RAW),
            ("/api/v1/backup", BACKUP_CREATE),
            ("/api/v1/backup/restore/plan", BACKUP_RESTORE_PLAN),
            ("/api/v1/backup/restore", BACKUP_RESTORE),
            ("/api/v1/update/status", UPDATE_STATUS),
            ("/api/v1/update/check", UPDATE_CHECK),
            ("/api/v1/update/apply", UPDATE_APPLY),
            ("/api/v1/update/rollback", UPDATE_ROLLBACK),
            ("/api/v1/scaffold", SCAFFOLD_CREATE),
            ("/api/v1/scaffold/templates", SCAFFOLD_TEMPLATES),
        ];
        assert_eq!(expected.len(), 11);
        for (path, constant) in expected {
            assert_eq!(constant, path);
            assert!(ALL.contains(&constant), "platform route missing from ALL: {constant}");
        }
    }

    #[test]
    fn p4_routes_are_listed_and_versioned() {
        let p4 = [
            BROWSER_TABS,
            BROWSER_TAB_ACTION,
            BROWSER_TAB_CLOSE,
            BROWSER_TAKEOVER,
            BROWSER_ANNOTATE,
            BROWSER_SHARE,
            CANVAS_BOARDS,
            CANVAS_ITEMS,
            CANVAS_ITEM,
            CAPABILITIES_LIST,
            CAPABILITIES_REFRESH,
            MCP_SERVERS,
            MCP_SERVER,
            MCP_CONFIRM,
            SKILLS_PACKS,
            SKILLS_PACK,
            SKILLS_ADOPT,
            SKILLS_PACK_BACKUP,
        ];
        assert_eq!(p4.len(), 18);
        for route in p4 {
            assert!(route.starts_with("/api/v1/"), "unversioned P4 route {route}");
            assert!(ALL.contains(&route), "P4 route missing from ALL: {route}");
        }
    }

    /// The automation, schedule and personal routes of P3 (`CS15a`): listed in `ALL`, and the paths that serve two
    /// methods are listed twice like the other shared paths.
    #[test]
    fn sched_routes_are_listed_in_all() {
        for route in [AUTOMATIONS, AUTOMATION, AUTOMATION_PREVIEW, SCHEDULES, PERSONAL, PERSONAL_TIMELINE] {
            assert!(ALL.contains(&route), "sched route missing from ALL: {route}");
        }
        assert_eq!(ALL.iter().filter(|r| **r == AUTOMATIONS).count(), 2);
        assert_eq!(ALL.iter().filter(|r| **r == PERSONAL).count(), 2);
    }

    #[test]
    fn path_builders_fill_the_templates() {
        let id = dirigent_types::AttachmentId::new("a1");
        assert_eq!(attachment_path(&id), "/api/v1/attachments/a1");
        assert_eq!(ATTACHMENT_GET.replace("{id}", "a1"), attachment_path(&id));
        assert_eq!(export_path("t0k"), "/api/v1/exports/t0k");
        assert_eq!(EXPORT_DOWNLOAD.replace("{token}", "t0k"), export_path("t0k"));
    }
}
