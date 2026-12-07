//! PI21 store tests: migration 0007 (`usage_daily`), the idempotent upsert, summary totals, the heatmap and the
//! breakdown, the overflow boundary and the unknown-cost rule. Real SQLite files in a temporary directory; synthetic
//! data only.

#![allow(clippy::expect_used, clippy::unwrap_used)] // tests may panic on setup failures

use std::path::{Path, PathBuf};

use dirigent_store::Store;
use dirigent_store::StoreError;
use dirigent_store::usage::{self, UsageRow};
use dirigent_types::{UsageGroup, UsageQuery};
use rusqlite::Connection;

const M1: &str = include_str!("../migrations/0001_initial.sql");
const M2: &str = include_str!("../migrations/0002_conversation.sql");
const M3: &str = include_str!("../migrations/0003_catalog.sql");

fn db_path(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("usage.db")
}

fn raw(path: &Path) -> Connection {
    Connection::open(path).expect("open raw connection")
}

fn table_exists(conn: &Connection, name: &str) -> bool {
    conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1", [name], |r| {
        r.get::<_, i64>(0)
    })
    .expect("master query")
        == 1
}

fn schema_version(conn: &Connection) -> i64 {
    conn.query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0)).expect("version")
}

fn row(day: &str, session: &str, agent: &str, model: &str, input: u64, output: u64) -> UsageRow {
    UsageRow {
        day: day.to_owned(),
        project: "proj-a".to_owned(),
        agent: agent.to_owned(),
        model: model.to_owned(),
        session: session.to_owned(),
        input,
        output,
        cache_read: 0,
        cache_write: 0,
        sessions_turns: 1,
    }
}

fn write(path: &Path, rows: &[UsageRow]) -> Result<(), StoreError> {
    let mut conn = raw(path);
    let tx = conn.transaction()?;
    usage::upsert_day(&tx, rows)?;
    tx.commit()?;
    Ok(())
}

fn query(from: &str, to: &str, group: Option<UsageGroup>) -> UsageQuery {
    UsageQuery { from_day: from.to_owned(), to_day: to.to_owned(), group }
}

#[test]
fn migration_applies_to_empty_db_and_to_a_v3_db() {
    let dir = tempfile::tempdir().expect("tempdir");
    let empty = db_path(&dir);
    drop(Store::open(&empty).expect("open empty"));
    let conn = raw(&empty);
    assert!(table_exists(&conn, "usage_daily"));
    assert_eq!(schema_version(&conn), 11);
    drop(conn);

    let v3_dir = tempfile::tempdir().expect("tempdir");
    let v3 = db_path(&v3_dir);
    {
        let conn = raw(&v3);
        conn.execute_batch("CREATE TABLE schema_version (version INTEGER PRIMARY KEY);")
            .expect("bookkeeping");
        for (version, sql) in [(1, M1), (2, M2), (3, M3)] {
            conn.execute_batch(sql).expect("apply migration");
            conn.execute("INSERT INTO schema_version (version) VALUES (?1)", [version]).expect("record");
        }
    }
    drop(Store::open(&v3).expect("upgrade from v3"));
    let conn = raw(&v3);
    assert!(table_exists(&conn, "usage_daily"));
    assert_eq!(schema_version(&conn), 11);
}

#[test]
fn upsert_twice_with_same_key_keeps_one_row_with_second_values() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    write(&path, &[row("2026-12-05", "s1", "claude", "m1", 100, 10)]).expect("first import");
    write(&path, &[row("2026-12-05", "s1", "claude", "m1", 250, 40)]).expect("second import");

    let conn = raw(&path);
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM usage_daily", [], |r| r.get(0)).expect("count");
    assert_eq!(count, 1, "re-import must replace, not add a row");
    let (input, output): (i64, i64) = conn
        .query_row("SELECT input, output FROM usage_daily", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("values");
    assert_eq!((input, output), (250, 40));
}

#[test]
fn two_sessions_same_day_same_agent_and_model_sum_in_totals() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    write(
        &path,
        &[row("2026-12-05", "s1", "claude", "m1", 100, 10), row("2026-12-05", "s2", "claude", "m1", 200, 20)],
    )
    .expect("import");

    let conn = raw(&path);
    let summary = usage::query_summary(&conn, &query("2026-12-05", "2026-12-05", None)).expect("summary");
    assert_eq!(summary.totals.input, 300);
    assert_eq!(summary.totals.output, 30);
    assert_eq!(summary.totals.sessions, 2);
}

