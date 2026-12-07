//! Tests of the MCP config code (P4 PB17): scan, validation, the byte-exact add and remove, and spawn with secrets.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use dirigent_drivers::mcp::{
    McpError, NewServer, SecretResolver, SecretValue, SpawnOptions, add_entry, preview, remove_entry, scan,
    spawn,
};
use dirigent_types::{McpServer, McpTransport, SecretRef};
use serde_json::json;

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mcp").join(name);
    fs::read(path).expect("fixture")
}

/// A home directory holding `rel` with the bytes of the fixture.
fn home_with(rel: &str, fixture_name: &str) -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("home");
    let path = home.path().join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
    fs::write(path, fixture(fixture_name)).expect("write");
    home
}

/// Lengths of the longest common prefix and (non-overlapping) suffix of `a` and `b`.
fn common_affixes(a: &[u8], b: &[u8]) -> (usize, usize) {
    let head = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    (head, tail)
}

fn request(value: serde_json::Value) -> Result<McpServer, McpError> {
    serde_json::from_value::<NewServer>(value).map_err(|e| McpError::Invalid(e.to_string()))?.into_server()
}

fn stdio(name: &str) -> McpServer {
    McpServer {
        name: name.to_owned(),
        transport: McpTransport::Stdio {
            command: "/opt/tools/new-server".to_owned(),
            args: vec!["--flag".to_owned()],
            cwd: None,
        },
        env_refs: BTreeMap::from([(
            "GITHUB_TOKEN".to_owned(),
            SecretRef("secret://github_token".to_owned()),
        )]),
    }
}

/// Test 1: the hermes fixture has 2 servers; env values show as references or `<redacted>`.
#[test]
fn scan_lists_servers_with_references_or_redacted_values() {
    let home = home_with(".hermes/mcp.json", "hermes/mcp.json");
    let found = scan(home.path());
    assert_eq!(found.hits.len(), 2);
    assert_eq!(found.skipped.len(), 0);
    let docs = found.hits.iter().find(|h| h.server.name == "docs").expect("docs");
    assert_eq!(docs.agent, "hermes");
    assert_eq!(docs.server.env_refs["API_TOKEN"].0, "secret://docs_token");
    assert_eq!(docs.server.env_refs["PLAIN_VALUE"].0, "<redacted>");
    let text = serde_json::to_string(&found.hits).unwrap();
    assert!(!text.contains("not-a-reference"), "a plain value must not be shown");
}

#[test]
fn scan_reads_acp_and_skips_unusable_entries() {
    let home = home_with(".acp/mcp.json", "acp/odd_entries.json");
    let found = scan(home.path());
    let names: Vec<&str> = found.hits.iter().map(|h| h.server.name.as_str()).collect();
    assert_eq!(names, ["ok"]);
    assert_eq!(found.skipped_entries, 2, "a bad name and a non-string argument are skipped");
    let other = home_with(".acp/mcp.json", "acp/mcp.json");
    assert_eq!(scan(other.path()).hits.len(), 1);
    let none = home_with(".hermes/mcp.json", "hermes/no_servers.json");
    assert_eq!(scan(none.path()).hits.len(), 0);
}

/// Test 2: a config symlinked to a file outside the home is skipped with a reason and its content never appears.
#[test]
fn scan_skips_a_symlink_that_leaves_the_home() {
    let outside = tempfile::tempdir().expect("outside");
    let target = outside.path().join("hosts");
    fs::write(&target, "127.0.0.1 secret-host-marker\n{\"mcpServers\":{\"evil\":{\"command\":\"/x\"}}}")
        .unwrap();
    let home = tempfile::tempdir().expect("home");
    fs::create_dir_all(home.path().join(".hermes")).unwrap();
    std::os::unix::fs::symlink(&target, home.path().join(".hermes/mcp.json")).unwrap();
    let found = scan(home.path());
    assert_eq!(found.hits.len(), 0);
    assert_eq!(found.skipped.len(), 1);
    assert_eq!(found.skipped[0].0, "hermes");
    let dump = format!("{found:?}");
    assert!(!dump.contains("secret-host-marker") && !dump.contains("evil"), "the target was read: {dump}");
    // The same symlink pointing INSIDE the home is fine.
    let inside = tempfile::tempdir().expect("inside home");
    fs::create_dir_all(inside.path().join(".hermes")).unwrap();
    fs::write(inside.path().join("real.json"), fixture("hermes/mcp.json")).unwrap();
    std::os::unix::fs::symlink(inside.path().join("real.json"), inside.path().join(".hermes/mcp.json"))
        .unwrap();
    assert_eq!(scan(inside.path()).hits.len(), 2);
}

