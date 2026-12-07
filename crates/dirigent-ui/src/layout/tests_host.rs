//! Tests of the host state, the tab drop maths and the splitter pointer maths (TERM15 items 1, 3 and 6).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{Axis, LayoutNode, LayoutState, PanelId};

use super::dock::{DropTarget, KeyMove, Rect, apply_drop, drop_attr, drop_target, is_drag, keyboard_move};
use super::persist::layout_patch;
use super::split::{percent, ratio_from_pointer};
use super::state::{HostState, LayoutCommand, default_layout, hidden_panels, panels_in_order, skeleton};
use super::tree::{LayoutError, Side, validate};

fn pane(panel: PanelId) -> LayoutNode {
    LayoutNode::Pane { panel, tabs: Vec::new() }
}

/// What `ResetLayout` produces is the TERM0 default.
#[test]
fn reset_layout_is_the_term0_default() {
    assert_eq!(default_layout(), LayoutState::default());
    let mut host = HostState::new(&default_layout());
    host.close_pane(PanelId::Terminal).expect("close");
    assert_eq!(host.root, pane(PanelId::Sessions));
    host.command(LayoutCommand::Reset).expect("reset");
    assert_eq!(host.layout(), LayoutState::default());
    let LayoutNode::Split { axis, ratio, a, b } = &host.root else { panic!("not a split") };
    assert_eq!((*axis, *ratio), (Axis::Horizontal, 0.25));
    assert_eq!((&**a, &**b), (&pane(PanelId::Sessions), &pane(PanelId::Terminal)));
}

/// A scripted sequence of split, move, close and `set_ratio` ends in a valid tree.
#[test]
fn scripted_edits_end_in_a_valid_tree() {
    let mut host = HostState::new(&default_layout());
    host.split(PanelId::Terminal, Axis::Vertical, PanelId::Logs).expect("split");
    host.split(PanelId::Sessions, Axis::Vertical, PanelId::Files).expect("split 2");
    assert_eq!(validate(&host.root), Ok(()));
    host.move_tab(PanelId::Logs, "logs", PanelId::Terminal, 1).expect("move");
    assert!(!panels_in_order(&host.root).contains(&PanelId::Logs));
    host.set_ratio(&[], 0.6).expect("ratio");
    host.set_ratio(&[Side::A], 0.3).expect("inner ratio");
    assert_eq!(super::state::ratio_at(&host.root, &[Side::A]), Some(0.3));
    host.close_tab(PanelId::Terminal, "terminal").expect("close");
    assert_eq!(host.root_tabs(PanelId::Terminal), vec!["logs".to_owned()]);
    host.close_tab(PanelId::Terminal, "logs").expect("close last tab");
    assert_eq!(panels_in_order(&host.root), vec![PanelId::Sessions, PanelId::Files]);
    assert_eq!(validate(&host.root), Ok(()));
}

/// A refused edit leaves the tree as it was.
#[test]
fn a_refused_edit_changes_nothing() {
    let mut host = HostState::new(&default_layout());
    let before = host.root.clone();
    assert_eq!(host.set_ratio(&[], 0.95), Err(LayoutError::Ratio(0.95)));
    assert_eq!(
        host.split(PanelId::Terminal, Axis::Vertical, PanelId::Sessions),
        Err(LayoutError::DuplicatePanel(PanelId::Sessions))
    );
    assert_eq!(host.close_tab(PanelId::Logs, "logs"), Err(LayoutError::NoSuchPanel(PanelId::Logs)));
    assert_eq!(host.root, before);
}

/// Toggle shows a hidden panel and hides a shown one; the last pane cannot be hidden.
#[test]
fn toggle_opens_and_closes_panes() {
    let mut host = HostState::new(&default_layout());
    host.command(LayoutCommand::Toggle(PanelId::Logs)).expect("open");
    assert!(panels_in_order(&host.root).contains(&PanelId::Logs));
    host.command(LayoutCommand::Toggle(PanelId::Logs)).expect("close");
    assert!(hidden_panels(&host.root).contains(&PanelId::Logs));
    host.command(LayoutCommand::Toggle(PanelId::Terminal)).expect("close terminal");
    assert_eq!(host.command(LayoutCommand::Toggle(PanelId::Sessions)), Err(LayoutError::LastPane));
}

