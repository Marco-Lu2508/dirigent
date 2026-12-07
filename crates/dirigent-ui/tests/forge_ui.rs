//! PI13 acceptance tests: the pure logic of the forge pane, run natively. The modules are included by path, as the browser
//! tests include theirs. DOM and component code is only compiled for wasm32, not executed here.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/forge/logic.rs"]
mod logic;
#[path = "../src/forge/state.rs"]
mod state;

use dirigent_types::{
    ForgeConfig, ForgeEvent, ForgeId, ForgeItemKind, ForgeKind, ForgeRef, IssueSummary, ItemState,
    MergeMethod, ProjectId,
};
use logic::{AccountDraft, FormError, MergeDialog, PAGE_SIZE, Pager, StateFilter, submit_token, window};
use state::{ForgeState, RepoSelection};

fn pull_ref(number: u64) -> ForgeRef {
    ForgeRef {
        forge: ForgeId::parse("main-forge").expect("valid id"),
        owner: "acme".to_owned(),
        repo: "widgets".to_owned(),
        kind: ForgeItemKind::Pull,
        number,
    }
}

fn issue(number: u64, state: ItemState) -> IssueSummary {
    IssueSummary {
        number,
        title: format!("synthetic issue {number}"),
        state,
        author: "synthetic-user".to_owned(),
        updated_at_ms: 0,
        url: format!("https://forge.example.test/acme/widgets/issues/{number}"),
        labels: vec!["synthetic".to_owned()],
    }
}

/// Acceptance 1: after a successful submit the token field is empty, the token is returned once for the request, and
/// the account configuration built from the form carries no token.
#[test]
fn token_field_clears_on_submit_and_is_not_kept() {
    let token = ["synthetic", "-token-value"].concat();
    let mut field = token.clone();
    let sent = submit_token(&mut field);
    assert_eq!(sent.as_deref(), Some(token.as_str()));
    assert!(field.is_empty(), "the field must be cleared after submit");
    assert_eq!(submit_token(&mut field), None, "an empty field sends nothing");

    let draft = AccountDraft {
        kind: ForgeKind::GitHub,
        id: "main-forge".to_owned(),
        base_url: "https://forge.example.test".to_owned(),
        ..AccountDraft::default()
    };
    let config: ForgeConfig = draft.build().expect("valid draft");
    assert!(!config.has_token, "a new account has no token until one is set");
    let state = ForgeState { accounts: vec![config], ..ForgeState::default() };
    assert!(!format!("{state:?}").contains(&token), "the state never holds the token");
}

/// Acceptance 2: a merge is never built from a dialog whose confirm box is clear, so one click on Merge sends nothing.
#[test]
fn merge_without_confirm_builds_no_request() {
    let mut dialog = MergeDialog::default();
    dialog.open(pull_ref(7), "synthetic pull".to_owned());
    assert_eq!(dialog.body(), None, "no confirm box, no merge");
    dialog.method = MergeMethod::Squash;
    assert_eq!(dialog.body(), None, "choosing a method alone sends nothing");
    dialog.confirmed = true;
    let body = dialog.body().expect("confirmed merge builds a body");
    assert!(body.confirm, "the body carries the explicit confirm flag");
    assert_eq!(body.request.method, MergeMethod::Squash);
}

/// Merge is only for pull requests: an issue reference never opens the dialog.
#[test]
fn merge_refuses_an_issue_reference() {
    let mut dialog = MergeDialog::default();
    let mut item = pull_ref(3);
    item.kind = ForgeItemKind::Issue;
    dialog.open(item, "synthetic issue".to_owned());
    dialog.confirmed = true;
    assert_eq!(dialog.body(), None);
}

