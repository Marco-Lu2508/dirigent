//! Shared domain types for Dirigent.
//!
//! The server, the browser UI and the CLI all speak in these types. The crate depends on serde only, so it
//! compiles for the server and for WebAssembly alike. [`transcript::Transcript::apply`] is the single reducer
//! that turns [`event::SessionEventKind`] values into a transcript, and [`detail::SessionDetail::apply`] the one
//! that folds session metadata; server and UI both use them, so they can never disagree about what a session
//! contains. Every public item is also re-exported at the crate root.
//!
//! Compatibility rules (see `docs/plans/P1-contracts.md`): new fields are `#[serde(default)]`, variants are only
//! added, and enums that come from agents or sit in stored JSON have a catch-all variant.

pub mod admin;
pub mod agent;
pub mod agent_event;
pub mod attachment;
mod automation;
pub mod browser;
pub mod canvas;
pub mod capabilities;
pub mod catalog;
pub mod chat_extras;
pub mod cli;
pub mod context;
pub mod controls;
pub mod custom_css;
pub mod detail;
pub mod diff;
pub mod editor;
pub mod event;
pub mod extras;
pub mod files;
pub mod forge;
pub mod forge_items;
pub mod forge_source;
pub mod git;
pub mod global;
pub mod history;
pub mod ids;
pub mod layout;
pub mod logs;
pub mod mcp;
pub mod media;
pub mod merge;
pub mod orch;
pub mod platform;
pub mod project;
pub mod queue;
pub mod schedule;
pub mod search;
pub mod session;
pub mod settings;
pub mod settings_agents;
mod settings_patch;
pub mod shortcuts;
pub mod skills;
pub mod subagent;
pub mod terminal;
pub mod transcript;
pub mod ui_spec;
pub mod usage;

