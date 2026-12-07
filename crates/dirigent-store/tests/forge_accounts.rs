//! PI10 store tests: forge accounts (migration 0008) and the nullable `tasks.source` column.
//! Real SQLite files and a real secrets file in temporary directories; synthetic data only.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::{Path, PathBuf};

use dirigent_store::forge_accounts::{ForgeAccount, has_token};
use dirigent_store::{SecretStore, Store, StoreError};
use dirigent_types::{ForgeId, ForgeKind};
use rusqlite::{Connection, types::Value};

const M1: &str = include_str!("../migrations/0001_initial.sql");
const M2: &str = include_str!("../migrations/0002_conversation.sql");
const M3: &str = include_str!("../migrations/0003_catalog.sql");
const M4: &str = include_str!("../migrations/0004_chat.sql");
const M5: &str = include_str!("../migrations/0005_orch.sql");
const M6: &str = include_str!("../migrations/0006_sched.sql");
const M7: &str = include_str!("../migrations/0007_usage.sql");

/// Migrations 1 to 7: the state before this task.
const PREVIOUS: [&str; 7] = [M1, M2, M3, M4, M5, M6, M7];

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("forge.db")
}

fn raw(path: &Path) -> Connection {
    let conn = Connection::open(path).expect("open raw connection");
    conn.pragma_update(None, "foreign_keys", true).expect("enable foreign keys");
    conn
}

fn schema_version(conn: &Connection) -> i64 {
    conn.query_row("SELECT MAX(version) FROM schema_version", [], |row| row.get(0)).expect("version")
}

fn columns(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).expect("table_info");
    let names: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("collect");
    names
}

/// Every cell of every row of `table`, rendered with `Debug` so text values appear verbatim inside quotes.
fn all_cells(conn: &Connection, table: &str) -> Vec<String> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}")).expect("select all");
    let width = stmt.column_count();
    let rows = stmt
        .query_map([], |row| {
            let mut cells = Vec::with_capacity(width);
            for index in 0..width {
                cells.push(format!("{:?}", row.get::<_, Value>(index)?));
            }
            Ok(cells)
        })
        .expect("query all");
    let cells: Vec<String> = rows.flat_map(|row| row.expect("row")).collect();
    cells
}

/// Creates a database at migration 7 with one project and one task row, as a build before PI10 wrote it.
fn v7_database_with_task(path: &Path) {
    let conn = raw(path);
    conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);").expect("bookkeeping");
    for (index, sql) in PREVIOUS.iter().enumerate() {
        let version = i64::try_from(index + 1).expect("small");
        conn.execute_batch(sql).expect("apply migration");
        conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [version]).expect("record");
    }
    conn.execute(
        "INSERT INTO projects (id, name, path, created_at_ms, updated_at_ms)
         VALUES ('p1', 'Project', '/tmp/project', 1000, 1000)",
        [],
    )
    .expect("insert project");
    conn.execute(
        "INSERT INTO tasks (id, project, title, prompt_hash, base_branch, state, budget_json, ask, sandbox,
                            created_at, updated_at)
         VALUES ('t1', 'p1', 'Old task', 'hash', 'main', 'queued', '{}', 'fail_closed', 'required', 1000, 1000)",
        [],
    )
    .expect("insert task written before 0008");
}

fn account(id: &str) -> ForgeAccount {
    ForgeAccount {
        id: ForgeId::parse(id).expect("valid forge id"),
        kind: ForgeKind::GitHub,
        base_url: "https://forge.example.test".to_owned(),
        allow_private_hosts: vec!["git.internal.example.test".to_owned()],
        allow_insecure_loopback: true,
        max_pages: 7,
        created_at_ms: 2_000,
    }
}

