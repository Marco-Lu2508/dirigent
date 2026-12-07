//! Acceptance tests of the capability probe and cache (P4 PB15): fake CLIs are shell scripts written at test time.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod capabilities_support;

use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use capabilities_support::{
    count_lines, entry_exists, eventually, fixture_path, is_running, parent_env, script,
};
use dirigent_drivers::capabilities::{
    CapabilityError, CapabilityProbe, Clock, Flavor, InventoryCache, ParseError, check_unprivileged,
    child_env, resolve_program,
};
use dirigent_drivers::hermes::{HermesInstanceConfig, ProfileFilter, Transport};
use time::OffsetDateTime;

/// Parent environment whose PATH is the fake-binary directory (plus the system directories for `sleep` and friends).
fn env_with_path(dir: &Path, extra: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    let mut env = parent_env(extra);
    env.retain(|(name, _)| name != "PATH");
    env.push(("PATH".into(), format!("{}:/usr/bin:/bin", dir.display()).into()));
    env
}

fn hermes_probe(dir: &Path) -> CapabilityProbe {
    CapabilityProbe::new("hermes", Flavor::Hermes, "hermes").with_parent_env(env_with_path(dir, &[]))
}

const HERMES_TABLE: &str = "printf '%s\\n' '┃ Name ┃ Source ┃ Status ┃' '│ plan │ builtin │ enabled │' '│ arxiv │ official │ disabled │'";

#[tokio::test]
async fn capabilities_probe_runs_the_listing_command_and_parses_it() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", &format!("[ \"$1 $2\" = \"skills list\" ] || exit 9\n{HERMES_TABLE}"));
    let items = hermes_probe(dir.path()).probe().await.expect("probe");
    let got: Vec<_> = items.iter().map(|c| (c.name.as_str(), c.enabled)).collect();
    assert_eq!(got, [("plan", true), ("arxiv", false)]);

    let pi_text = fixture_path("pi/list.txt");
    script(dir.path(), "pi", &format!("[ \"$1\" = list ] || exit 9\ncat '{}'", pi_text.display()));
    let pi = CapabilityProbe::pi("pi", "pi").with_parent_env(env_with_path(dir.path(), &[]));
    assert_eq!(pi.probe().await.expect("pi").len(), 4);

    script(
        dir.path(),
        "hermes",
        "[ \"$1 $2 $3 $4\" = \"-p work skills list\" ] || exit 9\necho '┃ Name ┃ Status ┃'",
    );
    let profile = hermes_probe(dir.path()).with_profile("work");
    assert_eq!(profile.probe().await.expect("profile").len(), 0);
}

#[tokio::test]
async fn capabilities_timeout_kills_the_group_and_leaves_no_zombie() {
    let dir = tempfile::tempdir().unwrap();
    let (child_pid, grandchild_pid) = (dir.path().join("child.pid"), dir.path().join("grandchild.pid"));
    script(
        dir.path(),
        "hermes",
        &format!(
            "echo $$ > '{}'\nsleep 30 &\necho $! > '{}'\nwait",
            child_pid.display(),
            grandchild_pid.display()
        ),
    );
    let started = Instant::now();
    let result = hermes_probe(dir.path()).probe().await;
    let elapsed = started.elapsed();
    assert_eq!(result, Err(CapabilityError::Timeout));
    assert!(elapsed >= Duration::from_secs(10) && elapsed < Duration::from_secs(14), "{elapsed:?}");
    let read = |path: &Path| std::fs::read_to_string(path).unwrap().trim().parse::<u32>().unwrap();
    let (child, grandchild) = (read(&child_pid), read(&grandchild_pid));
    assert!(!entry_exists(child), "the child must be reaped, not left as a zombie");
    assert!(eventually(|| !is_running(grandchild)), "the grandchild of the group must be killed");
}

#[tokio::test]
async fn capabilities_timeout_is_configurable_and_fast() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "exec sleep 30");
    let started = Instant::now();
    let result = hermes_probe(dir.path()).with_timeout(Duration::from_millis(300)).probe().await;
    assert_eq!(result, Err(CapabilityError::Timeout));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn capabilities_child_environment_has_no_dirigent_or_secret_variables() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "/usr/bin/env");
    let probe =
        hermes_probe(dir.path()).with_parent_env(env_with_path(dir.path(), &[("DIRIGENT_SECRET_KEY", "y")]));
    let text = probe.run_configured().await.expect("run");
    let names: Vec<&str> =
        text.lines().filter_map(|line| line.split_once('=').map(|(name, _)| name)).collect();
    assert!(names.contains(&"PATH") && names.contains(&"HOME"), "{names:?}");
    assert!(!names.iter().any(|name| name.starts_with("DIRIGENT_")), "{names:?}");
    assert!(!names.contains(&"OPENAI_API_KEY"), "{names:?}");
    assert!(text.contains("NO_COLOR=1"));
}