/// A rejected save puts the screen back on the last accepted tree; an accepted one becomes the new base.
#[test]
fn a_server_rejection_reverts_the_layout() {
    let mut host = HostState::new(&default_layout());
    host.set_ratio(&[], 0.4).expect("ratio");
    let sent = host.begin_persist();
    assert_eq!(super::state::ratio_at(&sent.root, &[]), Some(0.4));
    host.finish_err();
    assert_eq!(host.layout(), default_layout());
    host.set_ratio(&[], 0.4).expect("ratio");
    let sent = host.begin_persist();
    host.finish_ok(&sent);
    host.set_ratio(&[], 0.5).expect("ratio");
    host.begin_persist();
    host.finish_err();
    assert_eq!(super::state::ratio_at(&host.root, &[]), Some(0.4));
}

/// A settings reload does not overwrite an edit that is still being saved.
#[test]
fn sync_waits_for_saves_in_flight() {
    let mut host = HostState::new(&default_layout());
    host.set_ratio(&[], 0.7).expect("ratio");
    host.begin_persist();
    host.sync(&default_layout());
    assert_eq!(super::state::ratio_at(&host.root, &[]), Some(0.7));
}

/// Acceptance 5: the source tree defines `toggle_panel` or `TogglePanel` exactly once. The needles are built at run
/// time so this file does not match itself.
#[test]
fn toggle_panel_has_one_definition_in_the_source_tree() {
    fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    let needles = [concat!("fn ", "toggle_panel("), concat!("fn ", "TogglePanel(")];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    let count: usize = files
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            needles.iter().map(|needle| text.matches(needle).count()).sum::<usize>()
        })
        .sum();
    assert_eq!(count, 1, "expected exactly one definition of toggle_panel or TogglePanel");
}

/// The patch is `{layout: <LayoutState>}`.
#[test]
fn the_patch_wraps_the_layout() {
    let patch = layout_patch(&default_layout()).expect("patch");
    let back: LayoutState = serde_json::from_value(patch["layout"].clone()).expect("round trip");
    assert_eq!(back, default_layout());
    assert_eq!(patch.as_object().map(serde_json::Map::len), Some(1));
}

/// The skeleton ignores ratios and tab lists, so a drag does not remount panels.
#[test]
fn skeleton_ignores_ratios_and_tabs() {
    let mut host = HostState::new(&default_layout());
    let before = skeleton(&host.root);
    host.set_ratio(&[], 0.7).expect("ratio");
    host.move_tab(PanelId::Terminal, "terminal", PanelId::Terminal, 0).expect("reorder");
    assert_eq!(skeleton(&host.root), before);
    host.split(PanelId::Terminal, Axis::Vertical, PanelId::Logs).expect("split");
    assert_ne!(skeleton(&host.root), before);
}

fn rect() -> Rect {
    Rect { x: 100.0, y: 0.0, w: 400.0, h: 300.0 }
}

/// The drop target: tab strip index, centre, and the four edges (mirrored for right-to-left).
#[test]
fn drop_target_finds_strip_centre_and_edges() {
    let mids = [150.0, 250.0];
    let t = |p, rtl| drop_target(PanelId::Terminal, rect(), 30.0, &mids, p, rtl);
    assert_eq!(t((120.0, 10.0), false), Some(DropTarget::Tabs { panel: PanelId::Terminal, index: 0 }));
    assert_eq!(t((200.0, 10.0), false), Some(DropTarget::Tabs { panel: PanelId::Terminal, index: 1 }));
    assert_eq!(t((400.0, 10.0), false), Some(DropTarget::Tabs { panel: PanelId::Terminal, index: 2 }));
    assert_eq!(t((400.0, 10.0), true), Some(DropTarget::Tabs { panel: PanelId::Terminal, index: 0 }));
    assert_eq!(t((300.0, 165.0), false), Some(DropTarget::Center { panel: PanelId::Terminal }));
    let edge = |axis, first| Some(DropTarget::Edge { panel: PanelId::Terminal, axis, first });
    assert_eq!(t((105.0, 165.0), false), edge(Axis::Horizontal, true));
    assert_eq!(t((105.0, 165.0), true), edge(Axis::Horizontal, false));
    assert_eq!(t((495.0, 165.0), false), edge(Axis::Horizontal, false));
    assert_eq!(t((300.0, 35.0), false), edge(Axis::Vertical, true));
    assert_eq!(t((300.0, 295.0), false), edge(Axis::Vertical, false));
    assert_eq!(t((50.0, 165.0), false), None);
    assert_eq!(t((300.0, 400.0), false), None);
}