pub use admin::{
    AgentProfile, FactoryOverview, FactoryRun, MemoryEntry, MemoryLimit, MemoryScope, MemorySnapshot,
    ModelCatalog, ModelEntry, ModelProvider, SavedSession, SavedSessionPage, SkillDocument, SkillSummary,
};
pub use agent::{AgentCapabilities, AgentFeature, AgentInfo, AgentProtocol, AgentRuntimeStatus};
pub use agent_event::{AgentEvent, AgentEventKind, RosterEntry, RosterStatus};
pub use attachment::{AttachmentKind, AttachmentMeta, PromptAttachment, PromptInput};
pub use automation::{Automation, AutomationDraft, RunState, ScheduleRow, ScheduleSource};
pub use browser::{
    ActionResult, Annotation, BrowserAction, BrowserEvent, BrowserFrame, BrowserSettings, ConsoleError,
    PageShare, Rect, TabId,
};
pub use canvas::{BoardId, CanvasEvent, CanvasItem, CanvasKind};
pub use capabilities::{Capability, CapabilityInventory, CapabilityKind};
pub use catalog::{
    AgentSource, AgentSpec, AgentState, AgentStatus, ArchiveFormat, AuthHints, AuthInfo, AuthMethodView,
    AuthState, Availability, BinarySpec, BinaryTarget, CatalogEntry, CatalogEvent, CheckItem, CheckStatus,
    ChecksumBy, ChecksumState, Fix, InstallMethod, InstallSpec, JobKind, JobPhase, JobState, JobView, Launch,
    LaunchOrigin, Links, LintLevel, LoginEvent, LoginKind, LoginOption, LoginSpec, MethodView,
    NativeRequirement, NpmCompanion, NpmSpec, PathMap, PreflightLevel, Quirks, RegistryAgentView,
    RegistryInfo, ScriptSpec, SourcePreference, SystemSpec, Trust, UpdateOffer, UvSpec,
};
pub use chat_extras::{
    ImportError, Mention, QuickMessage, QuickMessageDraft, QuickMessagePatch, SessionTags, ShareCreated,
    ShareDraft, ShareDraftError, ShareSummary, Tag, TagCounts, TagError,
};
pub use cli::{AskRequest, AskResponse};
pub use context::{
    AgentCommandInfo, COMPACTION_COMMANDS, ContextUsage, TokenUsage, UsageCost, compaction_command,
};
pub use controls::{ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue, SessionControls};
pub use detail::SessionDetail;
pub use diff::{DiffFileEntry, DiffFiles, DiffLine, FileDiff, FileStatus, Hunk, LineKind, Span};
pub use editor::{EditorSnapshot, HighlightClass, HighlightSpan, LineEnding};
pub use event::{SessionEvent, SessionEventKind, ToolCallUpdate};
pub use extras::{
    AutonomyCommand, AutonomyInfo, AutonomyLimits, ExportFormat, ExtensionCommand, ExtensionResult,
    GoalCommand, GoalInfo, GoalStatus, HeartbeatCommand, RefinementInfo, RefinementStatus,
};
pub use files::{DirEntry, FileKind, FileVersion, FilesSettings, PathError, WorkspacePath};
pub use forge::{
    ForgeConfig, ForgeEvent, ForgeId, ForgeIdError, ForgeItemKind, ForgeKind, ForgeRef, ForgeSettings,
    PickupRule,
};
pub use forge_items::{
    CheckRun, CheckState, IssueSummary, ItemState, MergeMethod, MergeOutcome, PullSummary,
};
pub use forge_source::{ForgeSource, ForgeSourceError};
pub use git::{
    BlobContent, BlobRev, BranchInfo, BranchList, CommitInfo, DiffScope, DiffViewMode, GitAuthor, GitEvent,
    GitSettings, HeadInfo, LogPage, OperationKind, RepoStatus, StashEntry, StashList, StatusEntry,
    WorktreeInfo, WorktreeList,
};
pub use global::GlobalEvent;
pub use history::{HistoryFilter, HistoryHit, HistorySession, HistorySnippet, HistorySourceStatus};
pub use ids::{
    AgentId, AttachmentId, CompactionId, MessageId, PermissionRequestId, ProjectId, QuestionId, QueueItemId,
    QuickMessageId, ScriptId, ScriptRunId, SessionId, ShareId, ToolCallId,
};
pub use layout::{Axis, LayoutNode, LayoutState, PanelId};
pub use logs::{LogEntry, LogEvent, LogLevel};
pub use mcp::{McpError, McpScanHit, McpServer, McpTransport, RegistryHit, SecretRef, valid_env_key};
pub use media::{
    DesktopEvent, DesktopSettings, RealtimeClientFrame, RealtimeServerFrame, RealtimeSettings,
    TranscriptResult, VoiceEvent, VoiceProvider, VoiceSettings,
};
pub use merge::{
    ChunkChoice, ChunkKind, Composed, ConflictFile, ConflictKind, ConflictList, ConflictModel, ConflictSide,
    MergeChunk, MergeModel, ResultSpan, WholeFileReason,
};
pub use orch::{
    Actor, AgentRef, AskPolicy, DelegationId, DelegationProgress, DelegationRequest, OrchEvent, Origin,
    SandboxPolicy, TaskBudget, TaskDraft, TaskId, TaskRunId, TaskState, TaskSummary, UserId,
};
pub use platform::{
    BackupReport, BackupScope, DocKind, DocPreview, InstallType, RestorePlan, ScaffoldTemplate, UpdateStatus,
};
pub use project::{ProjectInfo, ProjectScript, ScriptKind, ScriptRun, ScriptRunEvent, ScriptRunStatus};
pub use queue::{QueueState, QueuedMessage, SteerMode};
pub use schedule::{
    ScheduleAction, ScheduleDelivery, ScheduleDraft, ScheduleRun, ScheduleRunStatus, ScheduleStatus,
    ScheduledJob,
};
pub use search::{ContentMatch, FileMatch, SearchEvent, SearchOptions};
pub use session::{
    ActivityMark, ActivityOutcome, AgentBinding, ForkKind, ForkOrigin, SessionInfo, SessionState, StopReason,
    TitleSource,
};
pub use settings::{
    AppearanceSettings, AttachmentSettings, BackupSettings, CHAT_WIDTH_EM_MAX, CHAT_WIDTH_EM_MIN,
    CORNER_RADIUS_MAX, CORNER_RADIUS_MIN, ConversationSettings, DocsSettings, GeneralSettings, Settings,
    SettingsError, TEXT_PERCENT_MAX, TEXT_PERCENT_MIN, TextSize, ThemeMode, UpdateSettings,
};
pub use settings_agents::{
    CatalogMirror, CatalogSettings, RuntimeSource, SandboxMode, SandboxSettings, UpdateCheck, UrlRewrite,
};
pub use shortcuts::{Chord, ShortcutError, ShortcutSettings};
pub use skills::{PackFile, SkillPackManifest};
pub use subagent::{
    SUBAGENT_LIMIT, SubagentAction, SubagentDirection, SubagentInfo, SubagentMessage, SubagentStatus,
};
pub use terminal::{
    AttachExcerpt, CellRun, Color, CursorState, RowDamage, TermFrame, TermSize, TermSnapshot, TerminalEvent,
    TerminalId, TerminalInfo, TerminalSettings, TerminalState,
};
pub use transcript::{
    Compaction, CompactionReason, CompactionStatus, NoticeLevel, PermissionOption, PermissionOptionKind,
    PermissionRequest, PermissionResolution, PlanEntry, PlanEntryPriority, PlanEntryStatus, QuestionKind,
    QuestionOption, QuestionRequest, QuestionResolution, TRANSCRIPT_RESYNC_NOTICE, ToolCall, ToolCallStatus,
    ToolContent, ToolKind, ToolLocation, Transcript, TranscriptItem,
};
pub use ui_spec::{ChartKind, Tone, UiNode, UiSpec, UiSpecError};
pub use usage::{HeatmapCell, UsageBucket, UsageEvent, UsageGroup, UsageQuery, UsageSummary};