/// Acceptance 3: a list of 500 rows renders only the viewport plus overscan, at the top and in the middle.
#[test]
fn five_hundred_rows_render_only_the_viewport_plus_overscan() {
    let total = 500;
    let top = window(total, 0, 32, 480);
    let rendered = top.end - top.first;
    assert!(rendered > 0 && rendered <= 25, "rendered {rendered} rows at the top");

    let middle = window(total, 3200, 32, 480);
    let rendered = middle.end - middle.first;
    assert!(rendered > 0 && rendered <= 25, "rendered {rendered} rows in the middle");
    assert!(middle.first <= 100 && middle.end >= 100, "the scrolled rows are in the window");

    let bottom = window(total, 500 * 32, 32, 480);
    assert_eq!(bottom.end, total);
}

#[test]
fn empty_list_renders_no_rows() {
    assert_eq!(window(0, 0, 32, 480), logic::Window { first: 0, end: 0 });
}

#[test]
fn filter_keeps_only_matching_states() {
    assert!(StateFilter::Open.matches(ItemState::Open));
    assert!(!StateFilter::Open.matches(ItemState::Merged));
    assert!(StateFilter::Closed.matches(ItemState::Merged));
    assert!(!StateFilter::Closed.matches(ItemState::Open));
    assert!(StateFilter::All.matches(ItemState::Closed));
}

#[test]
fn pager_moves_within_range_and_clamps() {
    let total = PAGE_SIZE * 2 + 1;
    assert_eq!(Pager::page_count(total), 3);
    let mut pager = Pager::default();
    pager.next(total);
    pager.next(total);
    pager.next(total);
    assert_eq!(pager.page(), 2, "next stops at the last page");
    assert_eq!(pager.bounds(total), (PAGE_SIZE * 2, total));
    pager.prev();
    pager.prev();
    pager.prev();
    assert_eq!(pager.page(), 0, "prev stops at the first page");
    assert_eq!(Pager::page_count(0), 1, "an empty list has one page");
}

#[test]
fn account_form_rejects_bad_id_and_url() {
    let bad_id = AccountDraft {
        id: "Bad Id".to_owned(),
        base_url: "https://a.example.test".to_owned(),
        ..AccountDraft::default()
    };
    assert_eq!(bad_id.build(), Err(FormError::Id));
    let bad_url = AccountDraft {
        id: "ok".to_owned(),
        base_url: "ftp://a.example.test".to_owned(),
        ..AccountDraft::default()
    };
    assert_eq!(bad_url.build(), Err(FormError::BaseUrl));
}

#[test]
fn forge_event_marks_the_forge_stale_once() {
    let mut state = ForgeState::default();
    let forge = ForgeId::parse("main-forge").expect("valid id");
    state::apply(&mut state, &ForgeEvent::Updated { forge: forge.clone() });
    state::apply(&mut state, &ForgeEvent::Updated { forge: forge.clone() });
    assert_eq!(state.stale, vec![forge]);
}

#[test]
fn selecting_a_repo_drops_the_previous_lists() {
    let mut state = ForgeState { issues: vec![issue(1, ItemState::Open)], ..ForgeState::default() };
    state.issue_pager.next(300);
    state.select_repo(RepoSelection {
        forge: ForgeId::parse("main-forge").expect("valid id"),
        owner: "acme".to_owned(),
        repo: "gadgets".to_owned(),
    });
    assert_eq!(state.issues.len(), 0);
    assert_eq!(state.issue_pager.page(), 0);
}

#[test]
fn visible_issues_follow_the_filter() {
    let state = ForgeState {
        issues: vec![issue(1, ItemState::Open), issue(2, ItemState::Closed)],
        filter: StateFilter::Open,
        ..ForgeState::default()
    };
    let visible = state.visible_issues();
    assert_eq!(visible.len(), 1);
    assert_eq!(visible[0].number, 1);
}

#[test]
fn project_id_is_a_plain_value_for_the_to_task_body() {
    let project = ProjectId::new("proj-1");
    let body = logic::to_task_body(pull_ref(9), project.clone());
    assert_eq!(body.project_id, project);
    assert_eq!(logic::item_chip(&pull_ref(9)), "acme/widgets#9");
}