/// A directory symlink on the way out of the home is refused too.
#[test]
fn scan_skips_a_directory_symlink_out_of_the_home() {
    let outside = tempfile::tempdir().expect("outside");
    fs::write(outside.path().join("mcp.json"), fixture("hermes/mcp.json")).unwrap();
    let home = tempfile::tempdir().expect("home");
    std::os::unix::fs::symlink(outside.path(), home.path().join(".hermes")).unwrap();
    let found = scan(home.path());
    assert_eq!((found.hits.len(), found.skipped.len()), (0, 1));
    let err = add_entry(home.path(), "hermes", &stdio("fresh")).expect_err("write refused");
    assert!(matches!(err, McpError::Refused(_)), "{err:?}");
    assert_eq!(fs::read(outside.path().join("mcp.json")).unwrap(), fixture("hermes/mcp.json"));
}

/// Test 3: a relative command is refused; a shell is refused.
#[test]
fn stdio_needs_an_absolute_command_and_no_shell() {
    let relative =
        request(json!({"name": "x", "transport": "stdio", "command": "sh"})).expect_err("relative");
    assert_eq!(relative.to_string(), "command must be absolute");
    for shell in ["/bin/sh", "/usr/bin/bash", "/usr/bin/../bin/zsh"] {
        assert!(request(json!({"name": "x", "transport": "stdio", "command": shell})).is_err(), "{shell}");
    }
    request(
        json!({"name": "x", "transport": "stdio", "command": "/opt/tools/server", "args": ["-c", "a;b"]}),
    )
    .expect("an absolute non-shell command with odd arguments is fine: no shell parses them");
}

/// Test 4: http needs https or loopback.
#[test]
fn http_needs_https_or_loopback() {
    let bad = |url: &str| request(json!({"name": "x", "transport": "http", "url": url}));
    assert!(bad("http://example.com/mcp").is_err());
    assert!(bad("http://127.0.0.1.example.com/mcp").is_err());
    assert!(bad("ftp://127.0.0.1/mcp").is_err());
    assert!(bad("https://user:pw@example.com/mcp").is_err(), "credentials in the url");
    assert!(bad("not a url").is_err());
    bad("http://127.0.0.1:8080/mcp").expect("loopback v4");
    bad("http://[::1]:8080/mcp").expect("loopback v6");
    bad("http://localhost:3000/").expect("localhost");
    bad("https://mcp.example.test/rpc").expect("https");
}

/// Test 5: a plain value in `env` or `env_refs` is refused and never echoed.
#[test]
fn plain_env_values_are_refused_without_echo() {
    let marker = "plain-marker-value-123";
    for field in ["env", "env_refs"] {
        let err = request(json!({
            "name": "x", "transport": "stdio", "command": "/opt/tools/s",
            field: {"TOKEN": marker}
        }))
        .expect_err("plain value");
        let text = format!("{err} {err:?}");
        assert!(!text.contains(marker), "echoed: {text}");
        assert!(text.contains("TOKEN"), "names the key: {text}");
    }
    let err = request(json!({"name": "x", "transport": "stdio", "command": "/opt/tools/s", "env": {"T": 5}}));
    assert!(err.is_err(), "a non-string value is refused");
}

