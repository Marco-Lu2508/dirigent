//! The settings document: one typed value, stored under one key, changed only by a validated JSON merge patch
//! and broadcast to every client as `GlobalEvent::SettingsChanged`. It holds no secrets.
//!
//! Every section is `#[serde(default, deny_unknown_fields)]`: a missing key takes its default, an unknown key is
//! an error. `Settings::apply_patch` and `Settings::validate` (in `settings_patch.rs`) follow the signatures and
//! ranges in `docs/plans/P1-conversation-contract.md` section 1.

use serde::{Deserialize, Serialize};

use crate::browser::BrowserSettings;
use crate::files::FilesSettings;
use crate::forge::ForgeSettings;
use crate::git::GitSettings;
use crate::ids::{AgentId, ProjectId};
use crate::layout::LayoutState;
use crate::media::{DesktopSettings, VoiceSettings};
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
    /// Locale, theme and look (P5 decision D12).
    #[serde(default)]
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
    /// Forge integrations: configured forges and the poll interval (P4).
    #[serde(default)]
    pub forge: ForgeSettings,
    /// Browser service: Chromium, tab and frame limits, host allow-list and download limit (P4 PB0).
    #[serde(default)]
    pub browser: BrowserSettings,
    /// Computer use (P5 PFM0): off by default; the server's sandbox gate applies on top.
    #[serde(default)]
    pub desktop: DesktopSettings,
    /// Dictation and the voice companion (P5 PFM0).
    #[serde(default)]
    pub voice: VoiceSettings,
    /// Document previews: the optional Office converter (P5 PFP1).
    #[serde(default)]
    pub docs: DocsSettings,
    /// Backups: where they are written (P5 PFP2).
    #[serde(default)]
    pub backup: BackupSettings,
    /// Updates: the release channel (P5 PFP3).
    #[serde(default)]
    pub update: UpdateSettings,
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

/// Locale, theme, shape, text size, motion and custom look (P5 decision D12). Defaults are in [`Default`].
///
/// Validation of the bounded values is server-side (PFL7); the constants below are the bounds it uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppearanceSettings {
    /// Locale tag, one of the ten tags of ADR 0005. Default `en`.
    pub locale: String,
    /// Theme name: `system`, or a theme of the catalogue. Default `system`.
    pub theme: String,
    /// Corner radius in pixels, `CORNER_RADIUS_MIN..=CORNER_RADIUS_MAX`. Default 8.
    pub corner_radius: u8,
    /// Chat column width in em, `CHAT_WIDTH_EM_MIN..=CHAT_WIDTH_EM_MAX`. Default 48.
    pub chat_width_em: u16,
    /// Root text size in percent, `TEXT_PERCENT_MIN..=TEXT_PERCENT_MAX`. Default 100.
    pub text_percent: u8,
    /// Turns off animations when `true`. Default `false`.
    pub reduced_motion: bool,
    /// Id of the stored custom CSS, if any. Default `None`.
    pub custom_css_id: Option<String>,
    /// Id of the stored wallpaper, if any. Default `None`.
    pub wallpaper_id: Option<String>,
}

/// Smallest accepted `appearance.corner_radius`.
pub const CORNER_RADIUS_MIN: u8 = 0;
/// Largest accepted `appearance.corner_radius`.
pub const CORNER_RADIUS_MAX: u8 = 16;
/// Smallest accepted `appearance.chat_width_em`.
pub const CHAT_WIDTH_EM_MIN: u16 = 40;
/// Largest accepted `appearance.chat_width_em`.
pub const CHAT_WIDTH_EM_MAX: u16 = 100;
/// Smallest accepted `appearance.text_percent`.
pub const TEXT_PERCENT_MIN: u8 = 85;
/// Largest accepted `appearance.text_percent`.
pub const TEXT_PERCENT_MAX: u8 = 130;

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            locale: "en".to_owned(),
            theme: "system".to_owned(),
            corner_radius: 8,
            chat_width_em: 48,
            text_percent: 100,
            reduced_motion: false,
            custom_css_id: None,
            wallpaper_id: None,
        }
    }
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

/// Document preview settings (P5 PFP1). Default: the converter is off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DocsSettings {
    /// Convert Office documents to PDF for preview. Default `false`.
    pub converter_enabled: bool,
}

/// Backup settings (P5 PFP2). Default: no directory is set, so backups are refused until one is chosen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupSettings {
    /// Absolute folder backups are written to. Default `None` (unset).
    pub directory: Option<String>,
}

/// Update settings (P5 PFP3). Default: the `stable` channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UpdateSettings {
    /// Release channel that updates are read from. Default `stable`.
    pub channel: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { channel: "stable".to_owned() }
    }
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
