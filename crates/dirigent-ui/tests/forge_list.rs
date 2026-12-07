//! Native tests of the forge list choices (UIW1): the project of "Create task", the scroll throttle and the scroll offset.
//! The module is included by path, as `forge_ui.rs` includes its own.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/forge/select.rs"]
mod select;

use dirigent_types::ProjectId;
use select::{SCROLL_STEP_PX, scroll_px, selected_project, should_update};

fn project(name: &str) -> ProjectId {
    ProjectId::new(name)
}

#[test]
fn no_configured_project_selects_nothing() {
    assert_eq!(selected_project(&[], None), None);
    assert_eq!(selected_project(&[], Some(&project("a"))), None);
}

#[test]
fn first_project_is_the_default() {
    let projects = [project("first"), project("second")];
    assert_eq!(selected_project(&projects, None), Some(project("first")));
}

#[test]
fn chosen_project_is_kept_while_configured() {
    let projects = [project("first"), project("second")];
    assert_eq!(selected_project(&projects, Some(&project("second"))), Some(project("second")));
}

#[test]
fn removed_choice_falls_back_to_the_first_project() {
    let projects = [project("first")];
    assert_eq!(selected_project(&projects, Some(&project("gone"))), Some(project("first")));
}

#[test]
fn small_scroll_steps_do_not_update() {
    assert!(!should_update(0, 0));
    assert!(!should_update(64, 64 + SCROLL_STEP_PX - 1));
    assert!(!should_update(64, 64 - (SCROLL_STEP_PX - 1)));
}

#[test]
fn a_row_or_more_of_scroll_updates_in_either_direction() {
    assert!(should_update(0, SCROLL_STEP_PX));
    assert!(should_update(640, 640 - SCROLL_STEP_PX));
    assert!(should_update(0, 10_000));
}

#[test]
fn scroll_offset_reads_non_finite_and_negative_as_zero() {
    assert_eq!(scroll_px(0.0), 0);
    assert_eq!(scroll_px(-40.0), 0);
    assert_eq!(scroll_px(f64::NAN), 0);
    assert_eq!(scroll_px(f64::INFINITY), 0);
    assert_eq!(scroll_px(96.0), 96);
}