#[test]
fn heatmap_for_seven_days_lists_every_day_in_order_with_zeros() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    write(&path, &[row("2026-12-03", "s1", "claude", "m1", 1000, 500)]).expect("import");

    let conn = raw(&path);
    let cells = usage::query_heatmap(&conn, "2026-12-01", "2026-12-07").expect("heatmap");
    let days: Vec<&str> = cells.iter().map(|c| c.day.as_str()).collect();
    assert_eq!(
        days,
        ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04", "2026-12-05", "2026-12-06", "2026-12-07"]
    );
    let tokens: Vec<u64> = cells.iter().map(|c| c.tokens).collect();
    assert_eq!(tokens, [0, 0, 1500, 0, 0, 0, 0]);
}

#[test]
fn two_maximal_values_sum_exactly_and_three_overflow_u64_and_are_refused() {
    let max = i64::MAX as u64;

    let two_dir = tempfile::tempdir().expect("tempdir");
    let two_path = db_path(&two_dir);
    drop(Store::open(&two_path).expect("open"));
    write(
        &two_path,
        &[row("2026-12-05", "s1", "claude", "m1", max, 0), row("2026-12-05", "s2", "claude", "m1", max, 0)],
    )
    .expect("stored values fit i64");
    let two = usage::query_summary(&raw(&two_path), &query("2026-12-05", "2026-12-05", None))
        .expect("2 * max fits u64");
    assert_eq!(two.totals.input, 2 * max);

    let three_dir = tempfile::tempdir().expect("tempdir");
    let three_path = db_path(&three_dir);
    drop(Store::open(&three_path).expect("open"));
    write(
        &three_path,
        &[
            row("2026-12-05", "s1", "claude", "m1", max, 0),
            row("2026-12-05", "s2", "claude", "m1", max, 0),
            row("2026-12-05", "s3", "claude", "m1", max, 0),
        ],
    )
    .expect("stored values fit i64");
    let three = usage::query_summary(&raw(&three_path), &query("2026-12-05", "2026-12-05", None));
    assert!(matches!(three, Err(StoreError::Rejected(_))), "3 * max overflows u64 and must be refused");
}

#[test]
fn value_above_i64_max_is_refused_on_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    let too_big = i64::MAX as u64 + 1;
    let result = write(&path, &[row("2026-12-05", "s1", "claude", "m1", too_big, 0)]);
    assert!(matches!(result, Err(StoreError::Rejected(_))));
}

#[test]
fn unknown_cost_is_none_not_zero_and_cache_hit_rate_is_integer_permille() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    let mut cached = row("2026-12-05", "s1", "claude", "m1", 750, 10);
    cached.cache_read = 250;
    write(&path, &[cached]).expect("import");

    let conn = raw(&path);
    let summary = usage::query_summary(&conn, &query("2026-12-05", "2026-12-05", None)).expect("summary");
    assert_eq!(summary.totals.cost_micros, None, "PI21 never prices a session: cost is unknown, not zero");
    assert_eq!(summary.cache_hit_rate_permille, 250);
}

#[test]
fn breakdown_groups_by_model_and_rejects_a_missing_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    write(
        &path,
        &[row("2026-12-05", "s1", "claude", "m1", 100, 0), row("2026-12-05", "s2", "claude", "m2", 50, 0)],
    )
    .expect("import");

    let conn = raw(&path);
    let buckets = usage::query_breakdown(&conn, &query("2026-12-05", "2026-12-05", Some(UsageGroup::Model)))
        .expect("breakdown");
    let keys: Vec<(&str, u64)> = buckets.iter().map(|b| (b.key.as_str(), b.input)).collect();
    assert_eq!(keys, [("m1", 100), ("m2", 50)]);

    let missing = usage::query_breakdown(&conn, &query("2026-12-05", "2026-12-05", None));
    assert!(matches!(missing, Err(StoreError::Rejected(_))));
}

#[test]
fn malformed_day_and_reversed_range_are_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = db_path(&dir);
    drop(Store::open(&path).expect("open"));
    assert!(matches!(
        write(&path, &[row("2026-13-05", "s1", "claude", "m1", 1, 1)]),
        Err(StoreError::Rejected(_))
    ));
    let conn = raw(&path);
    assert!(matches!(
        usage::query_summary(&conn, &query("2026-12-07", "2026-12-01", None)),
        Err(StoreError::Rejected(_))
    ));
}
