//! The operator's Office converter (P2 ED17, decision D11): runs the configured binary on a copy of the document, with
//! no inherited environment, no shell, a temporary working directory, a 20 s timeout and a capped output.
//!
//! The converter never sees the project path: the document is copied into a fresh directory first, and that directory
//! is removed when the run ends, however it ends. The HTML the converter prints passes an `ammonia` allow-list.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use dirigent_types::FilesSettings;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};

/// Longest time the converter may run before it is killed.
pub const TIMEOUT: Duration = Duration::from_secs(20);
/// Largest converter output that is kept, in bytes. Anything beyond is read and discarded.
pub const MAX_OUTPUT: usize = 4 * 1024 * 1024;
/// Leading bytes of the converter's stderr that are kept, for the log only.
pub const STDERR_CAP: usize = 512;

/// Tags removed from the `ammonia` default allow-list (the same policy as the Markdown preview, ED10).
const REMOVED_TAGS: &[&str] = &["embed", "form", "iframe", "input", "object", "script", "style"];

/// The note of a converter that failed, timed out or could not start.
pub const FAILED_NOTE: &str = "The converter failed; download the file instead.";

/// A converter run that produced no usable output. The cause is logged, never returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure;

/// Everything the converter wrote on the way out of a run.
struct Done {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    success: bool,
}

/// Converts `source` (a document with extension `ext`) to HTML with the binary `converter`.
///
/// The document is copied to a fresh directory under the temporary area; the converter runs there with the arguments
/// `--to html -- <copy>`. The returned HTML has passed the sanitiser.
///
/// # Errors
///
/// [`Failure`] when the copy cannot be made, the converter does not start, exits non-zero or runs past
/// [`TIMEOUT`]. The cause is logged; the caller shows [`FAILED_NOTE`].
pub async fn convert(converter: &Path, source: &Path, ext: &str) -> Result<String, Failure> {
    let work = std::env::temp_dir().join(format!("dirigent-office-{}", uuid::Uuid::new_v4()));
    let outcome = run_in(&work, converter, source, ext).await;
    if let Err(err) = tokio::fs::remove_dir_all(&work).await {
        tracing::warn!(target: "files", error = ?err.kind(), "converter work directory not removed");
    }
    outcome
}

/// The copy, the run and the sanitising, inside the work directory `work` (removed by the caller).
async fn run_in(work: &Path, converter: &Path, source: &Path, ext: &str) -> Result<String, Failure> {
    tokio::fs::create_dir_all(work).await.map_err(|err| log_io("work directory", &err))?;
    let name = if ext.is_empty() { "document".to_owned() } else { format!("document.{ext}") };
    let input: PathBuf = work.join(name);
    tokio::fs::copy(source, &input).await.map_err(|err| log_io("document copy", &err))?;
    let html = run(converter, &input, work).await?;
    Ok(sanitise(&html))
}

/// Starts the converter in `work` on `input` and collects its output within [`TIMEOUT`].
async fn run(converter: &Path, input: &Path, work: &Path) -> Result<String, Failure> {
    let mut cmd = Command::new(converter);
    cmd.env_clear()
        .current_dir(work)
        .args(["--to", "html", "--"])
        .arg(input)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|err| log_io("converter start", &err))?;
    match tokio::time::timeout(TIMEOUT, collect(&mut child)).await {
        Ok(Ok(done)) if done.success => Ok(String::from_utf8_lossy(&done.stdout).into_owned()),
        Ok(Ok(done)) => {
            tracing::warn!(target: "files", stderr = %stderr_excerpt(&done.stderr), "converter exited with a failure");
            Err(Failure)
        }
        Ok(Err(err)) => {
            stop(&mut child).await;
            Err(log_io("converter output", &err))
        }
        Err(_) => {
            tracing::warn!(target: "files", "converter timed out and was killed");
            stop(&mut child).await;
            Err(Failure)
        }
    }
}

/// Reads stdout (capped), stderr (capped) and the exit status of `child` together.
async fn collect(child: &mut Child) -> std::io::Result<Done> {
    let stdout = read_capped(child.stdout.take(), MAX_OUTPUT);
    let stderr = read_capped(child.stderr.take(), STDERR_CAP);
    let (stdout, stderr, status) = tokio::join!(stdout, stderr, child.wait());
    Ok(Done { stdout: stdout?, stderr: stderr?, success: status?.success() })
}

/// Reads at most `limit` bytes of `reader`, then discards the rest so the converter never blocks on a full pipe.
async fn read_capped<R: AsyncRead + Unpin>(reader: Option<R>, limit: usize) -> std::io::Result<Vec<u8>> {
    let Some(mut reader) = reader else {
        return Ok(Vec::new());
    };
    let mut buf = Vec::new();
    (&mut reader).take(limit as u64).read_to_end(&mut buf).await?;
    tokio::io::copy(&mut reader, &mut tokio::io::sink()).await?;
    Ok(buf)
}

/// Kills a converter that is still running and reaps it, so no process is left behind.
async fn stop(child: &mut Child) {
    let _ = child.start_kill();
    let _ = child.wait().await;
}

/// The first [`STDERR_CAP`] bytes of a converter's stderr as text for the log, at most [`STDERR_CAP`] bytes long.
#[must_use]
pub fn stderr_excerpt(raw: &[u8]) -> String {
    let head = &raw[..raw.len().min(STDERR_CAP)];
    let mut text = String::from_utf8_lossy(head).into_owned();
    while text.len() > STDERR_CAP {
        text.pop();
    }
    text
}

/// Passes converter HTML through the allow-list: no `script`, `style`, `iframe`, `object`, `embed`, `form` or
/// `input`; no event attributes; links only `http`, `https` and `mailto`; every link gets `rel="noopener noreferrer"`.
fn sanitise(html: &str) -> String {
    let mut builder = ammonia::Builder::default();
    builder
        .rm_tags(REMOVED_TAGS)
        .url_schemes(["http", "https", "mailto"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"));
    builder.clean(html).to_string()
}

/// Logs an I/O failure of the converter path with its kind only, and returns [`Failure`].
fn log_io(stage: &'static str, err: &std::io::Error) -> Failure {
    tracing::warn!(target: "files", stage, error = ?err.kind(), "office conversion failed");
    Failure
}

/// Start-up check of the configured converter path (D11): logs a warning when it is not an absolute path to an
/// existing file. Nothing is changed; the preview then reports the failure when it is used.
pub fn warn_if_unusable(settings: &FilesSettings) {
    if let Some(path) = &settings.office_converter {
        let candidate = Path::new(path);
        if !candidate.is_absolute() || !candidate.is_file() {
            tracing::warn!(target: "files", "configured office converter is not an existing absolute file");
        }
    }
}
