//! Pure state of the layout host: the tree being shown, the last tree the server accepted and the number of saves in
//! flight. Every edit validates before it replaces the tree, so a refused edit leaves the state as it was.

use dirigent_types::{Axis, LayoutNode, LayoutState, PanelId};

use super::dock::{DropTarget, apply_drop};
use super::tree::{
    LayoutError, Side, close_tab, collapse, contains, move_tab, set_ratio, split_pane, tabs_of, validate,
};

/// Every panel, in the order the new-pane menu lists them.
pub const ALL_PANELS: [PanelId; 7] = [
    PanelId::Sessions,
    PanelId::Projects,
    PanelId::Terminal,
    PanelId::Files,
    PanelId::Diff,
    PanelId::Logs,
    PanelId::Settings,
];

/// The TERM0 default layout: a horizontal split with `Sessions` left at 0.25 and `Terminal` right. This is what the
/// palette's `ResetLayout` produces.
#[must_use]
pub fn default_layout() -> LayoutState {
    LayoutState::default()
}

/// An edit the palette can ask of an active host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutCommand {
    /// Restore the TERM0 default layout.
    Reset,
    /// Show the panel when it is hidden, hide its pane when it is shown.
    Toggle(PanelId),
}

/// The host's state. `root` is what is on screen, `confirmed` what the server last accepted.
#[derive(Debug, Clone, PartialEq)]
pub struct HostState {
    /// The tree on screen (a drag changes it before it is saved).
    pub root: LayoutNode,
    confirmed: LayoutNode,
    pending: usize,
    active: Vec<(PanelId, String)>,
}

impl HostState {
    /// Starts from the stored layout.
    #[must_use]
    pub fn new(layout: &LayoutState) -> Self {
        Self { root: layout.root.clone(), confirmed: layout.root.clone(), pending: 0, active: Vec::new() }
    }

    /// The tree on screen as a `LayoutState`.
    #[must_use]
    pub fn layout(&self) -> LayoutState {
        LayoutState { root: self.root.clone() }
    }

    fn apply(&mut self, next: Result<LayoutNode, LayoutError>) -> Result<(), LayoutError> {
        let next = next?;
        validate(&next)?;
        self.root = next;
        let root = &self.root;
        self.active.retain(|(panel, tab)| tabs_of(root, *panel).is_some_and(|tabs| tabs.contains(tab)));
        Ok(())
    }

    /// Splits the pane showing `target` and shows `panel` in the new second child.
    ///
    /// # Errors
    ///
    /// Whatever `split_pane` or `validate` refuses.
    pub fn split(&mut self, target: PanelId, axis: Axis, panel: PanelId) -> Result<(), LayoutError> {
        self.apply(split_pane(&self.root, target, axis, panel))
    }

    /// Closes a tab; a pane left without tabs collapses.
    ///
    /// # Errors
    ///
    /// Whatever `close_tab` refuses.
    pub fn close_tab(&mut self, panel: PanelId, tab: &str) -> Result<(), LayoutError> {
        self.apply(close_tab(&self.root, panel, tab))
    }

    /// Moves a tab between panes (or reorders it inside one).
    ///
    /// # Errors
    ///
    /// Whatever `move_tab` refuses.
    pub fn move_tab(
        &mut self,
        from: PanelId,
        tab: &str,
        to: PanelId,
        index: usize,
    ) -> Result<(), LayoutError> {
        self.apply(move_tab(&self.root, from, tab, to, index))
    }

    /// Applies a tab drop found by `dock::drop_target`.
    ///
    /// # Errors
    ///
    /// Whatever `apply_drop` or `validate` refuses.
    pub fn drop_tab(&mut self, from: PanelId, tab: &str, target: DropTarget) -> Result<(), LayoutError> {
        self.apply(apply_drop(&self.root, from, tab, target))
    }

    /// Sets the ratio of the split at `path`.
    ///
    /// # Errors
    ///
    /// `Ratio` outside 0.1..=0.9, `NotASplit` for a bad path.
    pub fn set_ratio(&mut self, path: &[Side], ratio: f32) -> Result<(), LayoutError> {
        self.apply(set_ratio(&self.root, path, ratio))
    }

    /// Shows `panel` in a new pane below the last pane of the tree.
    ///
    /// # Errors
    ///
    /// `DuplicatePanel` when it is already shown.
    pub fn open_panel(&mut self, panel: PanelId) -> Result<(), LayoutError> {
        let last = panels_in_order(&self.root).last().copied().ok_or(LayoutError::NoSuchPanel(panel))?;
        self.split(last, Axis::Vertical, panel)
    }

    /// Removes the whole pane of `panel`; its sibling takes the space.
    ///
    /// # Errors
    ///
    /// `LastPane` for the only pane, `NoSuchPanel` when it is not shown.
    pub fn close_pane(&mut self, panel: PanelId) -> Result<(), LayoutError> {
        self.apply(collapse(&self.root, panel))
    }

    /// Replaces the tree with the TERM0 default.
    pub fn reset(&mut self) {
        self.root = default_layout().root;
        self.active.clear();
    }