/// Test 1a: a fresh database reaches version 9 and has the forge table and the `tasks.source` column.
#[test]
fn migration_applies_to_an_empty_database() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open empty"));

    let conn = raw(&path);
    assert_eq!(schema_version(&conn), 11);
    assert!(!columns(&conn, "forge_accounts").is_empty(), "forge_accounts must exist");
    assert!(columns(&conn, "tasks").contains(&"source".to_owned()), "tasks.source must exist");
}

/// Test 1b and 3: a database at migration 7 upgrades in place; the old task row decodes with `source` NULL.
#[test]
fn migration_applies_over_v7_and_old_tasks_have_no_source() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    v7_database_with_task(&path);

    drop(Store::open(&path).expect("upgrade v7 database"));

    let conn = raw(&path);
    assert_eq!(schema_version(&conn), 11);
    let source: Option<String> = conn
        .query_row("SELECT source FROM tasks WHERE id = 't1'", [], |row| row.get(0))
        .expect("read source");
    assert_eq!(source, None, "a task written before 0008 has no source");
    let title: String =
        conn.query_row("SELECT title FROM tasks WHERE id = 't1'", [], |row| row.get(0)).expect("title");
    assert_eq!(title, "Old task");
}

/// Test 2a: `insert` then `list` returns the account with equal fields.
#[test]
fn insert_then_list_returns_equal_account() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&db_path(&dir)).expect("open");
    let saved = account("forge-a");

    store.forge_accounts().insert(&saved).expect("insert");

    assert_eq!(store.forge_accounts().list().expect("list"), vec![saved]);
}

/// Test 2b: `remove` deletes the row; the secret is deleted with `SecretStore::delete`; an unknown id is refused.
#[test]
fn remove_deletes_row_and_secret() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = Store::open(&db_path(&dir)).expect("open");
    let secrets = SecretStore::open(dir.path(), None).expect("secrets");
    let id = ForgeId::parse("forge-a").expect("id");
    store.forge_accounts().insert(&account("forge-a")).expect("insert");
    secrets.put("forge:forge-a", "token", b"synthetic-value-0001").expect("put");
    assert!(has_token(&secrets, &id).expect("has_token before"));

    store.forge_accounts().remove(&id).expect("remove");
    secrets.delete("forge:forge-a", "token").expect("delete secret");

    assert_eq!(store.forge_accounts().list().expect("list").len(), 0);
    assert!(!has_token(&secrets, &id).expect("has_token after"));
    assert!(matches!(store.forge_accounts().remove(&id), Err(StoreError::NotFound(_))));
}

/// Test 4: no column of `forge_accounts` has a name matching `token`, `secret` or `password`.
#[test]
fn forge_accounts_has_no_secret_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));

    let conn = raw(&path);
    for name in columns(&conn, "forge_accounts") {
        let lower = name.to_ascii_lowercase();
        for banned in ["token", "secret", "password"] {
            assert!(!lower.contains(banned), "column {name} must not hold a credential");
        }
    }
}

/// Test 5: after saving an account whose token is in the secret store, no cell of `forge_accounts` or of
/// `tasks.source` holds the token. The token is built at run time so no key-shaped literal sits in the file.
#[test]
fn saved_account_cells_never_hold_the_token() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    let store = Store::open(&path).expect("open");
    let secrets = SecretStore::open(dir.path(), None).expect("secrets");
    let token = format!("{}{}", "dgt-", "7f3a9c2e5b1d8f04a6c0");

    store.forge_accounts().insert(&account("forge-a")).expect("insert");
    secrets.put("forge:forge-a", "token", token.as_bytes()).expect("put token");
    drop(store);

    let conn = raw(&path);
    let account_cells = all_cells(&conn, "forge_accounts");
    assert!(!account_cells.is_empty(), "the saved account must be in the table");
    for cell in account_cells.iter().chain(all_cells(&conn, "tasks").iter()) {
        assert!(!cell.contains(&token), "a stored cell holds the token");
    }
    assert!(has_token(&secrets, &ForgeId::parse("forge-a").expect("id")).expect("has_token"));
}