#[test]
fn capabilities_child_env_is_an_allow_list() {
    let parent = parent_env(&[("AWS_SECRET_ACCESS_KEY", "z"), ("LANG", "C")]);
    let extra = [("HERMES_HOME".to_owned(), "/h".to_owned()), ("DIRIGENT_X".to_owned(), "1".to_owned())];
    let env = child_env(parent, &extra);
    let names: Vec<String> = env.iter().map(|(name, _)| name.to_string_lossy().into_owned()).collect();
    for kept in ["PATH", "HOME", "LANG", "TERM", "HERMES_HOME"] {
        assert!(names.iter().any(|name| name == kept), "{kept} missing in {names:?}");
    }
    for dropped in
        ["DIRIGENT_TOKEN", "DIRIGENT_DATA_DIR", "DIRIGENT_X", "OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY"]
    {
        assert!(!names.iter().any(|name| name == dropped), "{dropped} leaked");
    }
}

/// A clock the test moves by hand.
struct ManualClock(Mutex<OffsetDateTime>);

impl ManualClock {
    fn advance(&self, seconds: i64) {
        *self.0.lock().unwrap() += time::Duration::seconds(seconds);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> OffsetDateTime {
        *self.0.lock().unwrap()
    }
}

#[tokio::test]
async fn capabilities_cache_serves_60_seconds_and_refresh_probes_again() {
    let dir = tempfile::tempdir().unwrap();
    let counter = dir.path().join("counter");
    script(dir.path(), "hermes", &format!("echo run >> '{}'\n{HERMES_TABLE}", counter.display()));
    let clock = Arc::new(ManualClock(Mutex::new(OffsetDateTime::UNIX_EPOCH)));
    let source = Arc::new(hermes_probe(dir.path()));
    let cache = InventoryCache::with_clock("hermes", source, clock.clone());

    let first = cache.get().await.expect("first");
    let second = cache.get().await.expect("second");
    assert_eq!((count_lines(&counter), first.clone()), (1, second));
    assert_eq!((first.agent.as_str(), first.captured_at.as_str()), ("hermes", "1970-01-01T00:00:00Z"));
    clock.advance(59);
    cache.get().await.expect("59 s");
    assert_eq!(count_lines(&counter), 1);
    clock.advance(1);
    cache.get().await.expect("60 s");
    assert_eq!(count_lines(&counter), 2);
    cache.refresh().await.expect("refresh");
    assert_eq!(count_lines(&counter), 3);
    cache.invalidate().await;
    cache.get().await.expect("after invalidate");
    assert_eq!(count_lines(&counter), 4);
}

#[tokio::test]
async fn capabilities_failures_are_not_cached() {
    let dir = tempfile::tempdir().unwrap();
    let counter = dir.path().join("counter");
    script(
        dir.path(),
        "hermes",
        &format!("echo run >> '{}'\necho '<script>' \"\\033[31mboom\" >&2\nexit 3", counter.display()),
    );
    let cache = InventoryCache::new("hermes", Arc::new(hermes_probe(dir.path())));
    for _ in 0..2 {
        match cache.get().await {
            Err(CapabilityError::Failed { code: Some(3), stderr }) => {
                assert_eq!(stderr, "<script> boom");
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(count_lines(&counter), 2);
}

#[tokio::test]
async fn capabilities_output_over_the_cap_is_refused_without_a_partial_inventory() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "echo '┃ Name ┃ Status ┃'\nyes 'x' | head -c 2097152");
    assert_eq!(hermes_probe(dir.path()).probe().await, Err(CapabilityError::OutputTooLarge));
    script(dir.path(), "hermes", "echo '┃ Name ┃ Status ┃'\nhead -c 4000 /dev/zero | tr '\\0' 'a'");
    let small = hermes_probe(dir.path()).with_max_stdout(1000);
    assert_eq!(small.probe().await, Err(CapabilityError::OutputTooLarge));
    assert_eq!(hermes_probe(dir.path()).probe().await.expect("under the cap").len(), 0);
}

#[tokio::test]
async fn capabilities_listing_without_the_documented_shape_is_a_parse_error() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "echo 'hello'");
    assert_eq!(hermes_probe(dir.path()).probe().await, Err(CapabilityError::Parse(ParseError::NoTable)));
}

