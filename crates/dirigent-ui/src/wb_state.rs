//! Pure workbench UI state and view helpers (tabs, inspector, welcome cards, folder fold state).

use std::collections::HashSet;

use dirigent_types::{AgentId, AgentInfo, ProjectId, SessionId, SessionState};

use crate::state::{AppState, Panel};

/// Tabs in the right-hand Codeg-style auxiliary side panel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InspectorTab {
    /// Active session metadata, agent plan progress and message navigation.
    #[default]
    Details,
    /// Project file browser.
    Files,
    /// Working-tree diffs, stage, commit, branches, stashes and worktrees.
    Changes,
    /// Server and session log viewer.
    Logs,
    /// Project to-do board.
    Tasks,
    /// Forge issues and pull requests.
    Forge,
    /// Project automations and schedules.
    Schedules,
}

impl InspectorTab {
    /// Human-readable title shown in the side-panel header and icon rail tooltip.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Details => "Session details",
            Self::Files => "Files",
            Self::Changes => "Changes",
            Self::Logs => "Logs",
            Self::Tasks => "To-dos",
            Self::Forge => "Repository",
            Self::Schedules => "Automations",
        }
    }

    /// Corresponding full-page panel, if this inspector tab can expand to full width.
    #[must_use]
    pub const fn full_panel(self) -> Option<Panel> {
        match self {
            Self::Details | Self::Files => None,
            Self::Changes => Some(Panel::Git),
            Self::Logs => Some(Panel::Logs),
            Self::Tasks => Some(Panel::Tasks),
            Self::Forge => Some(Panel::Forge),
            Self::Schedules => Some(Panel::Schedules),
        }
    }
}

/// Welcome quick-action category tabs (mirrors Codeg's welcome stage).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WelcomeCategory {
    #[default]
    Code,
    Workspace,
    Research,
}

/// One starter card on the welcome screen that prefills the composer when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuickCard {
    pub title: &'static str,
    pub subtitle: &'static str,
    pub prompt: &'static str,
}

/// Starter cards for a welcome category.
#[must_use]
pub const fn quick_cards(cat: WelcomeCategory) -> &'static [QuickCard] {
    match cat {
        WelcomeCategory::Code => &[
            QuickCard {
                title: "Review changes",
                subtitle: "Inspect uncommitted diffs for bugs, edge cases and style",
                prompt: "Review the current uncommitted changes in this workspace and highlight any bugs, edge cases or improvements.",
            },
            QuickCard {
                title: "Fix failing tests",
                subtitle: "Diagnose failures, pinpoint root cause and verify a fix",
                prompt: "Run the test suite, find any failing checks, explain the root cause and fix them cleanly.",
            },
            QuickCard {
                title: "Plan a feature",
                subtitle: "Map affected files, risks and steps before editing",
                prompt: "Let's plan a new feature step by step. Ask me any clarifying questions first before changing files.",
            },
        ],
        WelcomeCategory::Workspace => &[
            QuickCard {
                title: "Explore codebase",
                subtitle: "Map architecture, entry points and key modules",
                prompt: "Give me a concise architecture map of this repository: entry points, crates/modules and data flow.",
            },
            QuickCard {
                title: "Prepare pull request",
                subtitle: "Summarize changes, tests run and commit checklist",
                prompt: "Summarize the branch changes against main and draft a clear commit and pull request description.",
            },
            QuickCard {
                title: "Audit security & deps",
                subtitle: "Check secrets, permissions and outdated dependencies",
                prompt: "Audit this workspace for common security pitfalls, exposed secrets or risky dependencies.",
            },
        ],
        WelcomeCategory::Research => &[
            QuickCard {
                title: "Compare approaches",
                subtitle: "Trade-offs, benchmarks and concrete recommendation",
                prompt: "Compare the main architectural options for my next task with pros, cons and a concrete recommendation.",
            },
            QuickCard {
                title: "Write documentation",
                subtitle: "Clear usage guide and API examples from source",
                prompt: "Draft clean, accurate documentation based on the actual implementation in this project.",
            },
            QuickCard {
                title: "Explain error or log",
                subtitle: "Paste a trace or stack and isolate the root cause",
                prompt: "Help me diagnose this error or log output and find the exact fix:\n\n",
            },
        ],
    }
}

/// Interactive shell layout state (reactive, per browser session, no browser storage).
#[expect(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchState {
    pub sidebar_open: bool,
    pub inspector_open: bool,
    pub inspector_tab: InspectorTab,
    pub terminal_open: bool,
    pub search_open: bool,
    pub open_tabs: Vec<SessionId>,
    pub draft_agent: Option<AgentId>,
    pub draft_project: Option<ProjectId>,
    pub welcome_cat: WelcomeCategory,
    pub collapsed_folders: HashSet<String>,
}

