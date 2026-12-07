//! PDF acceptance tests. The PDF is a minimal byte string written in code; the converters are fakes or absent.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

use dirigent_docs::convert::{Tools, find_tool, run_tool};
use dirigent_docs::{DocsError, preview};

/// A one-page PDF in bytes, generated here so no fixture is read from disk.
fn tiny_pdf() -> Vec<u8> {
    b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF\n"
        .to_vec()
}

#[test]
fn pdf_without_converter_is_unavailable() {
    let empty = std::env::temp_dir().join("dirigent-docs-no-tools-empty");
    let _ = std::fs::create_dir_all(&empty);
    let tools = Tools::from_path(Some(empty.as_os_str()));
    assert_eq!(tools, Tools::none());
    assert_eq!(preview(&tiny_pdf(), "pdf", &tools), Err(DocsError::Unavailable));
}

#[test]
fn pdf_absent_tool_is_found_as_none() {
    let empty = std::env::temp_dir().join("dirigent-docs-no-tools-find");
    let _ = std::fs::create_dir_all(&empty);
    assert_eq!(find_tool("pdftotext", Some(empty.as_os_str())), None);
    assert_eq!(find_tool("pdftotext", None), None);
}

#[test]
fn converter_timeout_is_killed_within_budget() {
    let script = write_sleep_script();
    let work = std::env::temp_dir();
    let started = Instant::now();
    let got = run_tool(&script, &[], &work, Duration::from_secs(2));
    let elapsed = started.elapsed();
    assert_eq!(got, Err(DocsError::Timeout));
    assert!(elapsed < Duration::from_secs(3), "returned after {elapsed:?}");
    let _ = std::fs::remove_file(&script);
}

#[test]
fn converter_nonzero_exit_is_failure() {
    let script = write_script("exit 3\n");
    let got = run_tool(&script, &[], &std::env::temp_dir(), Duration::from_secs(5));
    assert_eq!(got, Err(DocsError::ConverterFailed));
    let _ = std::fs::remove_file(&script);
}

#[test]
fn converter_output_is_returned() {
    let script = write_script("printf 'page one text'\n");
    let got = run_tool(&script, &[], &std::env::temp_dir(), Duration::from_secs(5)).expect("output");
    assert_eq!(got, b"page one text");
    let _ = std::fs::remove_file(&script);
}

#[test]
fn malformed_pdf_bytes_never_panic_with_a_fake_converter() {
    let cases: [&[u8]; 4] = [b"", b"%PDF-", b"\0\0\0", b"%PDF-1.4 truncated"];
    for case in cases {
        let got = preview(case, "pdf", &Tools::none());
        assert!(got.is_err());
    }
}

/// A shell script that sleeps for 30 s, standing in for a converter that does not finish.
fn write_sleep_script() -> PathBuf {
    write_script("sleep 30\n")
}

/// Writes an executable `sh` script with `body` into the temporary area and returns its path.
fn write_script(body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let nanos =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = std::env::temp_dir().join(format!("dirigent-docs-fake-{}-{nanos}.sh", std::process::id()));
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write fake converter");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod fake converter");
    path
}
