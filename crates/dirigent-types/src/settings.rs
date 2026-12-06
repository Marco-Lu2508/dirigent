//! The settings document: one typed value, stored under one key, changed only by a validated JSON merge patch
//! and broadcast to every client as `GlobalEvent::SettingsChanged`. It holds no secrets.
//!
//! Every section is `#[serde(default, deny_unknown_fields)]`: a missing key takes its default, an unknown key is
//! an error. `Settings::apply_patch` and `Settings::validate` (in `settings_patch.rs`) follow the signatures and
//! ranges in `docs/plans/P1-conversation-contract.md` section 1.

use serde::{Deserialize, Serialize};

use crate::browser::BrowserSettings;
use crate::files::FilesSettings;
use crate::git::GitSettings;
use crate::ids::{AgentId, ProjectId};
use crate::layout::LayoutState;
use crate::settings_agents::{CatalogSettings, SandboxSettings};
use crate::shortcuts::ShortcutSettings;
use crate::terminal::TerminalSettings;

/// All settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Defaults for new sessions and allowed project roots.
    pub general: GeneralSettings,
    /// Conversation behaviour.
    pub conversation: ConversationSettings,
    /// Attachment limits.
    pub attachments: AttachmentSettings,
    /// Keyboard shortcuts of the composer.
    pub shortcuts: ShortcutSettings,
    /// Theme and text size.
    pub appearance: AppearanceSettings,
    /// Agent catalog: registry, mirrors, updates, download limits.
    pub catalog: CatalogSettings,
    /// Sandbox containers.
    pub sandbox: SandboxSettings,
    /// Git: diff view, commits, author identity and commit-message agent.
    #[serde(default)]
    pub git: GitSettings,
    /// Terminal service: shell, scrollback and idle reaping.
    #[serde(default)]
    pub terminal: TerminalSettings,
    /// Dock layout (P2 decision D9), patched through the settings route.
    #[serde(default)]
    pub layout: LayoutState,
    /// Files service: the Office converter (P2 decision D11).
    #[serde(default)]
    pub files: FilesSettings,
    /// Browser service: Chromium, tab and frame limits, host allow-list and download limit (P4 PB0).
    #[serde(default)]
    pub browser: BrowserSettings,
}

/// Defaults for new sessions and allowed project roots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GeneralSettings {
    /// Agent preselected for new sessions.
    pub default_agent: Option<AgentId>,
    /// Project preselected for new sessions.
    pub default_project: Option<ProjectId>,
    /// Absolute folders projects must live under; empty means anywhere.
    pub project_roots: Vec<String>,
}

/// Conversation behaviour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct ConversationSettings {
    /// Name a session after its first prompt. Default `true`.
    pub auto_title: bool,
    /// Pause the queue after a cancelled or failed turn. Default `true`.
    pub queue_pause_after_cancel: bool,
    /// Largest replay a fork carries as hidden context, in characters. Default 60,000.
    pub fork_replay_max_chars: u32,
    /// Show thoughts expanded. Default `false`.
    pub expand_thoughts: bool,
}

impl Default for ConversationSettings {
    fn default() -> Self {
        Self {
            auto_title: true,
            queue_pause_after_cancel: true,
            fork_replay_max_chars: 60_000,
            expand_thoughts: false,
        }
    }
}

/// Attachment limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AttachmentSettings {
    /// Largest image, in bytes. Default 10 MiB.
    pub max_image_bytes: u64,
    /// Largest text file, in bytes. Default 256 KiB.
    pub max_text_bytes: u64,
    /// Most attachments per message. Default 8.
    pub max_per_message: u32,
    /// Largest total per message, in bytes. Default 25 MiB.
    pub max_total_bytes: u64,
}

impl Default for AttachmentSettings {
    fn default() -> Self {
        Self {
            max_image_bytes: 10 * 1024 * 1024,
            max_text_bytes: 256 * 1024,
            max_per_message: 8,
            max_total_bytes: 25 * 1024 * 1024,
        }
    }
}

/// Theme and text size.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceSettings {
    /// Colour theme.
    pub theme: ThemeMode,
    /// Root text size.
    pub text_size: TextSize,
}

/// Colour theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    /// Follow the browser.
    #[default]
    System,
    /// Light.
    Light,
    /// Dark.
    Dark,
}

/// Root text size.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextSize {
    /// Small.
    Small,
    /// Medium.
    #[default]
    Medium,
    /// Large.
    Large,
}

/// A settings patch or document that was refused; the message names the key and is safe to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsError(pub String);

impl std::fmt::Display for SettingsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SettingsError {}
