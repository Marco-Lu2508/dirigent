//! Pure operations on the dock layout tree (`dirigent_types::LayoutNode`). No Leptos here: every function takes a
//! tree and returns a new tree, so the operations are native-testable.
//!
//! A pane with an empty `tabs` list shows the panel's own default tab, named by `default_tab`. Editing a pane
//! materialises that default into the list.

use dirigent_types::{Axis, LayoutNode, PanelId};

/// Deepest tree `validate` accepts. A single pane has depth 1.
pub const MAX_DEPTH: usize = 12;

/// Which child of a split a path step goes to: `A` is the left or top child, `B` the right or bottom child.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The first child.
    A,
    /// The second child.
    B,
}

/// Why a tree operation was refused.
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutError {
    /// A split ratio outside 0.1..=0.9 (or not finite).
    Ratio(f32),
    /// The same panel appears in two panes.
    DuplicatePanel(PanelId),
    /// The tree is deeper than `MAX_DEPTH`; carries the depth found.
    TooDeep(usize),
    /// No pane shows this panel.
    NoSuchPanel(PanelId),
    /// The pane has no tab with this name.
    NoSuchTab(String),
    /// The target pane already has a tab with this name.
    DuplicateTab(String),
    /// The path does not lead to a split.
    NotASplit,
    /// The only remaining pane cannot be closed.
    LastPane,
}

impl std::fmt::Display for LayoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ratio(r) => write!(f, "split ratio {r} is outside 0.1 to 0.9"),
            Self::DuplicatePanel(p) => write!(f, "panel {p:?} is already shown"),
            Self::TooDeep(d) => write!(f, "layout is {d} levels deep (at most {MAX_DEPTH})"),
            Self::NoSuchPanel(p) => write!(f, "no pane shows panel {p:?}"),
            Self::NoSuchTab(t) => write!(f, "no tab named {t:?} in that pane"),
            Self::DuplicateTab(t) => write!(f, "that pane already has a tab named {t:?}"),
            Self::NotASplit => write!(f, "that path does not lead to a split"),
            Self::LastPane => write!(f, "the last pane cannot be closed"),
        }
    }
}

/// The tab name a pane shows when its `tabs` list is empty.
#[must_use]
pub fn default_tab(panel: PanelId) -> &'static str {
    match panel {
        PanelId::Sessions => "sessions",
        PanelId::Projects => "projects",
        PanelId::Terminal => "terminal",
        PanelId::Files => "files",
        PanelId::Diff => "diff",
        PanelId::Logs => "logs",
        PanelId::Settings => "settings",
    }
}

/// The tabs a pane shows: its list, or the panel's default tab when the list is empty.
fn effective_tabs(panel: PanelId, tabs: &[String]) -> Vec<String> {
    if tabs.is_empty() { vec![default_tab(panel).to_owned()] } else { tabs.to_vec() }
}

/// Whether the panel is shown by some pane of the tree.
#[must_use]
pub fn contains(node: &LayoutNode, panel: PanelId) -> bool {
    match node {
        LayoutNode::Pane { panel: p, .. } => *p == panel,
        LayoutNode::Split { a, b, .. } => contains(a, panel) || contains(b, panel),
    }
}

/// The tabs of the pane showing `panel`, with the default tab filled in.
pub(super) fn tabs_of(node: &LayoutNode, panel: PanelId) -> Option<Vec<String>> {
    match node {
        LayoutNode::Pane { panel: p, tabs } if *p == panel => Some(effective_tabs(panel, tabs)),
        LayoutNode::Pane { .. } => None,
        LayoutNode::Split { a, b, .. } => tabs_of(a, panel).or_else(|| tabs_of(b, panel)),
    }
}

/// Rebuilds the tree with the pane showing `panel` replaced by `f(pane)`; `None` when no pane shows it.
pub(super) fn replace_pane(
    node: &LayoutNode,
    panel: PanelId,
    f: &dyn Fn() -> LayoutNode,
) -> Option<LayoutNode> {
    match node {
        LayoutNode::Pane { panel: p, .. } if *p == panel => Some(f()),
        LayoutNode::Pane { .. } => None,
        LayoutNode::Split { axis, ratio, a, b } => {
            if let Some(a2) = replace_pane(a, panel, f) {
                Some(split(*axis, *ratio, a2, (**b).clone()))
            } else {
                replace_pane(b, panel, f).map(|b2| split(*axis, *ratio, (**a).clone(), b2))
            }
        }
    }
}

