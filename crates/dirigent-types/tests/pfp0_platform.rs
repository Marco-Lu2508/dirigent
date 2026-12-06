//! PFP0 acceptance tests: the P5 platform contracts (`docs/plans/P5-platform-tasks-1.md`, section PFP0).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{
    BackupReport, BackupScope, DocKind, DocPreview, DocsSettings, InstallType, RestorePlan, ScaffoldTemplate,
    Settings, UpdateSettings, UpdateStatus,
};
use serde_json::json;

// Acceptance 1: a default `Settings` survives a JSON round trip unchanged.
#[test]
fn default_settings_round_trip() {
    let settings = Settings::default();
    let value = serde_json::to_value(&settings).unwrap();
    let back: Settings = serde_json::from_value(value).unwrap();
    assert_eq!(back, settings);
}

// The new defaults are the values the plan names: converter off, no backup directory, channel `stable`.
#[test]
fn platform_defaults_match_the_plan() {
    let settings = Settings::default();
    assert!(!settings.docs.converter_enabled);
    assert_eq!(settings.backup.directory, None);
    assert_eq!(settings.update.channel, "stable");
    assert_eq!(UpdateSettings::default().channel, "stable");
    assert!(!DocsSettings::default().converter_enabled);
}

// Acceptance 2: settings JSON without the new keys fills in the defaults and does not error.
#[test]
fn settings_without_platform_keys_take_defaults() {
    let settings: Settings = serde_json::from_value(json!({ "general": {} })).unwrap();
    assert_eq!(settings.docs, DocsSettings::default());
    assert_eq!(settings.backup.directory, None);
    assert_eq!(settings.update, UpdateSettings::default());
}

// Acceptance 2, section level: an empty object for each new section fills the fields inside it.
// This is the test that the `DocsSettings` struct-level default is needed for (deliberate break 3).
#[test]
fn empty_platform_sections_fill_their_fields() {
    let settings: Settings =
        serde_json::from_value(json!({ "docs": {}, "backup": {}, "update": {} })).unwrap();
    assert_eq!(settings.docs, DocsSettings::default());
    assert_eq!(settings.backup.directory, None);
    assert_eq!(settings.update.channel, "stable");
}

// Acceptance 2, field level: a section with one key keeps the other defaults.
#[test]
fn partial_update_section_keeps_other_defaults() {
    let settings: Settings = serde_json::from_value(json!({ "update": { "channel": "beta" } })).unwrap();
    assert_eq!(settings.update.channel, "beta");
    assert!(!settings.docs.converter_enabled);
}

// Unknown keys inside a platform section are still refused: the sections keep `deny_unknown_fields`.
#[test]
fn unknown_key_in_platform_section_is_refused() {
    let result: Result<Settings, _> = serde_json::from_value(json!({ "docs": { "bogus": true } }));
    assert!(result.is_err());
}

// The wire types round trip and keep their snake_case names.
#[test]
fn doc_preview_round_trips_with_snake_case_kind() {
    let preview = DocPreview {
        kind: DocKind::Spreadsheet,
        pages: vec!["/api/v1/docs/d1/page/1".to_owned()],
        text: None,
        macros_present: true,
    };
    let value = serde_json::to_value(&preview).unwrap();
    assert_eq!(value["kind"], "spreadsheet");
    let back: DocPreview = serde_json::from_value(value).unwrap();
    assert_eq!(back, preview);
}

#[test]
fn backup_types_round_trip() {
    let scopes = vec![BackupScope::Settings, BackupScope::Tasks];
    let value = serde_json::to_value(&scopes).unwrap();
    assert_eq!(value, json!(["settings", "tasks"]));
    let plan = RestorePlan { id: "p1".to_owned(), scopes, bytes: 42 };
    let back: RestorePlan = serde_json::from_value(serde_json::to_value(&plan).unwrap()).unwrap();
    assert_eq!(back, plan);
    let report = BackupReport { path: "/backups/a.tar".to_owned(), bytes: 42, sha256: "0".repeat(64) };
    let back: BackupReport = serde_json::from_value(serde_json::to_value(&report).unwrap()).unwrap();
    assert_eq!(back, report);
}

// `UpdateStatus` carries `current`, `latest`, `pinned` and `signed`, with `pinned` optional.
#[test]
fn update_status_carries_the_planned_fields() {
    let status = UpdateStatus { current: "1.2.0".to_owned(), latest: None, pinned: None, signed: true };
    let value = serde_json::to_value(&status).unwrap();
    assert_eq!(value["current"], "1.2.0");
    assert!(value["latest"].is_null());
    assert!(value["pinned"].is_null());
    assert_eq!(value["signed"], true);
    let back: UpdateStatus = serde_json::from_value(value).unwrap();
    assert_eq!(back, status);
}

#[test]
fn install_type_and_template_round_trip() {
    let value = serde_json::to_value(InstallType::Container).unwrap();
    assert_eq!(value, "container");
    let template = ScaffoldTemplate {
        id: "rust-lib".to_owned(),
        name: "Rust library".to_owned(),
        description: "A library crate with tests".to_owned(),
    };
    let back: ScaffoldTemplate = serde_json::from_value(serde_json::to_value(&template).unwrap()).unwrap();
    assert_eq!(back, template);
}