impl Default for WorkbenchState {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            inspector_open: true,
            inspector_tab: InspectorTab::Details,
            terminal_open: false,
            search_open: false,
            open_tabs: Vec::new(),
            draft_agent: None,
            draft_project: None,
            welcome_cat: WelcomeCategory::Code,
            collapsed_folders: HashSet::new(),
        }
    }
}

impl WorkbenchState {
    /// Default workbench layout adapted to viewport width (collapsed drawers on narrow screens).
    #[must_use]
    pub fn for_viewport() -> Self {
        let narrow = web_sys::window()
            .and_then(|w| w.inner_width().ok())
            .and_then(|v| v.as_f64())
            .is_some_and(|w| w <= 900.0);
        Self { sidebar_open: !narrow, inspector_open: !narrow, ..Self::default() }
    }

    /// Ensures `id` is present in `open_tabs` when opened.
    pub fn ensure_tab(&mut self, id: &SessionId) {
        if !self.open_tabs.contains(id) {
            self.open_tabs.push(id.clone());
        }
    }

    /// Closes one tab and returns the neighbouring tab that should take focus, if any.
    pub fn close_tab(&mut self, id: &SessionId) -> Option<SessionId> {
        let pos = self.open_tabs.iter().position(|t| t == id)?;
        self.open_tabs.remove(pos);
        if self.open_tabs.is_empty() {
            None
        } else {
            let next = pos.min(self.open_tabs.len() - 1);
            Some(self.open_tabs[next].clone())
        }
    }

    /// Toggles folder collapse state in the sidebar.
    pub fn toggle_folder(&mut self, key: &str) {
        if !self.collapsed_folders.remove(key) {
            self.collapsed_folders.insert(key.to_owned());
        }
    }
}

/// Resolves the draft agent: explicit pick if still available, else default setting, else first available agent.
#[must_use]
pub fn resolved_draft_agent(wb: &WorkbenchState, state: &AppState) -> Option<AgentInfo> {
    if let Some(pick) = &wb.draft_agent
        && let Some(found) = state.agents.iter().find(|a| &a.id == pick && a.available)
    {
        return Some(found.clone());
    }
    if let Some(def) = &state.settings.general.default_agent
        && let Some(found) = state.agents.iter().find(|a| &a.id == def && a.available)
    {
        return Some(found.clone());
    }
    state.agents.iter().find(|a| a.available).cloned()
}

/// CSS class for the compact live status dot next to sessions and tabs.
#[must_use]
pub const fn status_dot_class(state: &SessionState) -> &'static str {
    match state {
        SessionState::Running | SessionState::Starting => "dot-running",
        SessionState::AwaitingPermission | SessionState::AwaitingInput => "dot-waiting",
        SessionState::Idle => "dot-idle",
        SessionState::Failed { .. } => "dot-failed",
        SessionState::Closed => "dot-closed",
    }
}

/// Compact human-readable panel title for the breadcrumb header.
#[must_use]
pub const fn panel_title(panel: Panel) -> &'static str {
    match panel {
        Panel::Sessions => "Conversations",
        Panel::Activity => "Activity",
        Panel::Projects => "Projects",
        Panel::Agents => "Agents & Skills",
        Panel::History => "History",
        Panel::Admin => "Hermes Admin",
        Panel::Settings => "Settings",
        Panel::Git => "Changes",
        Panel::Browser => "Browser",
        Panel::Canvas => "Infinite Canvas",
        Panel::Tasks => "To-dos",
        Panel::Layout => "Split Layout",
        Panel::Desktop => "Computer Use",
        Panel::Usage => "Token Usage",
        Panel::Schedules => "Automations",
        Panel::Forge => "Repository",
        Panel::Capabilities => "Skills & MCP",
        Panel::Personal => "Personal Assistants",
        Panel::Logs => "Logs",
    }
}

/// Compact two-character badge for an agent pill or row.
#[must_use]
pub fn agent_monogram(name: &str) -> String {
    let mut chars = name.split_whitespace().filter_map(|w| w.chars().next());
    match (chars.next(), chars.next()) {
        (Some(a), Some(b)) => format!("{}{}", a.to_ascii_uppercase(), b.to_ascii_uppercase()),
        (Some(a), None) => a.to_ascii_uppercase().to_string(),
        _ => "AI".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_lifecycle_tracks_open_and_close() {
        let mut wb = WorkbenchState::default();
        let a = SessionId::new("a");
        let b = SessionId::new("b");
        wb.ensure_tab(&a);
        wb.ensure_tab(&b);
        wb.ensure_tab(&a);
        assert_eq!(wb.open_tabs.len(), 2);
        assert_eq!(wb.close_tab(&a), Some(b.clone()));
        assert_eq!(wb.close_tab(&b), None);
    }

    #[test]
    fn quick_cards_present_for_every_category() {
        assert_ne!(quick_cards(WelcomeCategory::Code).len(), 0);
        assert_ne!(quick_cards(WelcomeCategory::Workspace).len(), 0);
        assert_ne!(quick_cards(WelcomeCategory::Research).len(), 0);
    }
}
