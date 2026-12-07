//! Unit tests of the pure layout operations (acceptance tests 1 to 4 and 6 of TERM15).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{Axis, LayoutNode, LayoutState, PanelId};

use super::split::key_step;
use super::tree::{LayoutError, Side, check_depth, close_tab, set_ratio, split_pane, validate};

fn pane(panel: PanelId) -> LayoutNode {
    LayoutNode::Pane { panel, tabs: Vec::new() }
}

/// Test 1: splitting the default tree's `Terminal` pane vertically puts the new `Logs` pane in the second child.
#[test]
fn split_default_terminal_vertically_puts_logs_second() {
    let root = LayoutState::default().root;
    let next = split_pane(&root, PanelId::Terminal, Axis::Vertical, PanelId::Logs).expect("split");
    let LayoutNode::Split { a, b, .. } = &next else { panic!("root is not a split") };
    assert_eq!(**a, pane(PanelId::Sessions));
    let LayoutNode::Split { axis, a: ta, b: tb, ratio } = &**b else { panic!("terminal side is not split") };
    assert_eq!(*axis, Axis::Vertical);
    assert_eq!(*ratio, 0.5);
    assert_eq!(**ta, LayoutNode::Pane { panel: PanelId::Terminal, tabs: Vec::new() });
    assert_eq!(**tb, pane(PanelId::Logs));
}

/// Test 2: `set_ratio` on the root rejects 0.05 and accepts both boundaries.
#[test]
fn set_ratio_clamps_to_the_range() {
    let root = LayoutState::default().root;
    assert_eq!(set_ratio(&root, &[], 0.05), Err(LayoutError::Ratio(0.05)));
    assert!(set_ratio(&root, &[], 0.1).is_ok());
    assert!(set_ratio(&root, &[], 0.9).is_ok());
    assert!(set_ratio(&root, &[], f32::NAN).is_err());
}

/// Test 2b: the ratio reaches the split named by the path.
#[test]
fn set_ratio_follows_the_path() {
    let root = LayoutState::default().root;
    let nested = split_pane(&root, PanelId::Terminal, Axis::Vertical, PanelId::Logs).expect("split");
    let changed = set_ratio(&nested, &[Side::B], 0.7).expect("ratio");
    let LayoutNode::Split { ratio, b, .. } = &changed else { panic!() };
    assert_eq!(*ratio, 0.25);
    let LayoutNode::Split { ratio: inner, .. } = &**b else { panic!() };
    assert_eq!(*inner, 0.7);
}

/// Test 3: closing the only tab of the `Terminal` pane collapses the root to the `Sessions` pane.
#[test]
fn closing_the_last_terminal_tab_collapses_the_split() {
    let root = LayoutState::default().root;
    let next = close_tab(&root, PanelId::Terminal, "terminal").expect("close");
    assert_eq!(next, pane(PanelId::Sessions));
}

/// Test 3b: closing a tab of a pane with two tabs keeps the pane.
#[test]
fn closing_one_of_two_tabs_keeps_the_pane() {
    let root = LayoutNode::Pane { panel: PanelId::Terminal, tabs: vec!["one".to_owned(), "two".to_owned()] };
    let next = close_tab(&root, PanelId::Terminal, "one").expect("close");
    assert_eq!(next, LayoutNode::Pane { panel: PanelId::Terminal, tabs: vec!["two".to_owned()] });
}

/// Test 4: a tree with `Terminal` twice is refused with `DuplicatePanel`.
#[test]
fn validate_rejects_a_duplicate_panel() {
    let root = split_pane(&LayoutState::default().root, PanelId::Sessions, Axis::Vertical, PanelId::Terminal);
    assert_eq!(root, Err(LayoutError::DuplicatePanel(PanelId::Terminal)));
    let dup = LayoutNode::Split {
        axis: Axis::Horizontal,
        ratio: 0.5,
        a: Box::new(pane(PanelId::Terminal)),
        b: Box::new(pane(PanelId::Terminal)),
    };
    assert_eq!(validate(&dup), Err(LayoutError::DuplicatePanel(PanelId::Terminal)));
}

/// Test 4b: a depth-13 tree with repeated panels reports `DuplicatePanel` (spec test 4); the depth rule stands on its own;
/// a 7-pane unique chain is accepted.
#[test]
fn validate_limits_depth() {
    let mut deep = pane(PanelId::Sessions);
    for _ in 0..12 {
        deep = LayoutNode::Split {
            axis: Axis::Horizontal,
            ratio: 0.5,
            a: Box::new(deep),
            b: Box::new(pane(PanelId::Logs)),
        };
    }
    assert_eq!(validate(&deep), Err(LayoutError::DuplicatePanel(PanelId::Logs)));
    assert_eq!(check_depth(&deep), Err(LayoutError::TooDeep(13)));
    let all = [
        PanelId::Sessions,
        PanelId::Projects,
        PanelId::Terminal,
        PanelId::Files,
        PanelId::Diff,
        PanelId::Logs,
        PanelId::Settings,
    ];
    let mut chain = pane(all[0]);
    for panel in &all[1..] {
        chain = LayoutNode::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(chain),
            b: Box::new(pane(*panel)),
        };
    }
    assert_eq!(validate(&chain), Ok(()));
}

/// Test 6: Right on a splitter at 0.5 gives 0.52; Shift-Right gives 0.6; Left and Shift-Left move back.
#[test]
fn arrow_keys_move_the_splitter() {
    assert_eq!(key_step(0.5, "ArrowRight", false), Some(0.52));
    assert_eq!(key_step(0.5, "ArrowRight", true), Some(0.6));
    assert_eq!(key_step(0.5, "ArrowLeft", false), Some(0.48));
    assert_eq!(key_step(0.5, "ArrowLeft", true), Some(0.4));
    assert_eq!(key_step(0.5, "Enter", false), None);
}

/// The keyboard step never leaves the range.
#[test]
fn arrow_keys_clamp_at_the_range_edges() {
    assert_eq!(key_step(0.88, "ArrowRight", true), Some(0.9));
    assert_eq!(key_step(0.12, "ArrowLeft", true), Some(0.1));
}
