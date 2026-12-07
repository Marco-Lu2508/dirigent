#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Synthetic-data guard (PI9). Every JSON fixture under `tests/fixtures` must look synthetic: emails end in an example
//! domain, token-shaped strings are absent, and URLs point at example hosts. Real forge payloads carry public forge
//! URLs under a short list of keys (`html_url`, `web_url`, ...); those keys may name the public forge hosts. The same
//! URL under any other key fails, and an allowed key on an unknown host fails.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Domains that mark a value as synthetic. A host equal to one of them, or a subdomain of one, is an example host.
const EXAMPLE_DOMAINS: &[&str] = &["example.org", "example.com", "invalid"];
/// Public forge hosts, allowed only under the URL keys below (exact host match).
const PUBLIC_FORGE_HOSTS: &[&str] = &["github.com", "api.github.com", "docs.github.com", "gitlab.com"];
/// Keys whose URL values may name a public forge host. Children of a `_links` object are allowed `href` values too.
const URL_KEYS: &[&str] =
    &["html_url", "web_url", "details_url", "documentation_url", "url", "avatar_url", "clone_url", "ssh_url"];

/// Token prefixes. Built with `concat!` so that no key-shaped literal appears in this source file.
fn token_prefixes() -> [&'static str; 12] {
    [
        concat!("sk", "-"),
        concat!("sk", "_live_"),
        concat!("gh", "p_"),
        concat!("gh", "o_"),
        concat!("gh", "u_"),
        concat!("gh", "s_"),
        concat!("github", "_pat_"),
        concat!("gl", "pat-"),
        concat!("AK", "IA"),
        concat!("xox", "b-"),
        concat!("AI", "za"),
        concat!("Bear", "er "),
    ]
}

/// The host of a URL with a scheme, without user info or port.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = host_port.split(':').next()?;
    Some(host.to_ascii_lowercase())
}

/// True when `host` is one of the example domains or a subdomain of one.
fn is_example_host(host: &str) -> bool {
    EXAMPLE_DOMAINS.iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Checks one string value found under `key`. `under_links` is true below a `_links` object.
///
/// # Errors
/// A message naming the reason when the value looks real.
pub fn check_string(key: &str, under_links: bool, value: &str) -> Result<(), String> {
    if let Some(prefix) = token_prefixes().iter().find(|p| value.contains(**p)) {
        return Err(format!("token-shaped string (prefix {prefix:?})"));
    }
    for token in value.split(|c: char| c.is_whitespace() || "<>,;()\"'".contains(c)) {
        if token.contains("://") {
            let host = host_of(token).ok_or_else(|| "URL without host".to_owned())?;
            let key_allows_public = URL_KEYS.contains(&key) || (key == "href" && under_links);
            let allowed =
                is_example_host(&host) || (key_allows_public && PUBLIC_FORGE_HOSTS.contains(&host.as_str()));
            if !allowed {
                return Err(format!("URL on host {host} under key {key:?} looks real"));
            }
        } else if let Some((_, domain)) =
            token.rsplit_once('@').filter(|(_, d)| d.contains('.') && !is_example_host(d))
        {
            return Err(format!("email at {domain} looks real"));
        }
    }
    Ok(())
}

/// Walks a JSON value and checks every string it holds.
fn walk(key: &str, under_links: bool, value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (child_key, child) in map {
                walk(child_key, under_links || child_key == "_links", child, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                walk(key, under_links, item, found);
            }
        }
        Value::String(text) => {
            if let Err(reason) = check_string(key, under_links, text) {
                found.push(format!("key {key:?}: {reason}"));
            }
        }
        _ => {}
    }
}

/// Collects the `.json` files under `dir`, recursively, in sorted order.
fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> =
        fs::read_dir(dir).expect("read fixture dir").map(|e| e.expect("entry").path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            json_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "json") {
            out.push(path);
        }
    }
}

/// Scans every JSON file under `root`.
///
/// # Errors
/// One line per violation, prefixed by the file path.
pub fn scan_dir(root: &Path) -> Result<(), Vec<String>> {
    let mut files = Vec::new();
    json_files(root, &mut files);
    let mut violations = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("read fixture");
        let value: Value = serde_json::from_str(&text).expect("fixture is valid JSON");
        let mut found = Vec::new();
        walk("", false, &value, &mut found);
        violations.extend(found.into_iter().map(|reason| format!("{}: {reason}", file.display())));
    }
    if violations.is_empty() { Ok(()) } else { Err(violations) }
}

#[test]
fn widening_table_proves_the_allowance_is_not_a_hole() {
    // (key, under `_links`, value, must pass)
    let cases: &[(&str, bool, &str, bool)] = &[
        ("html_url", false, "https://github.com/example-org/example-repo/pull/21", true),
        ("web_url", false, "https://gitlab.com/example-org/example-repo/-/merge_requests/31", true),
        ("details_url", false, "https://github.com/example-org/example-repo/actions/runs/900", true),
        ("documentation_url", false, "https://docs.github.com/rest", true),
        ("url", false, "https://api.github.com/repos/example-org/example-repo/pulls/13", true),
        ("avatar_url", false, "https://github.com/example-org/example-repo/avatar.png", true),
        ("clone_url", false, "https://github.com/example-org/example-repo.git", true),
        ("ssh_url", false, "https://gitlab.com/example-org/example-repo.git", true),
        ("href", true, "https://api.github.com/repos/example-org/example-repo", true),
        // The same public URL under another key fails.
        ("title", false, "https://github.com/example-org/example-repo/pull/21", false),
        ("body", false, "https://gitlab.com/someone", false),
        ("href", false, "https://github.com/example-org/example-repo", false),
        // An allowed key on an unknown host fails, also a look-alike suffix.
        ("html_url", false, "https://evil.test/example-org/example-repo", false),
        ("html_url", false, "https://github.com.evil.test/x", false),
        // Example hosts pass under any key.
        ("title", false, "https://gitea.example.org/example-org/example-repo/pulls/21", true),
        ("target_url", false, "https://forgejo.example.org/example-org/example-repo/actions/runs/1", true),
    ];
    for (key, under_links, value, must_pass) in cases {
        let result = check_string(key, *under_links, value);
        assert_eq!(result.is_ok(), *must_pass, "key {key:?} value {value:?}: {result:?}");
    }
}

#[test]
fn emails_and_tokens_must_look_synthetic() {
    assert!(check_string("author", false, "dev@example.org").is_ok());
    assert!(check_string("author", false, "someone@real-company.com").is_err());
    let token = format!("{}{}", concat!("gh", "p_"), "A".repeat(36));
    assert!(check_string("body", false, &token).is_err());
    assert!(check_string("body", false, "plain text").is_ok());
}

#[test]
fn synthetic_guard_passes_on_committed_fixtures() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    if let Err(violations) = scan_dir(&root) {
        panic!("fixtures look real:\n{}", violations.join("\n"));
    }
}

#[test]
fn injected_real_url_fails_and_names_the_file() {
    let dir = std::env::temp_dir().join(format!("synthetic-guard-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("create temp dir");
    fs::write(dir.join("injected.json"), r#"{"title": "see https://gitlab.com/someone"}"#)
        .expect("write fixture");
    let result = scan_dir(&dir);
    fs::remove_dir_all(&dir).expect("remove temp dir");
    let violations = result.expect_err("guard must fail on the injected URL");
    assert!(violations.iter().any(|v| v.contains("injected.json")), "{violations:?}");
}
