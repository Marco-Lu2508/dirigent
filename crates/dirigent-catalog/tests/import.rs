#![allow(clippy::unwrap_used, clippy::expect_used)]
// Short names (`d`, `a`, `b`) mirror the registry fixture ids in the test bodies.
#![allow(clippy::many_single_char_names)]

//! Acceptance tests for the import engine (CAT-4 tests 1-9). Every test uses the synthetic fixture, inline JSON or a
//! 127.0.0.1 server. None downloads the live registry.

use std::collections::{BTreeMap, HashSet};

use dirigent_catalog::import::{
    CommandOptions, ImportError, RegistryClient, parse_registry, registry_to_spec, registry_views,
    spec_from_command_line, spec_from_distribution,
};
use dirigent_catalog::{Catalog, PlatformKey};
use dirigent_types::catalog::{InstallSpec, LintLevel};
use dirigent_types::ids::AgentId;
use serde_json::json;

const FIXTURE: &str = include_str!("fixtures/registry-sample.json");

fn linux() -> PlatformKey {
    PlatformKey::parse("linux-x86_64").expect("key")
}

fn musl() -> PlatformKey {
    PlatformKey::parse("linux-x86_64-musl").expect("key")
}

fn doc() -> dirigent_catalog::import::RegistryDoc {
    parse_registry(FIXTURE).expect("fixture parses")
}

fn agent<'a>(
    doc: &'a dirigent_catalog::import::RegistryDoc,
    id: &str,
) -> &'a dirigent_catalog::import::RegistryAgent {
    doc.agents.iter().find(|a| a.id == id).expect("agent in fixture")
}

fn binary_keys(spec: &dirigent_types::catalog::AgentSpec) -> Vec<String> {
    spec.install
        .iter()
        .filter_map(|i| match i {
            InstallSpec::Binary(b) => Some(b.targets.keys().cloned().collect::<Vec<_>>()),
            _ => None,
        })
        .flatten()
        .collect()
}

/// Test 1: the sample parses; an unknown top-level field is ignored; a broken agent is skipped with a warning.
#[test]
fn test1_sample_parses_and_skips_broken_agent() {
    let d = doc();
    assert_eq!(d.agents.len(), 12);
    assert_eq!(d.warnings.len(), 1);
    assert!(d.warnings[0].contains("edge-broken"), "{:?}", d.warnings);
    let extra =
        r#"{"version":"9","future_field":{"x":1},"agents":[{"id":"a1","name":"A","distribution":{}}]}"#;
    let parsed = parse_registry(extra).expect("unknown field ignored");
    assert_eq!(parsed.agents.len(), 1);
    assert_eq!(parsed.version, "9");
}

/// Test 2: `claude-acp` gives a binary for host targets plus npm; a musl host keeps only `-musl` targets.
#[test]
fn test2_claude_acp_binary_and_npm_per_host() {
    let d = doc();
    let claude = agent(&d, "claude-acp");
    let spec = registry_to_spec(claude, &linux(), Catalog::builtin(), false).expect("converts").spec;
    assert_eq!(binary_keys(&spec), vec!["linux-x86_64".to_owned()]);
    assert!(spec.install.iter().any(|i| matches!(i, InstallSpec::Npm(_))));
    let spec_musl = registry_to_spec(claude, &musl(), Catalog::builtin(), false).expect("converts").spec;
    assert_eq!(binary_keys(&spec_musl), vec!["linux-x86_64-musl".to_owned()]);
}

/// Test 3: npx `@scope/name@1.2.3` splits; unpinned names are listed; uvx `pkg==1.0` and `pkg@1.0` give 1.0.
#[test]
fn test3_package_splitting_and_unpinned() {
    let d = doc();
    let gemini =
        registry_to_spec(agent(&d, "gemini"), &linux(), Catalog::builtin(), false).expect("converts");
    let npm = gemini.spec.install.iter().find_map(|i| match i {
        InstallSpec::Npm(n) => Some(n.clone()),
        _ => None,
    });
    let npm = npm.expect("npm method");
    assert_eq!(npm.package, "@google/gemini-cli");
    assert_eq!(npm.version, "0.71.1");
    assert_eq!(gemini.unpinned, Vec::<String>::new());

    let inline = parse_registry(
        r#"{"agents":[
          {"id":"edge-a","name":"A","distribution":{"npx":{"package":"edge-a"}}},
          {"id":"edge-b","name":"B","distribution":{"npx":{"package":"edge-b@latest"}}},
          {"id":"edge-c","name":"C","distribution":{"uvx":{"package":"edge-c==1.0"}}},
          {"id":"edge-d","name":"D","distribution":{"uvx":{"package":"edge-d@1.0"}}}
        ]}"#,
    )
    .expect("parses");
    let a =
        registry_to_spec(agent(&inline, "edge-a"), &linux(), Catalog::builtin(), false).expect("converts");
    let b =
        registry_to_spec(agent(&inline, "edge-b"), &linux(), Catalog::builtin(), false).expect("converts");
    assert_eq!(a.unpinned, vec!["edge-a".to_owned()]);
    assert_eq!(b.unpinned, vec!["edge-b".to_owned()]);
    let versions: Vec<String> = ["edge-c", "edge-d"]
        .iter()
        .map(|id| {
            let s = registry_to_spec(agent(&inline, id), &linux(), Catalog::builtin(), false)
                .expect("converts")
                .spec;
            match &s.install[0] {
                InstallSpec::Uv(u) => u.version.clone(),
                other => panic!("not uv: {other:?}"),
            }
        })
        .collect();
    assert_eq!(versions, vec!["1.0".to_owned(), "1.0".to_owned()]);
}

