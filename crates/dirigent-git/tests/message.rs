//! Acceptance tests of GIT15: the commit-message prompt built from real git diffs.
//! The fixture repositories are built with the git CLI; expected prompt contents are read back from
//! the git output and the parser of `dirigent_diff`, never from the code under test alone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use dirigent_diff::patch::{PatchLimits, parse_patch};
use dirigent_git::message::{
    MessageFile, MessageInput, MessagePrompt, PATCH_BUDGET_CHARS, build_message_prompt,
};
use dirigent_git::repo::Repo;
use dirigent_git::testkit::FixtureRepo;
use dirigent_git::{GitConfig, GitRunner};
use tempfile::TempDir;

/// A runner whose git home is a fresh temporary directory that outlives the test.
fn live_runner() -> Arc<GitRunner> {
    let home = TempDir::new().unwrap().keep().join("home");
    GitRunner::new(GitConfig { home, ..GitConfig::default() })
}

async fn open(fx: &FixtureRepo) -> Repo {
    Repo::open(&live_runner(), fx.root()).await.unwrap()
}

/// Builds the prompt of `files` with the given instructions and no recent subjects.
fn prompt_of(files: &[MessageFile], instructions: &str) -> MessagePrompt {
    let input = MessageInput { branch: Some("main"), files, recent_subjects: &[], instructions };
    build_message_prompt(&input)
}

/// The quoted patches of a prompt as (path, body) pairs, in prompt order.
fn quoted(prompt: &str) -> Vec<(String, String)> {
    prompt
        .split("\n--- patch: ")
        .skip(1)
        .map(|part| {
            let (path, body) = part.split_once('\n').unwrap_or((part, ""));
            (path.to_string(), body.to_string())
        })
        .collect()
}

/// A file of `n` lines in which every tenth line changed, so the patch has one hunk per change.
fn many_hunks(n: usize, changed: bool) -> String {
    (0..n)
        .map(|l| {
            if changed && l % 10 == 0 {
                format!("changed {l:05} {:-<30}\n", "y")
            } else {
                format!("line {l:05} {:-<30}\n", "x")
            }
        })
        .collect()
}

#[tokio::test]
async fn lockfile_is_listed_without_patch_and_source_is_quoted() {
    let fx = FixtureRepo::new();
    let lock: String = (0..100).map(|i| format!("# entry {i}\n")).collect::<Vec<_>>().concat();
    let src: String = (0..10).map(|i| format!("pub const V{i}: u32 = {i};\n")).collect::<Vec<_>>().concat();
    fx.write_bytes("Cargo.lock", lock.as_bytes());
    fx.write_bytes("src/lib.rs", src.as_bytes());
    let _ = fx.git(&["add", "-A"]);

    let input = open(&fx).await.message_input(None).await.unwrap();
    let prompt = prompt_of(&input.files, "");

    assert!(prompt.text.contains("Cargo.lock | added | +100 | -0"));
    assert!(prompt.text.contains("src/lib.rs | added | +10 | -0"));
    let bodies = quoted(&prompt.text);
    assert!(bodies.iter().all(|(path, _)| path != "Cargo.lock"), "lockfile patch must not be quoted");
    let source = bodies.iter().find(|(path, _)| path == "src/lib.rs").expect("source patch quoted");
    assert!(source.1.contains("+pub const V0: u32 = 0;"));
    assert_eq!(prompt.truncated_files, Vec::<String>::new());
}

