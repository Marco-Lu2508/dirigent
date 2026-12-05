//! The dock layout: a binary tree of panels, stored in `Settings.layout` (P2 decision D9). Split ratios are fractions
//! of the split's space and are checked to lie in 0.1..=0.9 by `Settings::validate`.

use serde::{Deserialize, Serialize};

/// Direction of a split: `Horizontal` puts `a` left of `b`, `Vertical` puts `a` above `b`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Children side by side.
    #[default]
    Horizontal,
    /// Children stacked.
    Vertical,
}

/// A panel of the dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelId {
    /// The list of sessions.
    Sessions,
    /// The list of projects.
    Projects,
    /// Terminals of the current session.
    Terminal,
    /// The file browser.
    Files,
    /// The diff view.
    Diff,
    /// The log viewer.
    Logs,
    /// The settings panel.
    Settings,
}

/// One node of the layout tree.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutNode {
    /// Two children split along `axis`; `ratio` is the share of `a`, 0.1 to 0.9.
    Split {
        /// Direction of the split.
        axis: Axis,
        /// Share of the space given to `a`.
        ratio: f32,
        /// First child: left or top.
        a: Box<LayoutNode>,
        /// Second child: right or bottom.
        b: Box<LayoutNode>,
    },
    /// One panel with the names of its tabs.
    Pane {
        /// The panel shown.
        panel: PanelId,
        /// Tab names of the pane; empty for the panel's own default.
        tabs: Vec<String>,
    },
}

// `ratio` is an `f32`, so the derive cannot provide `Eq`; `Settings` needs it. Every stored layout has passed
// `Settings::validate`, which refuses NaN and any ratio outside 0.1..=0.9, so equality is reflexive for stored values.
impl Eq for LayoutNode {}

/// The dock layout as stored in `Settings.layout`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "snake_case")]
pub struct LayoutState {
    /// Root of the layout tree.
    pub root: LayoutNode,
}

impl Default for LayoutState {
    /// A horizontal split with the sessions list on the left (ratio 0.25) and the terminal on the right.
    fn default() -> Self {
        Self {
            root: LayoutNode::Split {
                axis: Axis::Horizontal,
                ratio: 0.25,
                a: Box::new(LayoutNode::Pane { panel: PanelId::Sessions, tabs: Vec::new() }),
                b: Box::new(LayoutNode::Pane { panel: PanelId::Terminal, tabs: Vec::new() }),
            },
        }
    }
}