#[tokio::test]
async fn capabilities_probe_never_runs_a_binary_outside_the_configured_path() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let marker = dir.path().join("ran");
    let body = format!("echo ran >> '{}'\necho '┃ Name ┃ Status ┃'", marker.display());
    let configured = script(dir.path(), "hermes", &body);
    let lookalike = script(other.path(), "hermes", &body);
    let evil = script(other.path(), "evil", &body);
    let link_to_evil = dir.path().join("link-to-evil");
    std::os::unix::fs::symlink(&evil, &link_to_evil).unwrap();
    let link_to_configured = other.path().join("link-ok");
    std::os::unix::fs::symlink(&configured, &link_to_configured).unwrap();
    let probe = hermes_probe(dir.path());

    for refused in [
        lookalike.as_path(),
        &evil,
        &link_to_evil,
        Path::new("hermes"),
        Path::new("./hermes"),
        Path::new("../hermes"),
    ] {
        assert!(
            matches!(
                probe.run_program(refused).await,
                Err(CapabilityError::Refused(_) | CapabilityError::NotFound(_))
            ),
            "{refused:?}"
        );
    }
    let dotdot = dir.path().join("../").join(dir.path().file_name().unwrap()).join("hermes");
    assert!(!marker.exists(), "a refused binary must never have run");
    probe.run_program(&configured).await.expect("the configured path");
    probe.run_program(&link_to_configured).await.expect("a symlink to the very same file");
    probe.run_program(&dotdot).await.expect("a path that resolves to the same file");
    assert_eq!(count_lines(&marker), 3);
}

#[test]
fn capabilities_configured_command_resolution_is_strict() {
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "true");
    std::fs::write(dir.path().join("plain"), "x").unwrap();
    let path = OsString::from(format!(".:relative/bin::{}", dir.path().display()));
    assert_eq!(resolve_program("hermes", Some(&path)).unwrap(), dir.path().join("hermes"));
    assert!(
        matches!(resolve_program("plain", Some(&path)), Err(CapabilityError::NotFound(_))),
        "not executable"
    );
    assert!(matches!(resolve_program("bin/hermes", Some(&path)), Err(CapabilityError::Refused(_))));
    assert!(matches!(resolve_program("..", Some(&path)), Err(CapabilityError::Refused(_))));
    assert!(matches!(resolve_program("", Some(&path)), Err(CapabilityError::NotFound(_))));
    let relative_only = OsString::from(".:bin");
    assert!(matches!(resolve_program("hermes", Some(&relative_only)), Err(CapabilityError::NotFound(_))));
    assert!(matches!(resolve_program("hermes", None), Err(CapabilityError::NotFound(_))));
    let absolute = dir.path().join("hermes");
    assert_eq!(resolve_program(absolute.to_str().unwrap(), None).unwrap(), absolute);
}

#[tokio::test]
async fn capabilities_privileged_and_remote_agents_are_refused() {
    assert_eq!(check_unprivileged(true, false), Err(CapabilityError::Privileged));
    assert_eq!(check_unprivileged(true, true), Ok(()));
    assert_eq!(check_unprivileged(false, false), Ok(()));
    let cfg = HermesInstanceConfig {
        id: "remote".into(),
        program: "hermes".into(),
        home: None,
        profiles: ProfileFilter::All,
        transport: Transport::Docker { container: "c".into() },
        warm_spare: false,
    };
    assert!(matches!(CapabilityProbe::hermes(&cfg).probe().await, Err(CapabilityError::Unsupported(_))));
    let dir = tempfile::tempdir().unwrap();
    script(dir.path(), "hermes", "true");
    let bad_profile = hermes_probe(dir.path()).with_profile("a b");
    assert!(matches!(bad_profile.probe().await, Err(CapabilityError::Unsupported(_))));
}

#[tokio::test]
async fn capabilities_acp_source_reads_session_metadata_without_a_process() {
    use dirigent_drivers::capabilities::{AcpSource, InventorySource};
    let source = AcpSource::new();
    assert!(matches!(source.list().await, Err(CapabilityError::Unsupported(_))));
    source.set_metadata(std::fs::read_to_string(fixture_path("acp/session_new_meta.json")).unwrap());
    assert_eq!(source.list().await.expect("list").len(), 5);
    let cache = InventoryCache::new("claude", Arc::new(source.clone()));
    assert_eq!(cache.get().await.expect("cached").items.len(), 5);
    source.set_metadata("garbage");
    assert_eq!(cache.get().await.expect("still fresh").items.len(), 5);
    assert_eq!(cache.refresh().await, Err(CapabilityError::Parse(ParseError::NotJson)));
}