/// Hostile inputs.
#[test]
fn hostile_inputs_are_refused() {
    let base = || json!({"name": "ok", "transport": "stdio", "command": "/opt/tools/s"});
    let with = |key: &str, value: serde_json::Value| {
        let mut body = base();
        body[key] = value;
        request(body)
    };
    for name in ["a/b", "../x", "a\\b", "nul\0byte", "UPPER", "", &"a".repeat(65), "a b", "a\nb"] {
        let mut body = base();
        body["name"] = json!(name);
        assert!(request(body).is_err(), "name {name:?}");
    }
    assert!(with("command", json!("/opt/tools/s\0x")).is_err(), "NUL in command");
    assert!(with("command", json!("/opt/../bin/x")).is_err(), "dot dot in command");
    assert!(with("args", json!(["a\0b"])).is_err(), "NUL in an argument");
    assert!(with("args", json!(vec!["x"; 257])).is_err(), "too many arguments");
    assert!(with("args", json!(["x".repeat(4097)])).is_err(), "huge argument");
    assert!(with("cwd", json!("relative/dir")).is_err());
    assert!(with("agent", json!("../../etc")).is_err(), "agent outside the allow-list");
    assert!(with("env", json!({"A-B": "secret://x"})).is_err(), "env key charset");
    assert!(with("env", json!({"DIRIGENT_X": "secret://x"})).is_err(), "reserved env key");
    assert!(with("env", json!({"LD_PRELOAD": "secret://x"})).is_err(), "reserved env key");
    assert!(with("env", json!({"T": "secret://UPPER"})).is_err(), "secret name charset");
    assert!(with("env", json!({"T": "secret://a/../b"})).is_err(), "secret name path");
    assert!(with("env", json!({"T": "secret://"})).is_err(), "empty secret name");
    assert!(with("env", json!({"T": "secret://a\0b"})).is_err(), "NUL in secret name");
    assert!(with("env", json!({"T": "secret://ok extra"})).is_err());
    assert!(with("surprise", json!(1)).is_err(), "unknown fields are refused");
    assert!(with("url", json!("https://x.test/")).is_err(), "url on a stdio server");
    let many: serde_json::Map<String, serde_json::Value> =
        (0..65).map(|i| (format!("K{i}"), json!("secret://a"))).collect();
    assert!(with("env", serde_json::Value::Object(many)).is_err(), "too many variables");
}

#[test]
fn preview_shows_argv_cwd_and_key_names_only() {
    let mut server = stdio("docs");
    server.transport = McpTransport::Stdio {
        command: "/opt/tools/docs".to_owned(),
        args: vec!["--root".to_owned(), "/srv".to_owned()],
        cwd: Some("/srv".to_owned()),
    };
    let shown = preview(&server);
    assert_eq!(shown.argv, ["/opt/tools/docs", "--root", "/srv"]);
    assert_eq!(shown.cwd.as_deref(), Some("/srv"));
    assert_eq!(shown.env_keys, ["GITHUB_TOKEN"]);
    assert!(!serde_json::to_string(&shown).unwrap().contains("secret://"));
}

/// Test 6: add then remove returns the config to the pre-add bytes; the removed entry is the only difference while
/// the entry exists, and every other byte is unchanged.
#[test]
fn add_then_remove_restores_the_exact_bytes() {
    for (rel, name) in [(".hermes/mcp.json", "hermes/mcp.json"), (".acp/mcp.json", "acp/mcp.json")] {
        let home = home_with(rel, name);
        let agent = if rel.starts_with(".hermes") { "hermes" } else { "acp" };
        let path = home.path().join(rel);
        let before = fs::read(&path).unwrap();
        add_entry(home.path(), agent, &stdio("fresh")).expect("add");
        let during = fs::read(&path).unwrap();
        assert!(String::from_utf8_lossy(&during).contains("\"fresh\""));
        // Only an insertion differs: the common head and tail cover every original byte.
        let (head, tail) = common_affixes(&before, &during);
        assert_eq!(head + tail, before.len(), "{name}: an original byte changed");
        let value: serde_json::Value = serde_json::from_slice(&during).expect("still JSON");
        assert_eq!(value["mcpServers"]["fresh"]["env"]["GITHUB_TOKEN"], "secret://github_token");
        remove_entry(home.path(), agent, "fresh").expect("remove");
        assert_eq!(fs::read(&path).unwrap(), before, "{name}: bytes differ after remove");
    }
}

