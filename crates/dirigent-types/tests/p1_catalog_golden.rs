//! Golden JSON files of the catalog types (P1-CAT0g). Each file under `tests/golden/` deserialises into its type and
//! re-serialises to the same bytes, so an accidental change of a wire name, a field order or a default fails here.
//! How to update a file deliberately: see `tests/golden/README.md`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fmt::Debug;
use std::path::Path;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Deserialises `text` (the golden file `file`) into `T`, re-serialises it pretty-printed with a final newline and
/// compares the bytes with the file.
fn check<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).unwrap();
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte; see tests/golden/README.md");
}

/// Declares one test per golden file and the list of all file names.
macro_rules! golden {
    ($($test:ident: $ty:ty => $file:literal,)*) => {
        /// Every golden file that the tests below cover.
        const GOLDEN: &[&str] = &[$($file),*];

        $(
            #[test]
            fn $test() {
                check::<$ty>($file, include_str!(concat!("golden/", $file)));
            }
        )*
    };
}

golden! {
    agent_spec: AgentSpec => "agent_spec.json",
    agent_spec_command: AgentSpec => "agent_spec_command.json",
    agent_status: AgentStatus => "agent_status.json",
    agent_state: AgentState => "agent_state.json",
    auth_info: AuthInfo => "auth_info.json",
    registry_info: RegistryInfo => "registry_info.json",
    registry_agent_view: RegistryAgentView => "registry_agent_view.json",
    job_view: JobView => "job_view.json",
    catalog_entry: CatalogEntry => "catalog_entry.json",
    catalog_event_agent: CatalogEvent => "catalog_event_agent.json",
    catalog_event_agent_removed: CatalogEvent => "catalog_event_agent_removed.json",
    catalog_event_job: CatalogEvent => "catalog_event_job.json",
    catalog_event_registry: CatalogEvent => "catalog_event_registry.json",
    catalog_event_login: CatalogEvent => "catalog_event_login.json",
    catalog_event_reload: CatalogEvent => "catalog_event_reload.json",
    login_events: Vec<LoginEvent> => "login_events.json",
    fix: Vec<Fix> => "fix.json",
    login_kind: Vec<LoginKind> => "login_kind.json",
    install_method: Vec<InstallMethod> => "install_method.json",
    checksum_state: Vec<ChecksumState> => "checksum_state.json",
    availability: Vec<Availability> => "availability.json",
    auth_state: Vec<AuthState> => "auth_state.json",
    launch_origin: Vec<LaunchOrigin> => "launch_origin.json",
    source_preference: Vec<SourcePreference> => "source_preference.json",
    preflight_level: Vec<PreflightLevel> => "preflight_level.json",
    check_status: Vec<CheckStatus> => "check_status.json",
    job_kind: Vec<JobKind> => "job_kind.json",
    job_state: Vec<JobState> => "job_state.json",
    job_phase: Vec<JobPhase> => "job_phase.json",
    agent_source: Vec<AgentSource> => "agent_source.json",
    trust: Vec<Trust> => "trust.json",
    checksum_by: Vec<ChecksumBy> => "checksum_by.json",
    archive_format: Vec<ArchiveFormat> => "archive_format.json",
    lint_level: Vec<LintLevel> => "lint_level.json",
}

/// A file added to `tests/golden/` without a test would never be checked, so every `.json` there must be listed.
#[test]
fn every_golden_file_is_covered() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden");
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| Path::new(name).extension().is_some_and(|ext| ext == "json"))
        .collect();
    let listed: BTreeSet<String> = GOLDEN.iter().map(|name| (*name).to_owned()).collect();
    assert_eq!(on_disk, listed);
}
