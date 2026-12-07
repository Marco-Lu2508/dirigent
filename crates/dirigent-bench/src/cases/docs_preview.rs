//! The `docs_preview` case (PFP8, `docs/platform/documents.md` section 6): wall time and resident memory of a preview
//! of a generated 10 MiB DOCX.
//!
//! The fixture is built in memory from a fixed seed with stored (uncompressed) ZIP entries, so every run previews the
//! same bytes. The DOCX preview runs in this process: `dirigent-docs` reads OOXML without a converter child, so the
//! resident set measured here is the preview's own. PDF converters run as child processes and are not part of this case.
//!
//! Timings are the median of [`RUNS`] runs and are only meaningful on an idle machine.

use std::io::{Cursor, Write};
use std::time::Instant;

use anyhow::Context;
use dirigent_docs::{Tools, preview};
use zip::write::SimpleFileOptions;

use crate::stats;

/// Wall time limit of the preview in milliseconds: "under 2 s" in `documents.md` section 6.
pub const LIMIT_MS: f64 = 2_000.0;
/// Resident memory limit during the preview in MB (mebibytes): "RSS under 150 MB" in `documents.md` section 6.
pub const LIMIT_RSS_MB: f64 = 150.0;
/// Size of the fixture archive in bytes (10 MiB).
pub const FIXTURE_BYTES: usize = 10 * 1024 * 1024;
/// Timed runs; the median is reported.
pub const RUNS: usize = 3;
/// Seed of the word generator. Changing it changes the fixture bytes.
const SEED: u64 = 0x5EED_D0C5_0008;

/// Vocabulary the generator draws words from. Changing it changes the fixture bytes.
const WORDS: [&str; 12] = [
    "report", "section", "table", "figure", "budget", "review", "draft", "limit", "page", "text", "heading",
    "note",
];
const DOC_HEAD: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
);
const DOC_TAIL: &str = "</w:body></w:document>";
const PARA_START: &str = "<w:p><w:r><w:t>";
const PARA_END: &str = "</w:t></w:r></w:p>";
/// Words per paragraph.
const WORDS_PER_PARA: usize = 64;
/// Bytes kept free at the end of the document for the ZIP headers.
const MARGIN: usize = 512;

/// The outcome of one run of the case.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// Median wall time of the preview in milliseconds.
    pub median_ms: f64,
    /// Resident memory after the previews in MB; `None` where `/proc/self/status` is not available.
    pub rss_mb: Option<f64>,
    /// Size of the fixture archive in bytes.
    pub fixture_bytes: usize,
}

impl Outcome {
    /// True when the time and the memory are both strictly below their limits.
    #[must_use]
    pub fn pass(&self) -> bool {
        self.median_ms < LIMIT_MS && self.rss_mb.is_some_and(|mb| mb < LIMIT_RSS_MB)
    }
}

/// xorshift64: a small deterministic generator. The same seed always yields the same sequence.
struct Xorshift(u64);

impl Xorshift {
    /// The next index in `0..n`. `n` must be non-zero.
    fn index(&mut self, n: usize) -> usize {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        let modulus = u64::try_from(n).unwrap_or(1).max(1);
        usize::try_from(x % modulus).unwrap_or(0)
    }
}

/// Builds a DOCX-shaped ZIP archive of at most `target` bytes whose `word/document.xml` holds seeded paragraphs.
///
/// # Errors
///
/// Fails only when the in-memory ZIP writer fails.
pub fn fixture(target: usize) -> anyhow::Result<Vec<u8>> {
    let mut rng = Xorshift(SEED);
    let limit = target.saturating_sub(DOC_TAIL.len() + MARGIN);
    let mut doc = String::with_capacity(target);
    doc.push_str(DOC_HEAD);
    loop {
        let mut para = String::from(PARA_START);
        for i in 0..WORDS_PER_PARA {
            if i > 0 {
                para.push(' ');
            }
            para.push_str(WORDS[rng.index(WORDS.len())]);
        }
        para.push_str(PARA_END);
        if doc.len() + para.len() > limit {
            break;
        }
        doc.push_str(&para);
    }
    doc.push_str(DOC_TAIL);

    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(target)));
    writer.start_file("[Content_Types].xml", options).context("cannot start content types entry")?;
    writer.write_all(b"<Types/>").context("cannot write content types entry")?;
    writer.start_file("word/document.xml", options).context("cannot start document entry")?;
    writer.write_all(doc.as_bytes()).context("cannot write document entry")?;
    let cursor = writer.finish().context("cannot finish fixture archive")?;
    Ok(cursor.into_inner())
}

/// Resident set size of this process in MB (mebibytes), from `/proc/self/status`; `None` where that file is absent.
#[must_use]
pub fn resident_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

/// Runs the case: builds the fixture, previews it [`RUNS`] times and reads the resident set afterwards.
///
/// # Errors
///
/// Fails when the fixture cannot be built, or when the preview returns an error or no text.
pub fn run() -> anyhow::Result<Outcome> {
    let data = fixture(FIXTURE_BYTES)?;
    let mut times = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let started = Instant::now();
        let got = preview(&data, "docx", &Tools::none()).context("DOCX preview failed")?;
        let elapsed_ms = started.elapsed().as_secs_f64() * 1_000.0;
        anyhow::ensure!(
            got.text.as_ref().is_some_and(|text| !text.is_empty()),
            "DOCX preview returned no text"
        );
        times.push(elapsed_ms);
    }
    let median_ms = stats::median(&mut times).context("no timing was recorded")?;
    Ok(Outcome { median_ms, rss_mb: resident_mb(), fixture_bytes: data.len() })
}

/// The human-readable report of one run, one line, ending with the verdict.
#[must_use]
pub fn render(outcome: &Outcome) -> String {
    let rss = outcome.rss_mb.map_or_else(|| "unavailable".to_owned(), |mb| format!("{mb:.1} MB"));
    let verdict = if outcome.pass() { "PASS" } else { "FAIL" };
    format!(
        "docs_preview: DOCX {} bytes, median preview {:.1} ms (budget < {LIMIT_MS} ms), RSS {rss} \
         (budget < {LIMIT_RSS_MB} MB): {verdict}\n",
        outcome.fixture_bytes, outcome.median_ms,
    )
}
