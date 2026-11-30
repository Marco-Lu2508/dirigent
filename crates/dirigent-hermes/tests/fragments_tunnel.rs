//! Acceptance 5 and 7: truncated or garbage attach output gives errors, never panics; the tunnel argv is the forward
//! spec (real SSH runs in H10).

mod support;

use dirigent_hermes::{SshTarget, attach, forward_args};
use support::{local_config, write_shim};

/// Output fragments an attach call might print when cut off or corrupted. None is a ready verdict.
const FRAGMENTS: &[&str] =
    &["", "{", "{\"state\":", "{\"state\":\"ready\",\"ticket\":", "null", "[1,2", "{\"state\":5}"];

#[tokio::test]
async fn truncated_attach_output_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    for (index, fragment) in FRAGMENTS.iter().enumerate() {
        let shim =
            write_shim(dir.path(), &format!("hermes{index}"), &format!("printf '%s' '{fragment}'; exit 0"));
        let cfg = local_config(&shim, None);
        let result = attach(&cfg, "default", false).await;
        assert!(result.is_err(), "fragment {fragment:?} must not produce a verdict");
    }
}

#[test]
fn tunnel_forward_argv_matches_the_spec() {
    let target = SshTarget {
        destination: "dirigent@hermes.example.org".to_owned(),
        program: "hermes".to_owned(),
        known_hosts: "/data/ssh/known_hosts".into(),
        control_dir: "/data/ssh".into(),
    };
    let argv = forward_args(&target, 40123, 8765);
    assert!(
        argv.windows(4).any(|w| w == ["-O", "forward", "-L", "127.0.0.1:40123:127.0.0.1:8765"]),
        "{argv:?}"
    );
    assert_eq!(argv.last().map(String::as_str), Some("dirigent@hermes.example.org"));
}
