//! Acceptance 2 and 3: profile scan on a temp tree; attach verdicts parsed from shims (absent exit 5, ready, exit 2-7).

mod support;

use std::path::PathBuf;

use dirigent_hermes::{HermesError, ProfileFilter, attach, scan_profiles};
use support::{local_config, write_shim};

#[tokio::test]
async fn scan_returns_default_then_sorted_profiles_and_ignores_files() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("profiles/b")).unwrap();
    std::fs::create_dir_all(root.path().join("profiles/a")).unwrap();
    std::fs::write(root.path().join("profiles/plain.txt"), "x").unwrap();
    let cfg = local_config(&PathBuf::from("hermes"), Some(root.path().to_path_buf()));
    let names: Vec<String> = scan_profiles(&cfg).await.unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["default", "a", "b"]);
}

#[tokio::test]
async fn scan_respects_the_profile_filter() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("profiles/a")).unwrap();
    std::fs::create_dir_all(root.path().join("profiles/b")).unwrap();
    let mut cfg = local_config(&PathBuf::from("hermes"), Some(root.path().to_path_buf()));
    cfg.profiles = ProfileFilter::Only(vec!["b".to_owned()]);
    let names: Vec<String> = scan_profiles(&cfg).await.unwrap().into_iter().map(|p| p.name).collect();
    assert_eq!(names, ["default", "b"]);
}

#[tokio::test]
async fn attach_absent_maps_to_verdict_exit_5() {
    let dir = tempfile::tempdir().unwrap();
    let shim = write_shim(
        dir.path(),
        "hermes",
        r#"if [ "$5" = "--start" ]; then echo '{"state":"ready"}'; exit 0; fi
echo '{"state":"absent","message":"no gateway"}'; exit 5"#,
    );
    let cfg = local_config(&shim, None);
    let Err(error) = attach(&cfg, "default", false).await else { panic!("absent must fail without --start") };
    match error {
        HermesError::Verdict { exit_code, state, message, .. } => {
            assert_eq!(exit_code, 5);
            assert_eq!(state, "absent");
            assert_eq!(message, "no gateway");
        }
        other => panic!("unexpected error: {other:?}"),
    }
}

#[tokio::test]
async fn attach_with_start_returns_ready_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let shim = write_shim(
        dir.path(),
        "hermes",
        r#"echo '{"state":"ready","url":"ws://127.0.0.1:9/api/ws","protocols":["hermes-gateway-v1"],"ticket":"t-secret"}'"#,
    );
    let cfg = local_config(&shim, None);
    let verdict = attach(&cfg, "default", true).await.unwrap();
    assert_eq!(verdict.state, "ready");
    assert_eq!(verdict.url.as_deref(), Some("ws://127.0.0.1:9/api/ws"));
    assert_eq!(verdict.protocols, ["hermes-gateway-v1"]);
    let ticket = verdict.ticket.expect("ticket");
    assert_eq!(ticket.expose(), "t-secret");
    assert!(!format!("{ticket:?}").contains("t-secret"));
}

#[tokio::test]
async fn attach_exit_codes_two_to_seven_map_to_verdict_errors() {
    for code in 2..=7 {
        let dir = tempfile::tempdir().unwrap();
        let body = format!(
            r#"echo '{{"state":"s{code}","reason_code":"r{code}","message":"m{code}"}}'; exit {code}"#
        );
        let shim = write_shim(dir.path(), "hermes", &body);
        let cfg = local_config(&shim, None);
        let Err(error) = attach(&cfg, "default", true).await else { panic!("exit {code} must fail") };
        match error {
            HermesError::Verdict { exit_code, state, reason_code, message } => {
                assert_eq!(exit_code, code);
                assert_eq!(state, format!("s{code}"));
                assert_eq!(reason_code.as_deref(), Some(format!("r{code}").as_str()));
                assert_eq!(message, format!("m{code}"));
            }
            other => panic!("exit {code}: unexpected error {other:?}"),
        }
    }
}

#[tokio::test]
async fn missing_executable_is_not_installed() {
    let cfg = local_config(&PathBuf::from("/nonexistent/dirigent-hermes-test"), None);
    let Err(error) = attach(&cfg, "default", false).await else { panic!("missing program must fail") };
    assert!(matches!(error, HermesError::NotInstalled), "got {error:?}");
}
