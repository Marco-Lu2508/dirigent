//! Acceptance tests of PB0 (P4 plan `P4-browser-tasks-1.md`): round trips of every new type (1), the golden wire forms (2),
//! the browser settings defaults and compatibility (3), the settings validation rules (4) and the secret references (5).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fmt::Debug;

use dirigent_types::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Serialises `value`, decodes it again and checks that the result is equal.
fn round_trip<T>(value: &T)
where
    T: Serialize + DeserializeOwned + PartialEq + Debug,
{
    let text = serde_json::to_string(value).expect("serialise");
    let back: T = serde_json::from_str(&text).expect("decode");
    assert_eq!(&back, value, "round trip of {text}");
}

/// Decodes `text` into `T`, re-serialises it pretty-printed with a final newline and compares the bytes.
fn golden<T>(file: &str, text: &str)
where
    T: Serialize + DeserializeOwned + Debug,
{
    let value: T = serde_json::from_str(text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut expected = serde_json::to_string_pretty(&value).expect("serialise");
    expected.push('\n');
    assert_eq!(text, expected, "{file} does not re-serialise byte for byte");
}

fn rect() -> Rect {
    Rect { x: 1.0, y: 2.0, w: 30.0, h: 10.0 }
}

fn tab() -> TabId {
    TabId::new("t1")
}

fn frame() -> BrowserFrame {
    BrowserFrame {
        tab: tab(),
        seq: 3,
        width: 800,
        height: 600,
        jpeg_base64: "AAEC".to_owned(),
        cursor: Some((1.5, 2.0)),
    }
}

fn canvas_item() -> CanvasItem {
    CanvasItem {
        id: 7,
        kind: CanvasKind::Chat,
        x: 0.0,
        y: 0.0,
        w: 200.0,
        h: 120.0,
        z: 1,
        ref_id: "s1".to_owned(),
    }
}

fn mcp_server(env: &str) -> McpServer {
    McpServer {
        name: "docs".to_owned(),
        transport: McpTransport::Http { url: "https://mcp.example.test/rpc".to_owned() },
        env_refs: BTreeMap::from([("GITHUB_TOKEN".to_owned(), SecretRef(env.to_owned()))]),
    }
}

/// Test 1: every new type round-trips through `serde_json` with a hand-built value.
#[test]
fn every_new_type_round_trips() {
    round_trip(&TabId::new("t1"));
    round_trip(&BrowserSettings::default());
    round_trip(&BrowserAction::Click { x: 10.5, y: 20.0 });
    round_trip(&ActionResult {
        ok: true,
        url: "https://example.test/".to_owned(),
        title: "Example".to_owned(),
    });
    round_trip(&frame());
    round_trip(&BrowserEvent::TabOpened { tab: tab(), session: SessionId::new("s1") });
    round_trip(&Annotation {
        id: 1,
        tab: tab(),
        selector: "#btn".to_owned(),
        text: "Save".to_owned(),
        note: "check the label".to_owned(),
        rect: rect(),
    });
    round_trip(&PageShare {
        tab: tab(),
        url: "https://example.test/".to_owned(),
        title: "Example".to_owned(),
        errors: vec![ConsoleError { level: "error".to_owned(), message: "boom".to_owned() }],
        snapshot_base64: None,
    });
    round_trip(&BoardId::new("b1"));
    round_trip(&canvas_item());
    round_trip(&CanvasEvent::Removed { id: 7 });
    round_trip(&McpTransport::Stdio {
        command: "/usr/bin/mcp-server".to_owned(),
        args: vec!["--stdio".to_owned()],
        cwd: None,
    });
    round_trip(&mcp_server("secret://github-token"));
    round_trip(&McpScanHit {
        agent: "hermes".to_owned(),
        path: "config.yaml".to_owned(),
        server: mcp_server("secret://a"),
    });
    round_trip(&RegistryHit {
        name: "docs".to_owned(),
        description: "Docs server".to_owned(),
        source_url: "https://example.test/docs".to_owned(),
    });
    round_trip(&Capability {
        kind: CapabilityKind::Skill,
        name: "review".to_owned(),
        version: Some("1.0.0".to_owned()),
        source: "/home/example/skills/review".to_owned(),
        enabled: true,
    });
    round_trip(&CapabilityInventory {
        agent: "hermes".to_owned(),
        captured_at: "2026-12-06T09:00:00Z".to_owned(),
        items: vec![],
    });
    round_trip(&SkillPackManifest {
        name: "example-pack".to_owned(),
        version: "1.0.0".to_owned(),
        agent: "hermes".to_owned(),
        files: vec![PackFile { path: "SKILL.md".to_owned(), sha256: "0".repeat(64) }],
    });
    round_trip(&UiSpec { version: 1, root: UiNode::Text { value: "hi".to_owned() } });
}

/// Test 2: the golden files decode and re-serialise to the same bytes.
#[test]
fn golden_wire_forms_match() {
    golden::<BrowserAction>("browser_action_click.json", include_str!("golden_p4/browser_action_click.json"));
    golden::<BrowserAction>("browser_action_type.json", include_str!("golden_p4/browser_action_type.json"));
    golden::<BrowserAction>("browser_action_key.json", include_str!("golden_p4/browser_action_key.json"));
    golden::<BrowserAction>(
        "browser_action_scroll.json",
        include_str!("golden_p4/browser_action_scroll.json"),
    );
    golden::<BrowserAction>(
        "browser_action_navigate.json",
        include_str!("golden_p4/browser_action_navigate.json"),
    );
    golden::<BrowserAction>("browser_action_wait.json", include_str!("golden_p4/browser_action_wait.json"));
    golden::<BrowserEvent>(
        "browser_event_tab_opened.json",
        include_str!("golden_p4/browser_event_tab_opened.json"),
    );
    golden::<BrowserEvent>(
        "browser_event_tab_closed.json",
        include_str!("golden_p4/browser_event_tab_closed.json"),
    );
    golden::<BrowserEvent>("browser_event_frame.json", include_str!("golden_p4/browser_event_frame.json"));
    golden::<BrowserEvent>(
        "browser_event_takeover.json",
        include_str!("golden_p4/browser_event_takeover.json"),
    );
    golden::<BrowserEvent>(
        "browser_event_blocked.json",
        include_str!("golden_p4/browser_event_blocked.json"),
    );
    golden::<Annotation>("annotation.json", include_str!("golden_p4/annotation.json"));
    golden::<PageShare>("page_share.json", include_str!("golden_p4/page_share.json"));
    golden::<CanvasItem>("canvas_item.json", include_str!("golden_p4/canvas_item.json"));
    golden::<CanvasEvent>("canvas_event_moved.json", include_str!("golden_p4/canvas_event_moved.json"));
    golden::<CanvasEvent>("canvas_event_added.json", include_str!("golden_p4/canvas_event_added.json"));
    golden::<CanvasEvent>("canvas_event_removed.json", include_str!("golden_p4/canvas_event_removed.json"));
    golden::<McpTransport>("mcp_transport_stdio.json", include_str!("golden_p4/mcp_transport_stdio.json"));
    golden::<McpTransport>("mcp_transport_http.json", include_str!("golden_p4/mcp_transport_http.json"));
    golden::<McpServer>("mcp_server.json", include_str!("golden_p4/mcp_server.json"));
    golden::<CapabilityInventory>(
        "capability_inventory.json",
        include_str!("golden_p4/capability_inventory.json"),
    );
    golden::<SkillPackManifest>(
        "skill_pack_manifest.json",
        include_str!("golden_p4/skill_pack_manifest.json"),
    );
    golden::<UiSpec>("ui_spec.json", include_str!("golden_p4/ui_spec.json"));
}

/// Test 3: the defaults of the browser settings, and a settings document without the key decodes to them.
#[test]
fn browser_settings_defaults_and_compatibility() {
    let defaults = BrowserSettings::default();
    assert_eq!(defaults.max_tabs_per_session, 4);
    assert_eq!(defaults.frame_fps, 10);
    assert_eq!(defaults.allow_hosts, Vec::<String>::new());
    assert_eq!(defaults.download_limit_bytes, 52_428_800);
    let settings: Settings = serde_json::from_str("{}").expect("empty settings decode");
    assert_eq!(settings.browser, defaults);
    let text = serde_json::to_string(&Settings::default()).expect("serialise");
    assert!(text.contains("\"browser\""), "the browser section is always written");
}

/// Test 4: the browser settings ranges and the allow-list form.
#[test]
fn browser_settings_validation() {
    BrowserSettings::default().validate().expect("defaults pass");
    BrowserSettings { frame_fps: 15, ..BrowserSettings::default() }.validate().expect("15 passes");
    assert!(BrowserSettings { frame_fps: 0, ..BrowserSettings::default() }.validate().is_err());
    assert!(BrowserSettings { frame_fps: 16, ..BrowserSettings::default() }.validate().is_err());
    let many =
        BrowserSettings { allow_hosts: vec!["example.test".to_owned(); 201], ..BrowserSettings::default() };
    assert!(many.validate().is_err(), "201 entries");
    let spaced = BrowserSettings { allow_hosts: vec!["a b".to_owned()], ..BrowserSettings::default() };
    assert!(spaced.validate().is_err(), "a space is not a host");
    let suffix =
        BrowserSettings { allow_hosts: vec!["*.example.test".to_owned()], ..BrowserSettings::default() };
    suffix.validate().expect("a suffix pattern passes");
}

/// The settings patch refuses a bad browser value at its path.
#[test]
fn browser_settings_patch_is_checked() {
    let patch = serde_json::json!({ "browser": { "frame_fps": 16 } });
    let error = Settings::default().apply_patch(&patch).expect_err("16 is refused");
    assert!(error.to_string().contains("browser.frame_fps"), "{error}");
    let ok = serde_json::json!({ "browser": { "frame_fps": 12 } });
    assert_eq!(Settings::default().apply_patch(&ok).expect("12 passes").browser.frame_fps, 12);
}

/// Test 5: a `secret://` reference is the only value accepted, and a plain value never passes validation.
#[test]
fn secret_refs_accept_only_references() {
    assert!(SecretRef("sk-123".to_owned()).validate().is_err());
    SecretRef("secret://github-token".to_owned()).validate().expect("a reference passes");
    let with_value = mcp_server("secret://github-token token=xyz");
    assert!(with_value.validate().is_err(), "a value after the reference is refused");
    let text = serde_json::to_string(&mcp_server("secret://github-token")).expect("serialise");
    assert!(text.contains("secret://github-token"));
    assert!(!text.contains("xyz"));
}

/// Test 5 (types): a valid server validates, and a bad name is refused.
#[test]
fn mcp_server_validates_name_and_refs() {
    mcp_server("secret://github-token").validate().expect("valid server passes");
    let bad_name = McpServer { name: "Docs Server".to_owned(), ..mcp_server("secret://a") };
    assert!(bad_name.validate().is_err());
    for key in ["", "1TOKEN", "A-B", "A B", "A=B", "A\0B", &"K".repeat(65)] {
        let bad_key = McpServer {
            env_refs: BTreeMap::from([(key.to_owned(), SecretRef("secret://a".to_owned()))]),
            ..mcp_server("secret://a")
        };
        assert!(bad_key.validate().is_err(), "env key {key:?} must be refused");
    }
    let longest = McpServer {
        env_refs: BTreeMap::from([("_".repeat(64), SecretRef("secret://a".to_owned()))]),
        ..mcp_server("secret://a")
    };
    longest.validate().expect("a 64 character key passes");
}