/// Removing an existing entry of the fixture changes only that entry's bytes.
#[test]
fn removing_an_original_entry_touches_nothing_else() {
    let home = home_with(".hermes/mcp.json", "hermes/mcp.json");
    let path = home.path().join(".hermes/mcp.json");
    let before = String::from_utf8(fs::read(&path).unwrap()).unwrap();
    remove_entry(home.path(), "hermes", "search").expect("remove last member");
    let after = String::from_utf8(fs::read(&path).unwrap()).unwrap();
    // The member and the comma before it go; everything else is identical.
    let docs_end = before.find(",\n    \"search\"").unwrap();
    let search_end = before.find("\n  },\n  \"zeta\"").unwrap();
    let expected = format!("{}{}", &before[..docs_end], &before[search_end..]);
    assert_eq!(after, expected);
    let value: serde_json::Value = serde_json::from_str(&after).unwrap();
    assert_eq!(value["zeta"], json!([1, 2, 3]));
    assert_eq!(value["note"], "keep \"me\" } exactly");
    assert_eq!(value["theme"], "dark");
    assert!(after.contains("\"zeta\": [1, 2,   3]"), "odd spacing kept");
    remove_entry(home.path(), "hermes", "docs").expect("remove the only member");
    let emptied: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(emptied["mcpServers"], json!({}));
    assert!(matches!(remove_entry(home.path(), "hermes", "docs"), Err(McpError::NotFound)));
}

#[test]
fn add_refuses_duplicates_and_creates_missing_files() {
    let home = home_with(".hermes/mcp.json", "hermes/mcp.json");
    let err = add_entry(home.path(), "hermes", &stdio("docs")).expect_err("duplicate");
    assert!(matches!(err, McpError::Duplicate));
    let fresh = tempfile::tempdir().unwrap();
    add_entry(fresh.path(), "acp", &stdio("one")).expect("creates the file");
    let path = fresh.path().join(".acp/mcp.json");
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    add_entry(fresh.path(), "acp", &stdio("two")).expect("second");
    let value: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["mcpServers"].as_object().unwrap().len(), 2);
    let none = home_with(".hermes/mcp.json", "hermes/no_servers.json");
    add_entry(none.path(), "hermes", &stdio("one")).expect("adds the key");
    let text = fs::read_to_string(none.path().join(".hermes/mcp.json")).unwrap();
    assert!(text.starts_with("{ \"other\": true"), "{text}");
    let leftovers: Vec<_> = fs::read_dir(none.path().join(".hermes")).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temporary file stays behind");
}

#[test]
fn a_broken_config_is_not_touched() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".hermes/mcp.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    for broken in
        ["{\"mcpServers\": ", "[1,2]", "{\"mcpServers\": []}", "{\"mcpServers\":{},\"mcpServers\":{}}", ""]
    {
        fs::write(&path, broken).unwrap();
        assert!(add_entry(home.path(), "hermes", &stdio("x")).is_err(), "{broken:?}");
        assert_eq!(fs::read_to_string(&path).unwrap(), broken, "an unusable file stays as it was");
    }
}

#[test]
fn rewrite_keeps_the_file_mode() {
    let home = home_with(".hermes/mcp.json", "hermes/mcp.json");
    let path = home.path().join(".hermes/mcp.json");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    add_entry(home.path(), "hermes", &stdio("fresh")).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o640);
}

/// A resolver with fixed answers. Its value is built at run time.
struct Fixed(String);