/// Test 4: a target without sha256 is counted in `missing_checksums` and its checksum stays `None`.
#[test]
fn test4_missing_checksum_counted() {
    let d = parse_registry(
        r#"{"agents":[{"id":"edge-bin","name":"Bin","version":"1.2.3","distribution":{"binary":{
          "linux-x86_64":{"archive":"https://example.test/bin.tar.gz","cmd":"./bin"}}}}]}"#,
    )
    .expect("parses");
    let imported = registry_to_spec(&d.agents[0], &linux(), Catalog::builtin(), false).expect("converts");
    assert_eq!(imported.missing_checksums, 1);
    let InstallSpec::Binary(b) = &imported.spec.install[0] else { panic!("binary expected") };
    assert_eq!(b.targets["linux-x86_64"].sha256, None);
}

/// Test 5: views map `claude-acp` and `opencode-v2` onto built-ins, mark added ids, and mark Windows-only agents as
/// not running here.
#[test]
fn test5_views_built_in_added_and_runs_here() {
    let d = doc();
    let added: HashSet<String> = ["edge-unpinned-npx".to_owned()].into_iter().collect();
    let views = registry_views(&d, &linux(), Catalog::builtin(), &added);
    let find = |id: &str| views.iter().find(|v| v.registry_id == id).expect("view");
    assert_eq!(find("claude-acp").built_in_as, Some(AgentId::new("claude-code")));
    assert_eq!(find("opencode-v2").built_in_as, Some(AgentId::new("opencode")));
    assert!(find("edge-unpinned-npx").added);
    assert!(!find("gemini").added);
    assert!(!find("edge-windows-only").runs_here);
    assert!(find("gemini").runs_here);
}

/// Test 6 helper: a 127.0.0.1 registry that answers 200 with an `ETag`, or 304 when `If-None-Match` matches. It counts
/// the requests that carried the `ETag` header.
struct EtagRegistry {
    addr: std::net::SocketAddr,
    conditional: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl EtagRegistry {
    async fn start(body: &'static str, etag: &'static str) -> Self {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let conditional = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&conditional);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let counter = Arc::clone(&counter);
                tokio::spawn(async move {
                    let mut buf = vec![0_u8; 8192];
                    let n = socket.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                    let matches = head.lines().any(|l| l.starts_with("if-none-match:") && l.contains(etag));
                    if head.contains("if-none-match:") {
                        counter.fetch_add(1, Ordering::SeqCst);
                    }
                    let reply = if matches {
                        format!(
                            "HTTP/1.1 304 Not Modified\r\nETag: {etag}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nETag: {etag}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    let _ = socket.write_all(reply.as_bytes()).await;
                });
            }
        });
        Self { addr, conditional, task }
    }

    fn url(&self) -> String {
        format!("http://{}/registry.json", self.addr)
    }
}

