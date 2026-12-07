//! UIW1 native tests: the push toggle after a reload (the subscription state from the browser endpoint and the server list).
//! The modules are included by path; `subscription` reaches `logic` through the crate root, as the browser build does.

#![allow(dead_code)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/personal/logic.rs"]
mod logic;
#[path = "../src/personal/subscription.rs"]
mod subscription;

use dirigent_protocol::api::PushSubscriptionSummary;
use logic::PushState;
use subscription::{Restored, id_for_endpoint, restore};

fn sub(id: &str, endpoint: &str) -> PushSubscriptionSummary {
    PushSubscriptionSummary { id: id.to_owned(), endpoint: endpoint.to_owned() }
}

const OWN: &str = "https://push.example.test/own";

#[test]
fn reload_with_a_listed_endpoint_restores_subscribed_and_its_id() {
    let list = [sub("s-1", "https://push.example.test/other"), sub("s-2", OWN)];
    assert_eq!(
        restore(PushState::Granted, Some(OWN), &list),
        Restored { state: PushState::Subscribed, id: Some("s-2".to_owned()) }
    );
}

#[test]
fn endpoint_the_server_does_not_list_stays_granted_without_an_id() {
    let list = [sub("s-1", "https://push.example.test/other")];
    assert_eq!(
        restore(PushState::Granted, Some(OWN), &list),
        Restored { state: PushState::Granted, id: None }
    );
}

#[test]
fn no_browser_subscription_stays_granted() {
    let list = [sub("s-2", OWN)];
    assert_eq!(restore(PushState::Granted, None, &list), Restored { state: PushState::Granted, id: None });
}

#[test]
fn only_granted_permission_can_restore_subscribed() {
    let list = [sub("s-2", OWN)];
    for permission in [PushState::Default, PushState::Denied, PushState::Unsupported] {
        assert_eq!(restore(permission, Some(OWN), &list), Restored { state: permission, id: None });
    }
}

#[test]
fn an_empty_endpoint_matches_nothing() {
    let list = [sub("s-3", "")];
    assert_eq!(id_for_endpoint(&list, ""), None);
    assert_eq!(
        restore(PushState::Granted, Some(""), &list),
        Restored { state: PushState::Granted, id: None }
    );
}

#[test]
fn endpoint_match_is_exact() {
    let list = [sub("s-2", OWN)];
    assert_eq!(id_for_endpoint(&list, "https://push.example.test/own/"), None);
    assert_eq!(id_for_endpoint(&list, OWN), Some("s-2".to_owned()));
}
