//! CAT-16 CLI tests: `dirigent agents` driven in process over the conformance fixtures. No network, no model.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown, missing_docs)]

#[path = "catalog_conformance/multi.rs"]
mod multi;
#[path = "catalog_conformance/support.rs"]
mod support;

use dirigent_server::cli::agents::{
    AgentsCommand, AgentsEnv, CheckArgs, InstallArgs, PrefetchArgs, Terminal, run,
};

/// Every built-in id, in catalog order.
fn all_ids() -> Vec<String> {
    dirigent_catalog::Catalog::builtin().agents().iter().map(|a| a.id.to_string()).collect()
}

/// Runs one command and returns (exit code, stdout, stderr).
async fn exec(env: &AgentsEnv, command: AgentsCommand) -> (u8, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&command, env, &mut Terminal { out: &mut out, err: &mut err, input: None })
        .await
        .expect("command runs");
    (code, String::from_utf8(out).expect("utf8"), String::from_utf8(err).expect("utf8"))
}

fn check(all: bool, install: bool, ids: &[&str]) -> AgentsCommand {
    AgentsCommand::Check(CheckArgs {
        all,
        install,
        level: 2,
        ids: ids.iter().map(|s| (*s).to_owned()).collect(),
    })
}

/// Spec test 3: `prefetch` fills a seed directory; with the fixture server stopped, installs work from it.
#[tokio::test]
async fn prefetch_fills_a_seed_dir_that_installs_without_the_server() {
    let ids = ["opencode", "trae", "cline"];
    let fixture = multi::fixture(&ids, &[]);
    let seed = fixture.root.join("seed");
    let server = fixture.serve().await;
    let (online, _) = fixture.env("online", &server.base(), Vec::new());
    let command = AgentsCommand::Prefetch(PrefetchArgs {
        all: false,
        to: seed.clone(),
        ids: ids.iter().map(|s| (*s).to_owned()).collect(),
    });
    let (code, out, err) = exec(&online, command).await;
    assert_eq!(code, 0, "prefetch failed: {out}\n{err}");
    let files = std::fs::read_dir(&seed).expect("seed dir").count();
    assert_eq!(files, 3, "a binary archive, a script and the Node runtime belong in the seed dir: {out}");
    drop(server);

    // The server is gone: an empty data directory with a dead mirror installs from the seed dir alone.
    let (offline, data) = fixture.env("offline", "http://127.0.0.1:9", vec![seed]);
    for id in ids {
        let install =
            AgentsCommand::Install(InstallArgs { id: id.to_owned(), version: None, offline: id != "cline" });
        let (code, out, err) = exec(&offline, install).await;
        assert_eq!(code, 0, "{id}: install from the seed dir failed: {out}\n{err}");
        assert!(out.contains(&format!("installed {id} ")), "{id}: {out}");
    }
    assert!(data.join("agents").join("opencode").is_dir(), "opencode is installed below the data dir");
}

/// Spec test 4: `check --all` prints one row per built-in entry and exits 0 on the fixture setup.
#[tokio::test]
async fn check_all_prints_22_rows_and_exits_0() {
    let ids = all_ids();
    let names: Vec<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(names.len(), 22, "the catalog ships 22 built-in entries");
    let fixture = multi::fixture(&names, &[]);
    let server = fixture.serve().await;
    let (env, _) = fixture.env("data", &server.base(), Vec::new());
    let (code, out, err) = exec(&env, check(true, true, &[])).await;
    assert_eq!(code, 0, "check --all failed:\n{out}\n{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 22, "one row per entry:\n{out}");
    for id in &names {
        assert!(rows.iter().any(|r| r.split_whitespace().next() == Some(id)), "no row for {id}:\n{out}");
    }
    assert!(rows.iter().all(|r| r.contains(" ok ")), "every row is ok:\n{out}");
}

/// Spec test 4, second half: one broken fixture gives exit 1 and the row names the entry.
#[tokio::test]
async fn check_all_exits_1_and_names_the_broken_entry() {
    let ids = all_ids();
    let names: Vec<&str> = ids.iter().map(String::as_str).collect();
    let fixture = multi::fixture(&names, &["kiro"]);
    let server = fixture.serve().await;
    let (env, _) = fixture.env("data", &server.base(), Vec::new());
    let (code, out, _) = exec(&env, check(true, true, &[])).await;
    assert_eq!(code, 1, "a broken fixture must fail the run:\n{out}");
    let failing: Vec<&str> = out.lines().filter(|r| r.contains("FAIL")).collect();
    assert_eq!(failing.len(), 1, "exactly one row fails:\n{out}");
    assert!(failing[0].starts_with("kiro "), "the failing row names kiro: {}", failing[0]);
    assert!(failing[0].to_lowercase().contains("checksum"), "the row says why: {}", failing[0]);
}

/// Usage errors are errors, not exit codes: an unknown id and a missing selection.
#[tokio::test]
async fn check_refuses_an_unknown_id_and_an_empty_selection() {
    let fixture = multi::fixture(&["opencode"], &[]);
    let (env, _) = fixture.env("data", "http://127.0.0.1:9", Vec::new());
    for command in
        [check(false, false, &["nope"]), check(false, false, &[]), check(true, false, &["opencode"])]
    {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let result = run(&command, &env, &mut Terminal { out: &mut out, err: &mut err, input: None }).await;
        assert!(result.is_err(), "{command:?} must be refused");
    }
}