/// Dropping on a pane's edge moves the whole pane next to the target; a centre drop adds the tab to the target pane.
#[test]
fn drops_rearrange_the_tree() {
    let root = LayoutState::default().root;
    let moved = apply_drop(
        &root,
        PanelId::Sessions,
        "sessions",
        DropTarget::Edge { panel: PanelId::Terminal, axis: Axis::Vertical, first: false },
    )
    .expect("edge drop");
    assert_eq!(
        moved,
        LayoutNode::Split {
            axis: Axis::Vertical,
            ratio: 0.5,
            a: Box::new(LayoutNode::Pane { panel: PanelId::Terminal, tabs: vec!["terminal".to_owned()] }),
            b: Box::new(LayoutNode::Pane { panel: PanelId::Sessions, tabs: vec!["sessions".to_owned()] }),
        }
    );
    let merged =
        apply_drop(&root, PanelId::Sessions, "sessions", DropTarget::Center { panel: PanelId::Terminal })
            .expect("centre drop");
    assert_eq!(
        merged,
        LayoutNode::Pane {
            panel: PanelId::Terminal,
            tabs: vec!["terminal".to_owned(), "sessions".to_owned()]
        }
    );
    let same = apply_drop(
        &root,
        PanelId::Sessions,
        "sessions",
        DropTarget::Edge { panel: PanelId::Sessions, axis: Axis::Horizontal, first: true },
    );
    assert_eq!(same, Ok(root));
}

/// Press travel under 4 px is a click; at 4 px it is a drag.
#[test]
fn a_press_becomes_a_drag_at_four_pixels() {
    assert!(!is_drag(2.0, 2.0));
    assert!(is_drag(4.0, 0.0));
}

/// Alt+Arrow reorders inside a pane; with Shift the tab goes to the neighbouring pane.
#[test]
fn keyboard_moves_tabs() {
    let root = LayoutState::default().root;
    let m = |panel, at, key, shift| keyboard_move(&root, panel, at, key, shift);
    assert_eq!(m(PanelId::Terminal, (0, 2), "ArrowRight", false), Some(KeyMove::Reorder(1)));
    assert_eq!(m(PanelId::Terminal, (0, 2), "ArrowLeft", false), None);
    assert_eq!(m(PanelId::Terminal, (1, 2), "ArrowRight", false), None);
    assert_eq!(m(PanelId::Terminal, (0, 1), "ArrowLeft", true), Some(KeyMove::ToPane(PanelId::Sessions)));
    assert_eq!(m(PanelId::Terminal, (0, 1), "ArrowRight", true), None);
    assert_eq!(m(PanelId::Terminal, (0, 1), "Enter", false), None);
}

/// The hover attribute names only the hovered pane.
#[test]
fn drop_attr_marks_the_hovered_pane() {
    let hover = Some(DropTarget::Edge { panel: PanelId::Logs, axis: Axis::Horizontal, first: true });
    assert_eq!(drop_attr(hover, PanelId::Logs), "edge-inline-start");
    assert_eq!(drop_attr(hover, PanelId::Files), "");
    assert_eq!(drop_attr(None, PanelId::Logs), "");
}

/// The pointer maths clamps to the range and mirrors for right-to-left.
#[test]
fn pointer_ratio_is_clamped_and_mirrored() {
    assert_eq!(ratio_from_pointer(300.0, 100.0, 400.0, false), Some(0.5));
    assert_eq!(ratio_from_pointer(0.0, 100.0, 400.0, false), Some(0.1));
    assert_eq!(ratio_from_pointer(900.0, 100.0, 400.0, false), Some(0.9));
    assert_eq!(ratio_from_pointer(200.0, 100.0, 400.0, true), Some(0.75));
    assert_eq!(ratio_from_pointer(200.0, 100.0, 0.0, false), None);
    assert_eq!(ratio_from_pointer(f64::NAN, 100.0, 400.0, false), None);
    assert_eq!(percent(0.52), 52);
}