    /// Runs a palette command.
    ///
    /// # Errors
    ///
    /// Whatever the edit refuses.
    pub fn command(&mut self, command: LayoutCommand) -> Result<(), LayoutError> {
        match command {
            LayoutCommand::Reset => {
                self.reset();
                Ok(())
            }
            LayoutCommand::Toggle(panel) if contains(&self.root, panel) => self.close_pane(panel),
            LayoutCommand::Toggle(panel) => self.open_panel(panel),
        }
    }

    /// Chooses the tab shown highlighted in a pane. An unknown tab is ignored.
    pub fn select_tab(&mut self, panel: PanelId, tab: &str) {
        if tabs_of(&self.root, panel).is_some_and(|tabs| tabs.iter().any(|t| t == tab)) {
            self.active.retain(|(p, _)| *p != panel);
            self.active.push((panel, tab.to_owned()));
        }
    }

    /// The tab highlighted in the pane of `panel`: the chosen one, else the first.
    #[must_use]
    pub fn active_tab(&self, panel: PanelId) -> Option<String> {
        let tabs = tabs_of(&self.root, panel)?;
        let chosen = self.active.iter().find(|(p, _)| *p == panel).map(|(_, t)| t.clone());
        chosen.filter(|t| tabs.contains(t)).or_else(|| tabs.into_iter().next())
    }

    /// The tabs of the pane showing `panel` (the default tab when its list is empty); empty when not shown.
    #[must_use]
    pub fn root_tabs(&self, panel: PanelId) -> Vec<String> {
        tabs_of(&self.root, panel).unwrap_or_default()
    }

    /// Notes that the current tree is being sent to the server and returns it.
    pub fn begin_persist(&mut self) -> LayoutState {
        self.pending += 1;
        self.layout()
    }

    /// The server accepted a save and returned its layout.
    pub fn finish_ok(&mut self, stored: &LayoutState) {
        self.pending = self.pending.saturating_sub(1);
        self.sync(stored);
    }

    /// The server refused a save: once no save is in flight the screen goes back to the last accepted tree.
    pub fn finish_err(&mut self) {
        self.pending = self.pending.saturating_sub(1);
        if self.pending == 0 {
            self.root = self.confirmed.clone();
        }
    }

    /// The stored layout changed outside the host (settings reload). The screen follows unless a save is in flight.
    pub fn sync(&mut self, stored: &LayoutState) {
        self.confirmed = stored.root.clone();
        if self.pending == 0 {
            self.root = stored.root.clone();
        }
    }
}

/// The panels of the tree, first child before second.
#[must_use]
pub fn panels_in_order(node: &LayoutNode) -> Vec<PanelId> {
    match node {
        LayoutNode::Pane { panel, .. } => vec![*panel],
        LayoutNode::Split { a, b, .. } => {
            let mut all = panels_in_order(a);
            all.extend(panels_in_order(b));
            all
        }
    }
}

/// The panels no pane shows.
#[must_use]
pub fn hidden_panels(node: &LayoutNode) -> Vec<PanelId> {
    ALL_PANELS.into_iter().filter(|p| !contains(node, *p)).collect()
}

/// The ratio of the split at `path`.
#[must_use]
pub fn ratio_at(node: &LayoutNode, path: &[Side]) -> Option<f32> {
    match (node, path.split_first()) {
        (LayoutNode::Split { ratio, .. }, None) => Some(*ratio),
        (LayoutNode::Split { a, .. }, Some((Side::A, rest))) => ratio_at(a, rest),
        (LayoutNode::Split { b, .. }, Some((Side::B, rest))) => ratio_at(b, rest),
        (LayoutNode::Pane { .. }, _) => None,
    }
}

/// The name a pane's `data-panel` attribute carries (the panel's default tab name).
#[must_use]
pub fn panel_name(panel: PanelId) -> &'static str {
    super::tree::default_tab(panel)
}

/// The panel named by `panel_name`.
#[must_use]
pub fn parse_panel(name: &str) -> Option<PanelId> {
    ALL_PANELS.into_iter().find(|p| panel_name(*p) == name)
}

/// The English label of a panel for headings and menus.
#[must_use]
pub fn panel_label(panel: PanelId) -> &'static str {
    match panel {
        PanelId::Sessions => "Sessions",
        PanelId::Projects => "Projects",
        PanelId::Terminal => "Terminal",
        PanelId::Files => "Files",
        PanelId::Diff => "Diff",
        PanelId::Logs => "Logs",
        PanelId::Settings => "Settings",
    }
}

/// The tree with every ratio set to 0.5 and every tab list emptied: it changes only when a pane or split appears
/// or disappears, so the host remounts panels only then, not on a drag or a tab edit.
#[must_use]
pub fn skeleton(node: &LayoutNode) -> LayoutNode {
    match node {
        LayoutNode::Pane { panel, .. } => LayoutNode::Pane { panel: *panel, tabs: Vec::new() },
        LayoutNode::Split { axis, a, b, .. } => {
            LayoutNode::Split { axis: *axis, ratio: 0.5, a: Box::new(skeleton(a)), b: Box::new(skeleton(b)) }
        }
    }
}
