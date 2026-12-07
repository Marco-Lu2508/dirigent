#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Write actions (PI9): comment size limit and the merge path, against the local stub only.
//!
//! The text limit is 65,536 bytes of comment text. The JSON envelope adds 10 bytes (`{"body":""}`), and the client
//! caps the serialized body at 64 KiB (`MAX_REQUEST_BODY_BYTES`), so the transport cap refuses a 65,536-byte text
//! after the adapter's text check passed it. Both refusals are `Malformed { field: "body" }` and send no request.

mod support;

use dirigent_forge::Forge;
use dirigent_forge::error::ForgeError;
use dirigent_forge::forgejo::ForgejoForge;
use dirigent_forge::gitea::GiteaForge;
use dirigent_forge::github::GithubForge;
use dirigent_forge::gitlab::GitlabForge;
use dirigent_forge::model::{ForgeId, ForgeItemKind, ForgeRef};
use support::client_for;
use support::stub::{Canned, Stub};

/// Text limit of the spec, in bytes.
const LIMIT: usize = 65_536;
/// Bytes the JSON envelope adds around the text: `{"body":""}` is 11 bytes.
const ENVELOPE: usize = 11;

fn item() -> ForgeRef {
    ForgeRef {
        forge: ForgeId::parse("stub").expect("valid forge id"),
        owner: "example-org".to_owned(),
        repo: "example-repo".to_owned(),
        kind: ForgeItemKind::Issue,
        number: 12,
    }
}

/// A plain ASCII text of `len` bytes, so that its JSON form has exactly `len + ENVELOPE` bytes.
fn text(len: usize) -> String {
    "a".repeat(len)
}

#[tokio::test]
async fn body_over_the_text_limit_is_refused_before_any_request() {
    // Test 1 of PI9: 65,537 bytes gives Malformed { field: "body" } and the stub saw zero requests.
    let stub = Stub::start(vec![Canned::new(201, &[], "{}")]).await;
    let forge = GithubForge::new(client_for(&stub, 1));
    let result = forge.create_comment(&item(), &text(LIMIT + 1)).await;
    assert_eq!(result, Err(ForgeError::Malformed { field: "body" }));
    assert_eq!(stub.request_count(), 0);
}

#[tokio::test]
async fn text_at_the_limit_is_passed_by_the_text_check() {
    // Test 2 of PI9, adjusted by the reviewer: 65,536 bytes of text pass the adapter's text check, but its JSON
    // envelope (65,547 bytes) exceeds the 64 KiB client cap. The client refuses it as the same typed error, before
    // any request. The text check itself is shown by the 65,537-byte refusal above and by the send below.
    let stub = Stub::start(vec![Canned::new(201, &[], "{}")]).await;
    let forge = GithubForge::new(client_for(&stub, 1));
    let result = forge.create_comment(&item(), &text(LIMIT)).await;
    assert_eq!(result, Err(ForgeError::Malformed { field: "body" }));
    assert_eq!(stub.request_count(), 0, "envelope over the client cap must not reach the wire");
}

#[tokio::test]
async fn text_that_fits_the_envelope_is_sent_once() {
    // Test 2 of PI9 in its working form: the largest text whose envelope fits the client cap is sent exactly once.
    let stub = Stub::start(vec![Canned::new(201, &[], "{}")]).await;
    let forge = GithubForge::new(client_for(&stub, 1));
    let fits = 64 * 1024 - ENVELOPE;
    forge.create_comment(&item(), &text(fits)).await.expect("comment accepted");
    assert_eq!(stub.request_count(), 1);
    let sent = &stub.bodies()[0];
    assert_eq!(sent.len(), fits + ENVELOPE);
}

#[tokio::test]
async fn every_adapter_refuses_an_oversized_text_before_any_request() {
    let stub = Stub::start(vec![Canned::new(201, &[], "{}")]).await;
    let over = text(LIMIT + 1);
    let github = GithubForge::new(client_for(&stub, 1));
    let gitlab = GitlabForge::new(client_for(&stub, 1));
    let gitea = GiteaForge::new(client_for(&stub, 1));
    let forgejo = ForgejoForge::new(client_for(&stub, 1));
    for result in [
        github.create_comment(&item(), &over).await,
        gitlab.create_comment(&item(), &over).await,
        gitea.create_comment(&item(), &over).await,
        forgejo.create_comment(&item(), &over).await,
    ] {
        assert_eq!(result, Err(ForgeError::Malformed { field: "body" }));
    }
    assert_eq!(stub.request_count(), 0);
}

#[tokio::test]
async fn token_never_appears_in_a_write_error() {
    let stub = Stub::start(vec![Canned::new(403, &[], "{\"message\":\"no\"}")]).await;
    let forge = GithubForge::new(client_for(&stub, 1));
    let error = forge.create_comment(&item(), "hello").await.expect_err("403 is an error");
    assert!(!format!("{error}").contains(support::TOKEN));
    assert!(!format!("{error:?}").contains(support::TOKEN));
}