impl Drop for EtagRegistry {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Test 6: first refresh stores snapshot and `ETag`; second sends `If-None-Match` and gets 304 with the count unchanged;
/// with the server stopped the refresh reports `offline` and the snapshot still serves.
#[tokio::test]
async fn test6_refresh_etag_304_and_offline() {
    let cache = tempfile::tempdir().expect("tempdir");
    let server = EtagRegistry::start(FIXTURE, "\"sample-1\"").await;
    let client = RegistryClient::new(cache.path().to_path_buf(), server.url()).expect("client");
    let first = client.refresh().await;
    assert!(!first.offline, "{first:?}");
    assert_eq!(first.count, 12);
    assert!(cache.path().join("registry.json").exists());
    assert_eq!(std::fs::read_to_string(cache.path().join(".etag")).expect("etag").trim(), "\"sample-1\"");

    let second = client.refresh().await;
    assert!(!second.offline);
    assert_eq!(second.count, 12);
    assert_eq!(
        server.conditional.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "second call sends If-None-Match"
    );

    let dead = RegistryClient::new(cache.path().to_path_buf(), "http://127.0.0.1:1/registry.json".into())
        .expect("client");
    drop(server);
    let offline = dead.refresh().await;
    assert!(offline.offline, "{offline:?}");
    assert_eq!(offline.count, 12);
    assert!(dead.snapshot().is_some(), "snapshot still serves");
}

/// Test 7: valid npx, uvx and binary distribution objects convert; http URL, `../cmd`, `^1.0.0`, `git+https://`,
/// a missing archive and an id equal to a built-in alias are rejected.
#[test]
fn test7_distribution_valid_and_rejected() {
    let id = AgentId::new("edge-dist");
    let npx = json!({"npx": {"package": "@scope/edge@1.2.3", "args": ["--acp"]}});
    assert!(spec_from_distribution(&id, "E", &npx, None, &linux(), false).is_ok());
    let uvx = json!({"uvx": {"package": "edge-py==1.0.0", "args": ["acp"]}});
    assert!(spec_from_distribution(&id, "E", &uvx, None, &linux(), false).is_ok());
    let bin = json!({"binary": {"linux-x86_64": {
        "archive": "https://example.test/edge.tar.gz", "cmd": "./edge",
        "sha256": "ab".repeat(32)}}});
    assert!(spec_from_distribution(&id, "E", &bin, Some("1.0.0"), &linux(), false).is_ok());

    let bad: Vec<(&str, serde_json::Value)> = vec![
        (
            "http url",
            json!({"binary": {"linux-x86_64": {"archive": "http://example.test/e.tar.gz", "cmd": "./e"}}}),
        ),
        (
            "../cmd",
            json!({"binary": {"linux-x86_64": {"archive": "https://example.test/e.tar.gz", "cmd": "../e"}}}),
        ),
        ("caret range", json!({"npx": {"package": "edge@^1.0.0"}})),
        ("git source", json!({"npx": {"package": "git+https://example.test/edge.git"}})),
        ("missing archive", json!({"binary": {"linux-x86_64": {"cmd": "./e"}}})),
    ];
    for (what, dist) in bad {
        let got = spec_from_distribution(&id, "E", &dist, Some("1.0.0"), &linux(), false);
        assert!(got.is_err(), "{what} must be rejected, got {got:?}");
    }
    let alias = AgentId::new("opencode-v2");
    let got = spec_from_distribution(&alias, "E", &npx, None, &linux(), false);
    assert!(matches!(got, Err(ImportError::Invalid(_))), "alias id must be rejected: {got:?}");
}

/// Test 8: command lines. Wrappers that keep stdin pass; TTY requests and `exec` without `-i` are errors; a plain
/// `ssh` and `sh -c` warn; quoting keeps one argument; an unbalanced quote, an empty line and a bad env name are errors.
#[test]
fn test8_command_lines() {
    let id = AgentId::new("edge-cmd");
    let env = BTreeMap::new();
    let opts = CommandOptions::default();
    let ok = |line: &str| spec_from_command_line(&id, "C", line, env.clone(), opts.clone());
    assert!(ok("ssh -T host -- agent acp").is_ok());
    assert!(ok("docker exec -i c agent acp").is_ok());
    assert!(ok("docker exec -it c agent").is_err(), "-it must be rejected");
    assert!(ok("docker exec c agent").is_err(), "exec without -i must be rejected");
    assert!(ok("kubectl exec c -- agent").is_err(), "kubectl exec without -i must be rejected");
    assert!(ok("ssh -tt host agent").is_err(), "ssh -tt must be rejected");

    let (plain_ssh, lints) = ok("ssh host agent").expect("ssh warns, not errors");
    assert!(lints.iter().any(|l| l.level == LintLevel::Warn), "ssh without -T must warn");
    assert!(plain_ssh.quirks.client_fs == Some(false), "ssh wrapper defaults client_fs to false");
    let (_, shell_lints) = ok("sh -c 'x'").expect("sh -c warns");
    assert!(shell_lints.iter().any(|l| l.level == LintLevel::Warn), "sh -c must warn");

    let (quoted, _) = ok(r#"agent "a b" c"#).expect("quoted argument");
    assert_eq!(quoted.launch.args, vec!["a b".to_owned(), "c".to_owned()]);
    assert!(ok("agent \"unclosed").is_err(), "unbalanced quote must be rejected");
    assert!(ok("   ").is_err(), "empty line must be rejected");
    let bad_env: BTreeMap<String, String> = [("lower".to_owned(), "x".to_owned())].into_iter().collect();
    assert!(
        spec_from_command_line(&id, "C", "agent acp", bad_env, opts.clone()).is_err(),
        "lowercase env name"
    );
}
