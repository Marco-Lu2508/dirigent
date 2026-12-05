//! Native tests of the pure rules of the Log tab (acceptance tests 1 to 5 of GIT28).

use dirigent_protocol::api::{RepoRef, ResetMode};
use dirigent_types::{CommitInfo, DiffScope, ProjectId};

use super::vm::{self, RefKind};

fn commit(parents: usize) -> CommitInfo {
    CommitInfo {
        oid: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        parents: (0..parents).map(|i| format!("p{i}")).collect(),
        author_name: "Ann".to_owned(),
        author_email: "ann@example.test".to_owned(),
        time_s: 0,
        subject: "subject".to_owned(),
        refs: Vec::new(),
    }
}

fn repo() -> RepoRef {
    RepoRef::Project { project_id: ProjectId::new("p1"), worktree: None }
}

#[test]
fn next_offset_and_short_oid() {
    assert_eq!(vm::next_offset(100), 100);
    assert_eq!(vm::next_offset(0), 0);
    assert_eq!(vm::short(&"a".repeat(40)).len(), 8);
    assert_eq!(vm::short("abcde"), "abcde");
}

#[test]
fn relative_steps_and_leap_day() {
    let now = 1_800_000_000_i64;
    assert_eq!(vm::relative(now - 10, now), "just now");
    assert_eq!(vm::relative(now - 5 * 60, now), "5 min ago");
    assert_eq!(vm::relative(now - 3 * 3_600, now), "3 h ago");
    assert_eq!(vm::relative(now - 2 * 86_400, now), "2 d ago");
    // 2028-02-29T00:00:00Z is 1_835_395_200 seconds after the epoch; 90 days later is well past the week steps.
    let leap = 1_835_395_200_i64;
    assert_eq!(vm::relative(leap, leap + 90 * 86_400), "2028-02-29");
    assert_eq!(vm::relative(0, 90 * 86_400), "1970-01-01");
}

#[test]
fn refs_label_strips_tag_prefix_and_classifies() {
    let refs = ["main", "tag: v1", "origin/main"].map(str::to_owned);
    let chips = vm::refs_label(&refs);
    let kinds: Vec<RefKind> = chips.iter().map(|c| c.kind).collect();
    assert_eq!(kinds, vec![RefKind::Branch, RefKind::Tag, RefKind::Branch]);
    assert_eq!(chips[1].text, "v1");
    let head = vm::refs_label(&["HEAD -> main".to_owned()]);
    assert_eq!(head[0].kind, RefKind::Head);
}

#[test]
fn graph_hint_by_parent_count() {
    assert_eq!(vm::graph_hint(&commit(0)), "commit");
    assert_eq!(vm::graph_hint(&commit(1)), "commit");
    assert_eq!(vm::graph_hint(&commit(2)), "merge");
}

#[test]
fn reset_bodies_and_dialog_for_all_modes() {
    let body =
        serde_json::to_value(vm::build_reset(repo(), "abc".to_owned(), ResetMode::Hard, false)).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "repo": {"type": "project", "project_id": "p1", "worktree": null},
            "rev": "abc",
            "mode": "hard",
            "confirm": false,
        })
    );
    for mode in [ResetMode::Soft, ResetMode::Mixed, ResetMode::Hard] {
        assert!(vm::needs_dialog(mode));
    }
}

#[test]
fn log_and_files_bodies_use_the_page_size() {
    let log = serde_json::to_value(vm::build_log(repo(), None, Some("ann".to_owned()), 100)).unwrap();
    assert_eq!(log["limit"], 100);
    assert_eq!(log["offset"], 100);
    assert_eq!(log["author"], "ann");
    let files = vm::build_files(repo(), "abc".to_owned());
    assert_eq!(files.scope, DiffScope::Commit { rev: "abc".to_owned() });
}

#[test]
fn window_covers_the_visible_rows_with_overscan() {
    let (first, end) = vm::window(10_000, 2800.0, 280.0);
    assert!(first <= 100 && end >= 100 + 10);
    assert!(end <= 10_000);
    assert_eq!(vm::window(3, 0.0, 280.0), (0, 3));
}