/// Removes the pane showing `panel`; its sibling takes the place of the split. `None` when not found.
pub(super) fn remove_pane(node: &LayoutNode, panel: PanelId) -> Option<LayoutNode> {
    let LayoutNode::Split { axis, ratio, a, b } = node else {
        return None;
    };
    if is_pane(a, panel) {
        return Some((**b).clone());
    }
    if is_pane(b, panel) {
        return Some((**a).clone());
    }
    if let Some(a2) = remove_pane(a, panel) {
        return Some(split(*axis, *ratio, a2, (**b).clone()));
    }
    remove_pane(b, panel).map(|b2| split(*axis, *ratio, (**a).clone(), b2))
}

fn is_pane(node: &LayoutNode, panel: PanelId) -> bool {
    matches!(node, LayoutNode::Pane { panel: p, .. } if *p == panel)
}

pub(super) fn split(axis: Axis, ratio: f32, a: LayoutNode, b: LayoutNode) -> LayoutNode {
    LayoutNode::Split { axis, ratio, a: Box::new(a), b: Box::new(b) }
}

pub(super) fn pane(panel: PanelId, tabs: Vec<String>) -> LayoutNode {
    LayoutNode::Pane { panel, tabs }
}

/// Splits the pane showing `target` along `axis` and shows `panel` in the new second child (ratio 0.5).
///
/// # Errors
///
/// `NoSuchPanel` when no pane shows `target`; `DuplicatePanel` when `panel` is already shown.
pub fn split_pane(
    root: &LayoutNode,
    target: PanelId,
    axis: Axis,
    panel: PanelId,
) -> Result<LayoutNode, LayoutError> {
    if contains(root, panel) {
        return Err(LayoutError::DuplicatePanel(panel));
    }
    replace_pane(root, target, &|| {
        let kept = LayoutNode::Pane { panel: target, tabs: Vec::new() };
        split(axis, 0.5, kept, pane(panel, Vec::new()))
    })
    .ok_or(LayoutError::NoSuchPanel(target))
}

/// Closes the tab `tab` of the pane showing `panel`. A pane whose last tab closes collapses into its sibling.
///
/// # Errors
///
/// `NoSuchPanel`, `NoSuchTab`, or `LastPane` when the closing pane is the whole tree.
pub fn close_tab(root: &LayoutNode, panel: PanelId, tab: &str) -> Result<LayoutNode, LayoutError> {
    let tabs = tabs_of(root, panel).ok_or(LayoutError::NoSuchPanel(panel))?;
    if !tabs.iter().any(|t| t == tab) {
        return Err(LayoutError::NoSuchTab(tab.to_owned()));
    }
    if tabs.len() == 1 {
        return collapse(root, panel);
    }
    let rest: Vec<String> = tabs.into_iter().filter(|t| t != tab).collect();
    replace_pane(root, panel, &|| pane(panel, rest.clone())).ok_or(LayoutError::NoSuchPanel(panel))
}

pub(super) fn collapse(root: &LayoutNode, panel: PanelId) -> Result<LayoutNode, LayoutError> {
    if is_pane(root, panel) {
        return Err(LayoutError::LastPane);
    }
    remove_pane(root, panel).ok_or(LayoutError::NoSuchPanel(panel))
}

/// Moves the tab `tab` from the pane showing `from` into the pane showing `to`, at `index` (clamped to the end).
/// When `from == to` the tab is reordered inside its pane. A source pane left without tabs collapses.
///
/// # Errors
///
/// `NoSuchPanel` or `NoSuchTab` when the source or target is missing; `DuplicateTab` when the target pane already
/// has a tab of that name.
pub fn move_tab(
    root: &LayoutNode,
    from: PanelId,
    tab: &str,
    to: PanelId,
    index: usize,
) -> Result<LayoutNode, LayoutError> {
    let from_tabs = tabs_of(root, from).ok_or(LayoutError::NoSuchPanel(from))?;
    let to_tabs = tabs_of(root, to).ok_or(LayoutError::NoSuchPanel(to))?;
    if !from_tabs.iter().any(|t| t == tab) {
        return Err(LayoutError::NoSuchTab(tab.to_owned()));
    }
    let rest: Vec<String> = from_tabs.into_iter().filter(|t| t != tab).collect();
    if from == to {
        let mut tabs = rest;
        tabs.insert(index.min(tabs.len()), tab.to_owned());
        return replace_pane(root, from, &|| pane(from, tabs.clone())).ok_or(LayoutError::NoSuchPanel(from));
    }
    if to_tabs.iter().any(|t| t == tab) {
        return Err(LayoutError::DuplicateTab(tab.to_owned()));
    }
    let without_source = if rest.is_empty() {
        remove_pane(root, from).ok_or(LayoutError::NoSuchPanel(from))?
    } else {
        replace_pane(root, from, &|| pane(from, rest.clone())).ok_or(LayoutError::NoSuchPanel(from))?
    };
    let mut target = to_tabs;
    target.insert(index.min(target.len()), tab.to_owned());
    replace_pane(&without_source, to, &|| pane(to, target.clone())).ok_or(LayoutError::NoSuchPanel(to))
}

