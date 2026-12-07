//! PFP9 acceptance tests: agent version pins. The `npmish` fixture is installed at 1.0.0 and that version is pinned;
//! installs of other versions are refused. No network: the registry fixture answers 404 and no real agent runs.
#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "catalog_service/support.rs"]
mod support;

use dirigent_protocol::api::{ErrorCode, InstallRequest, PinRequest};
use dirigent_server::catalog::pin::{check_install, check_unpin, unpin_confirm_text, validate_version};
use dirigent_types::AgentId;
use support::{Rig, npm_agent_and_counting_registry};

fn id() -> AgentId {
    AgentId::new("npmish")
}

fn pin_request(version: Option<&str>, confirm: Option<&str>) -> PinRequest {
    PinRequest {
        agent_id: id(),
        version: version.map(str::to_owned),
        hold: true,
        confirm: confirm.map(str::to_owned),
    }
}

fn install_request(version: Option<&str>) -> InstallRequest {
    InstallRequest {
        agent_id: id(),
        version: version.map(str::to_owned),
        method: None,
        accept_unreviewed: false,
        accept_unverified: false,
        confirm: None,
    }
}

// Test 1: a pinned agent refuses an install of another version (Conflict), and nothing is installed for it.
#[tokio::test]
async fn install_of_another_version_is_refused_while_pinned() {
    let rig = Rig::new();
    let (_url, _hits) = npm_agent_and_counting_registry(&rig).await;
    let service = rig.service();
    service.pin(pin_request(Some("1.0.0"), None)).expect("pin the installed version");
    let err = service.install(install_request(Some("1.3.0"))).expect_err("a pinned agent refuses 1.3.0");
    assert!(matches!(err.0.code, ErrorCode::Conflict), "refusal is a conflict");
    let layout = dirigent_catalog::Layout::new(rig.config.data_dir.clone());
    let platform = dirigent_catalog::PlatformKey::host().expect("host").as_str().to_owned();
    assert!(!layout.install_dir(&id(), "1.3.0", &platform).exists(), "nothing was installed for 1.3.0");
}

// Test 2: an install of the pinned version is accepted.
#[tokio::test]
async fn install_of_the_pinned_version_is_accepted() {
    let rig = Rig::new();
    let (_url, _hits) = npm_agent_and_counting_registry(&rig).await;
    let service = rig.service();
    service.pin(pin_request(Some("1.0.0"), None)).expect("pin");
    service.install(install_request(Some("1.0.0"))).expect("1.0.0 is the pinned version");
}

// Test 3: removing a pin without the confirm text is refused and the pin stays; with it, the pin is removed.
#[tokio::test]
async fn unpin_without_confirm_is_refused_and_pin_is_kept() {
    let rig = Rig::new();
    let (_url, _hits) = npm_agent_and_counting_registry(&rig).await;
    let service = rig.service();
    service.pin(pin_request(Some("1.0.0"), None)).expect("pin");
    let err = service.pin(pin_request(None, None)).expect_err("unpin needs confirm");
    assert!(matches!(err.0.code, ErrorCode::BadRequest));
    let entry = service.entry(&id()).expect("entry");
    assert_eq!(entry.state.pinned_version.as_deref(), Some("1.0.0"), "pin unchanged");
    service.pin(pin_request(None, Some("unpin npmish"))).expect("unpin with the confirm text");
    let entry = service.entry(&id()).expect("entry");
    assert_eq!(entry.state.pinned_version, None, "pin removed");
}

// Test 4: the version strings a pin may name, and the unpin confirm text.
#[test]
fn version_strings_and_unpin_confirm_are_checked() {
    for good in ["1.2.0", "2026.12-rc_1", "1.0.0+build.7"] {
        assert!(validate_version(good).is_ok(), "{good} is valid");
    }
    for bad in ["", "v1.2.0", "1.0 0", "../x", "-1"] {
        assert!(validate_version(bad).is_err(), "{bad:?} is invalid");
    }
    assert_eq!(unpin_confirm_text(&id()), "unpin npmish");
    assert!(check_unpin(&id(), Some("unpin npmish")).is_ok());
    assert!(check_unpin(&id(), Some("unpin other")).is_err());
    assert!(check_unpin(&id(), None).is_err());
    assert!(check_install(Some("1.0.0"), Some("1.3.0")).is_err());
    assert!(check_install(Some("1.0.0"), None).is_ok());
    assert!(check_install(None, Some("1.3.0")).is_ok());
}
