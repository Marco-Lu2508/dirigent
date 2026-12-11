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
        // Installing through `check` confirms every entry (the CLI
        // `--yes` equivalent): entries whose method demands a
        // confirmation (zcode) must not fail a diagnostic install.
        confirm: if install { all_ids() } else { Vec::new() },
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
        let install = AgentsCommand::Install(InstallArgs {
            id: id.to_owned(),
            version: None,
            offline: id != "cline",
            confirm: Vec::new(),
        });
        let (code, out, err) = exec(&offline, install).await;
        assert_eq!(code, 0, "{id}: install from the seed dir failed: {out}\n{err}");
        assert!(out.contains(&format!("installed {id} ")), "{id}: {out}");
    }
    assert!(data.join("agents").join("opencode").is_dir(), "opencode is installed below the data dir");
}

/// Spec test 4: `check --all` prints one row per built-in entry and exits 0 on the fixture setup.
#[tokio::test]
async fn check_all_prints_23_rows_and_exits_0() {
    let ids = all_ids();
    let names: Vec<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(names.len(), 23, "the catalog ships 23 built-in entries");
    let fixture = multi::fixture(&names, &[]);
    let server = fixture.serve().await;
    let (env, _) = fixture.env("data", &server.base(), Vec::new());
    let (code, out, err) = exec(&env, check(true, true, &[])).await;
    assert_eq!(code, 0, "check --all failed:\n{out}\n{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 23, "one row per entry:\n{out}");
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

/// Whether a process with this pid still runs; a zombie counts as gone. Polls for up to two seconds.
fn wait_gone(pid: u32) -> bool {
    for _ in 0..200 {
        let alive = std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit_once(')').is_some_and(|(_, rest)| !rest.trim_start().starts_with('Z'))
        });
        if !alive {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    false
}

/// Points the fake agent's scenario at a grandchild that writes its pid to `pid_file` when it starts.
fn set_grandchild(scenario: &std::path::Path, pid_file: &std::path::Path, marker: &str, detached: bool) {
    let text = std::fs::read_to_string(scenario).expect("scenario");
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("scenario json");
    value["grandchild"] = serde_json::json!({ "pid_file": pid_file, "marker": marker, "detached": detached });
    std::fs::write(scenario, value.to_string()).expect("write scenario");
}

fn read_pid(path: &std::path::Path) -> u32 {
    std::fs::read_to_string(path).expect("pid file").trim().parse().expect("pid")
}

/// Follow-up 1: a process the agent starts in the probe's group dies with the probe; a process that called `setsid`
/// escapes the group and is reported by `check` with its pid.
#[tokio::test]
async fn check_reaps_the_probe_group_and_reports_a_detached_daemon() {
    let fixture = multi::fixture(&["opencode"], &[]);
    let server = fixture.serve().await;
    let (env, data) = fixture.env("data", &server.base(), Vec::new());
    let scenario = fixture.root.join("scenario.json");
    let marker = data.join("agents").join("opencode").display().to_string();

    let grouped_file = fixture.root.join("grouped.pid");
    set_grandchild(&scenario, &grouped_file, &marker, false);
    let (code, out, err) = exec(&env, check(false, true, &["opencode"])).await;
    assert_eq!(code, 0, "check failed:\n{out}\n{err}");
    let grouped = read_pid(&grouped_file);
    assert!(wait_gone(grouped), "the grouped grandchild {grouped} outlived its probe");
    assert!(!err.contains("may still run"), "a reaped process must not be reported: {err}");

    let detached_file = fixture.root.join("detached.pid");
    set_grandchild(&scenario, &detached_file, &marker, true);
    let (code, out, err) = exec(&env, check(false, false, &["opencode"])).await;
    let detached = read_pid(&detached_file);
    let _ = std::process::Command::new("kill").arg("-9").arg(detached.to_string()).status();
    assert_eq!(code, 0, "check failed:\n{out}\n{err}");
    let note = format!("a detached opencode daemon may still run: {detached}");
    assert!(err.contains(&note), "the detached daemon {detached} must be reported:\n{err}");
}

/// Follow-up 2: an install with a confirmation fails without `--confirm <id>`, names the flag, and succeeds with it,
/// echoing the accepted text to stderr.
#[tokio::test]
async fn install_of_a_confirm_entry_needs_the_flag_and_echoes_the_text() {
    let fixture = multi::fixture(&["trae"], &[]);
    let server = fixture.serve().await;
    let (mut env, _) = fixture.env("data", &server.base(), Vec::new());
    let mut text = None;
    for (spec, _) in &mut env.entries {
        for method in &mut spec.install {
            if let dirigent_types::catalog::InstallSpec::Script(script) = method {
                text = script.confirm.clone();
                // Without a pinned checksum a script needs its confirmation, as trae's does.
                script.sha256 = None;
            }
        }
    }
    let text = text.expect("trae has a script install with confirm text");
    let install = |confirm: Vec<String>| {
        AgentsCommand::Install(InstallArgs { id: "trae".to_owned(), version: None, offline: false, confirm })
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let refused =
        run(&install(Vec::new()), &env, &mut Terminal { out: &mut out, err: &mut err, input: None })
            .await
            .expect_err("an install that needs confirmation must fail without the flag");
    assert!(refused.to_string().contains("--confirm trae"), "the error must name the flag: {refused}");

    let (code, out, err) = exec(&env, install(vec!["trae".to_owned()])).await;
    assert_eq!(code, 0, "confirmed install failed:\n{out}\n{err}");
    assert!(out.contains("installed trae "), "{out}");
    assert!(err.contains(&format!("confirmed trae: {text}")), "the accepted text must be echoed:\n{err}");
}

/// Follow-up 3: a system-only entry that is missing is a `skip` row in `check --all`, which exits 0 and counts the
/// skip; named on the command line it is a normal failure with exit 1.
#[tokio::test]
async fn check_skips_a_system_only_entry_in_all_and_fails_when_named() {
    let fixture = multi::fixture(&["hermes"], &[]);
    std::fs::remove_file(fixture.bin_dir.join("hermes"))
        .expect("hermes must be on the search path before removal");
    let server = fixture.serve().await;
    let (env, _) = fixture.env("data", &server.base(), Vec::new());

    let (code, out, err) = exec(&env, check(true, true, &[])).await;
    assert_eq!(code, 0, "a skipped entry must not fail the run:\n{out}\n{err}");
    let rows: Vec<&str> = out.lines().collect();
    assert_eq!(rows.len(), 1, "one row per entry:\n{out}");
    assert!(rows[0].starts_with("hermes ") && rows[0].contains(" skip "), "{}", rows[0]);
    assert!(rows[0].contains("system install needed:"), "{}", rows[0]);
    assert!(err.contains("0 of 1 agents passed, 1 skipped"), "{err}");

    let (code, out, _) = exec(&env, check(false, true, &["hermes"])).await;
    assert_eq!(code, 1, "a named system-only entry is a failure:\n{out}");
}