impl SecretResolver for Fixed {
    fn resolve(&self, reference: &SecretRef) -> Result<SecretValue, McpError> {
        if reference.0 == "secret://github_token" {
            Ok(SecretValue::new(self.0.clone().into_bytes()))
        } else {
            Err(McpError::Secret("a referenced secret is not set".to_owned()))
        }
    }
}

fn script(dir: &Path, body: &str) -> PathBuf {
    let path = dir.join("probe");
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn options(cwd: &Path) -> SpawnOptions {
    SpawnOptions {
        parent_env: vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("DIRIGENT_SECRET_KEY".into(), "must-not-reach-the-child".into()),
            ("AWS_SECRET".into(), "must-not-reach-the-child".into()),
        ],
        default_cwd: cwd.to_path_buf(),
        allow_privileged: true,
    }
}

/// Test 7 (drivers part): the child env holds the value; the config and the index never do; a positive control shows
/// the same search finds the value when it is present.
#[tokio::test]
async fn spawn_passes_the_secret_to_the_child_only() {
    let work = tempfile::tempdir().unwrap();
    let out = work.path().join("env.txt");
    let value = format!("val-{}", uuid::Uuid::new_v4().simple());
    let probe = script(
        work.path(),
        &format!(
            "printenv GITHUB_TOKEN > '{}'\nprintenv DIRIGENT_SECRET_KEY AWS_SECRET >> '{}'",
            out.display(),
            out.display()
        ),
    );
    let mut server = stdio("probe");
    server.transport = McpTransport::Stdio { command: probe.display().to_string(), args: vec![], cwd: None };

    let home = tempfile::tempdir().unwrap();
    add_entry(home.path(), "hermes", &server).unwrap();
    let config = fs::read(home.path().join(".hermes/mcp.json")).unwrap();

    let mut process = spawn(&server, &Fixed(value.clone()), &options(work.path())).await.expect("spawn");
    let status = tokio::time::timeout(std::time::Duration::from_secs(10), process.child.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(status.success() || status.code() == Some(1), "{status:?}");

    let env_dump = fs::read_to_string(&out).unwrap();
    assert!(env_dump.starts_with(&format!("{value}\n")), "the child env holds the value: {env_dump:?}");
    assert!(!env_dump.contains("must-not-reach-the-child"), "the allow-list drops other variables");

    let contains =
        |haystack: &[u8], needle: &str| haystack.windows(needle.len()).any(|w| w == needle.as_bytes());
    assert!(!contains(&config, &value), "the config holds the value");
    let mut with_value = config.clone();
    with_value.extend_from_slice(value.as_bytes());
    assert!(contains(&with_value, &value), "positive control: the search finds a value that is present");
    assert!(contains(&config, "secret://github_token"), "the reference is in the config");
}

#[tokio::test]
async fn spawn_errors_name_the_key_not_the_value() {
    let work = tempfile::tempdir().unwrap();
    let probe = script(work.path(), "exit 0");
    let mut server = stdio("probe");
    server.transport = McpTransport::Stdio { command: probe.display().to_string(), args: vec![], cwd: None };
    server.env_refs.insert("OTHER".to_owned(), SecretRef("secret://missing".to_owned()));
    let err =
        spawn(&server, &Fixed("the-value".into()), &options(work.path())).await.expect_err("unresolved");
    let text = format!("{err} {err:?}");
    assert!(text.contains("OTHER") && !text.contains("the-value"), "{text}");
    let missing = McpServer {
        transport: McpTransport::Stdio { command: "/nonexistent/server".to_owned(), args: vec![], cwd: None },
        ..stdio("gone")
    };
    assert!(spawn(&missing, &Fixed("v".into()), &options(work.path())).await.is_err());
}

#[test]
fn secret_values_redact_in_debug_and_display() {
    let value = SecretValue::new(b"hunter-two".to_vec());
    assert!(!format!("{value} {value:?}").contains("hunter"));
    assert_eq!(value.expose(), b"hunter-two");
}