#[tokio::test]
async fn patch_budget_holds_and_cut_files_end_at_hunk_boundaries() {
    for n in [1usize, 5, 50] {
        let fx = FixtureRepo::new();
        for i in 0..n {
            fx.write_bytes(&format!("f{i:02}.txt"), many_hunks(2000, false).as_bytes());
        }
        let _ = fx.git(&["add", "-A"]);
        let _ = fx.git(&["commit", "-q", "-m", "base"]);
        for i in 0..n {
            fx.write_bytes(&format!("f{i:02}.txt"), many_hunks(2000, true).as_bytes());
        }
        let _ = fx.git(&["add", "-A"]);

        let input = open(&fx).await.message_input(None).await.unwrap();
        let full: usize = input.files.iter().map(|f| f.patch.as_ref().map_or(0, String::len)).sum();
        assert!(full > PATCH_BUDGET_CHARS, "{n} files must exceed the budget");

        let prompt = prompt_of(&input.files, "");
        let bodies = quoted(&prompt.text);
        let total: usize = bodies.iter().map(|(_, body)| body.len()).sum();
        assert!(total <= PATCH_BUDGET_CHARS, "{n} files: quoted {total} bytes");

        let mut expected_cut = Vec::new();
        for file in &input.files {
            let full_patch = file.patch.as_deref().unwrap();
            let shown = bodies.iter().find(|(path, _)| *path == file.path).map(|(_, b)| b.as_str());
            if shown != Some(full_patch) {
                expected_cut.push(file.path.clone());
            }
        }
        assert!(!expected_cut.is_empty(), "{n} files: at least one file must be cut");
        assert_eq!(prompt.truncated_files, expected_cut, "{n} files");

        // A cut body is a prefix of the full patch that stops right before the next hunk header.
        for file in &input.files {
            let full_patch = file.patch.as_deref().unwrap();
            let Some((_, body)) = bodies.iter().find(|(path, _)| *path == file.path) else { continue };
            if body == full_patch {
                continue;
            }
            assert!(full_patch.starts_with(body.as_str()), "{}: cut body is not a prefix", file.path);
            assert!(
                full_patch[body.len()..].starts_with("@@ "),
                "{}: cut is not at a hunk boundary",
                file.path
            );
        }

        let limits = PatchLimits { max_files: 1, max_lines: 1_000_000 };
        for (_, body) in &bodies {
            let parsed = parse_patch(body, &limits).expect("quoted patch parses");
            assert!(!parsed.truncated);
            assert_eq!(parsed.files.len(), 1);
        }
    }
}

#[tokio::test]
async fn paths_read_leaves_real_index_untouched() {
    let fx = FixtureRepo::new();
    fx.write_bytes("a.txt", b"a\n");
    fx.write_bytes("b.txt", b"b\n");
    let _ = fx.git(&["add", "-A"]);
    let _ = fx.git(&["commit", "-q", "-m", "base"]);
    fx.write_bytes("a.txt", b"a2\n");
    let _ = fx.git(&["add", "a.txt"]);
    fx.write_bytes("b.txt", b"b2\n");
    fx.write_bytes("new.txt", b"fresh\n");

    let index = fx.root().join(".git/index");
    let index_before = std::fs::read(&index).unwrap();
    let status_before = fx.git(&["status", "--porcelain=v2"]);

    let paths = vec!["a.txt".to_string(), "new.txt".to_string()];
    let input = open(&fx).await.message_input(Some(&paths)).await.unwrap();
    assert_eq!(input.files.len(), 2, "both requested paths are in the diff");

    assert_eq!(std::fs::read(&index).unwrap(), index_before, ".git/index bytes changed");
    assert_eq!(fx.git(&["status", "--porcelain=v2"]), status_before);
}

#[tokio::test]
async fn huge_source_change_is_listed_with_counts_only() {
    let fx = FixtureRepo::new();
    let big: String = (0..5000).map(|i| format!("row {i}\n")).collect::<Vec<_>>().concat();
    fx.write_bytes("big.txt", big.as_bytes());
    fx.write_bytes("small.txt", b"hi\n");
    let _ = fx.git(&["add", "-A"]);

    let input = open(&fx).await.message_input(None).await.unwrap();
    let prompt = prompt_of(&input.files, "");

    assert!(prompt.text.contains("big.txt | added | +5000 | -0"));
    assert!(!prompt.text.contains("--- patch: big.txt"), "line limit must drop the patch");
    assert_eq!(prompt.truncated_files, Vec::<String>::new(), "line-limited files are not cut files");
    assert!(quoted(&prompt.text).iter().any(|(path, _)| path == "small.txt"));
}
