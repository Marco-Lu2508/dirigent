//! Acceptance 4, 5, 6: `TicketSource` mints all four purposes against a `--serve` shim, restarts once, errors on a second
//! exit; garbage and truncated lines never panic; Ticket Debug never shows its value.

mod support;

use dirigent_hermes::{HermesError, TicketPurpose, TicketSource};
use support::{local_config, write_shim};

/// A `--serve` shim: prints hello, then answers every request line with a ticket that echoes the purpose.
const SERVE_OK: &str = r#"
if [ "$1" != "gateway" ] || [ "$2" != "tickets" ] || [ "$3" != "--serve" ]; then exit 2; fi
echo '{"protocol":1,"endpoint":{}}'
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  purpose=$(printf '%s' "$line" | sed 's/.*"purpose":"\([^"]*\)".*/\1/')
  echo "{\"id\":$id,\"ok\":true,\"ticket\":\"tk-$purpose-$id\",\"expires_in\":30}"
done
"#;

#[tokio::test]
async fn mints_all_four_purposes() {
    let dir = tempfile::tempdir().unwrap();
    let shim = write_shim(dir.path(), "hermes", SERVE_OK);
    let source = TicketSource::spawn(&local_config(&shim, None)).await.unwrap();
    for (purpose, name) in [
        (TicketPurpose::Interactive, "interactive"),
        (TicketPurpose::NativeHttp, "native-http"),
        (TicketPurpose::NativeProfileCreate, "native-profile-create"),
        (TicketPurpose::NativeProfileRegistry, "native-profile-registry"),
    ] {
        let ticket = source.mint(purpose, Some("default")).await.unwrap();
        assert!(ticket.expose().starts_with(&format!("tk-{name}-")), "got {}", ticket.expose());
    }
}

#[tokio::test]
async fn exited_child_is_restarted_once_then_request_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    // First run: hello, then exits without answering. The marker file makes every later run serve normally.
    let marker = dir.path().join("started");
    let body = format!(
        r#"if [ ! -f '{m}' ]; then touch '{m}'; echo '{{"protocol":1}}'; exit 0; fi
{serve}"#,
        m = marker.display(),
        serve = SERVE_OK
    );
    let shim = write_shim(dir.path(), "hermes", &body);
    let source = TicketSource::spawn(&local_config(&shim, None)).await.unwrap();
    let ticket = source.mint(TicketPurpose::Interactive, None).await.unwrap();
    assert!(ticket.expose().starts_with("tk-interactive-"));
}

#[tokio::test]
async fn child_that_keeps_exiting_fails_after_one_restart() {
    let dir = tempfile::tempdir().unwrap();
    let shim = write_shim(dir.path(), "hermes", r#"echo '{"protocol":1}'; exit 0"#);
    let source = TicketSource::spawn(&local_config(&shim, None)).await.unwrap();
    let Err(error) = source.mint(TicketPurpose::NativeHttp, None).await else { panic!("must fail") };
    assert!(matches!(error, HermesError::Ticket(_)), "got {error:?}");
}

#[tokio::test]
async fn garbage_hello_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let shim = write_shim(dir.path(), "hermes", "echo 'not json{'; exit 0");
    let Err(error) = TicketSource::spawn(&local_config(&shim, None)).await else { panic!("must fail") };
    assert!(matches!(error, HermesError::Protocol(_)), "got {error:?}");
}

#[test]
fn ticket_debug_is_redacted() {
    let ticket = dirigent_hermes::Ticket::new("super-secret-value".to_owned());
    let debug = format!("{ticket:?}");
    assert!(!debug.contains("super-secret-value"));
    assert!(debug.contains("redacted"));
}