/// Sets the ratio of the split reached by `path` (a list of child steps from the root; empty is the root).
///
/// # Errors
///
/// `Ratio` when `ratio` is not finite or outside 0.1..=0.9; `NotASplit` when the path ends at a pane.
pub fn set_ratio(root: &LayoutNode, path: &[Side], ratio: f32) -> Result<LayoutNode, LayoutError> {
    if !ratio.is_finite() || !(0.1..=0.9).contains(&ratio) {
        return Err(LayoutError::Ratio(ratio));
    }
    set_at(root, path, ratio).ok_or(LayoutError::NotASplit)
}

fn set_at(node: &LayoutNode, path: &[Side], ratio: f32) -> Option<LayoutNode> {
    match (node, path.split_first()) {
        (LayoutNode::Split { axis, a, b, .. }, None) => {
            Some(split(*axis, ratio, (**a).clone(), (**b).clone()))
        }
        (LayoutNode::Split { axis, ratio: r, a, b }, Some((Side::A, rest))) => {
            set_at(a, rest, ratio).map(|a2| split(*axis, *r, a2, (**b).clone()))
        }
        (LayoutNode::Split { axis, ratio: r, a, b }, Some((Side::B, rest))) => {
            set_at(b, rest, ratio).map(|b2| split(*axis, *r, (**a).clone(), b2))
        }
        (LayoutNode::Pane { .. }, _) => None,
    }
}

/// Checks a stored or received layout: unique panels, depth at most `MAX_DEPTH`, every ratio in 0.1..=0.9.
/// Duplicates are checked first, so a deep tree that also repeats a panel reports `DuplicatePanel` (the spec's
/// test 4). With seven `PanelId` values a duplicate-free tree is never deeper than seven, so the depth rule is a
/// guard that `check_depth` states on its own.
/// A tree always has at least one pane (`LayoutNode` has no empty variant), so that rule holds by construction.
///
/// # Errors
///
/// The first `DuplicatePanel`, `TooDeep` or `Ratio` found.
pub fn validate(root: &LayoutNode) -> Result<(), LayoutError> {
    let mut seen = Vec::new();
    check_panels(root, &mut seen)?;
    check_depth(root)?;
    check_ratios(root)
}

/// Refuses a tree deeper than `MAX_DEPTH`.
///
/// # Errors
///
/// `TooDeep` with the depth found.
pub fn check_depth(root: &LayoutNode) -> Result<(), LayoutError> {
    let depth = depth_of(root);
    if depth > MAX_DEPTH { Err(LayoutError::TooDeep(depth)) } else { Ok(()) }
}

fn check_panels(node: &LayoutNode, seen: &mut Vec<PanelId>) -> Result<(), LayoutError> {
    match node {
        LayoutNode::Pane { panel, .. } => {
            if seen.contains(panel) {
                return Err(LayoutError::DuplicatePanel(*panel));
            }
            seen.push(*panel);
            Ok(())
        }
        LayoutNode::Split { a, b, .. } => {
            check_panels(a, seen)?;
            check_panels(b, seen)
        }
    }
}

fn depth_of(node: &LayoutNode) -> usize {
    match node {
        LayoutNode::Pane { .. } => 1,
        LayoutNode::Split { a, b, .. } => 1 + depth_of(a).max(depth_of(b)),
    }
}

fn check_ratios(node: &LayoutNode) -> Result<(), LayoutError> {
    match node {
        LayoutNode::Pane { .. } => Ok(()),
        LayoutNode::Split { ratio, a, b, .. } => {
            if !ratio.is_finite() || !(0.1..=0.9).contains(ratio) {
                return Err(LayoutError::Ratio(*ratio));
            }
            check_ratios(a)?;
            check_ratios(b)
        }
    }
}
