//! The line-by-line state machine behind [`parse_patch`](super::parse_patch).

use dirigent_types::diff::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};

use super::header::{apply_header, malformed, parse_hunk_header};
use super::paths::split_git_header;

use super::{ParsedPatch, PatchError, PatchLimits};

/// Parser state: the file being read, the hunk being read, and the caps.
// The four flags are independent states of the scan, so an enum would not make them clearer.
#[allow(clippy::struct_excessive_bools, reason = "independent scan states, see above")]
struct Parser<'a> {
    limits: &'a PatchLimits,
    files: Vec<FileDiff>,
    truncated: bool,
    stop: bool,
    lines: usize,
    current: Option<FileDiff>,
    /// The current file was dropped by `max_files`; its lines are ignored.
    skipping: bool,
    /// A binary file body (`GIT binary patch` data) is ignored until the next file.
    body_skip: bool,
    hunk: Option<Hunk>,
    old_no: u32,
    new_no: u32,
}

/// Parses `patch` under `limits`; see [`parse_patch`](super::parse_patch).
pub(super) fn parse(patch: &str, limits: &PatchLimits) -> Result<ParsedPatch, PatchError> {
    let mut lines: Vec<&str> = patch.split('\n').collect();
    // A trailing newline yields an empty last piece that is not a line of the patch.
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut parser = Parser {
        limits,
        files: Vec::new(),
        truncated: false,
        stop: false,
        lines: 0,
        current: None,
        skipping: false,
        body_skip: false,
        hunk: None,
        old_no: 0,
        new_no: 0,
    };
    for (index, line) in lines.into_iter().enumerate() {
        if parser.stop {
            break;
        }
        parser.feed(line, index + 1)?;
    }
    parser.finish_hunk();
    parser.finish_file();
    Ok(ParsedPatch { files: parser.files, truncated: parser.truncated })
}

impl Parser<'_> {
    /// Handles one line. `number` is its 1-based position in the patch.
    fn feed(&mut self, line: &str, number: usize) -> Result<(), PatchError> {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            self.finish_hunk();
            self.finish_file();
            self.body_skip = false;
            return self.begin_file(rest, number);
        }
        if self.skipping || self.body_skip || self.current.is_none() {
            return Ok(());
        }
        if let Some(spec) = line.strip_prefix("@@") {
            return self.start_hunk(spec, number);
        }
        if self.hunk.is_some() {
            return self.body_line(line, number);
        }
        let Some(file) = self.current.as_mut() else {
            return Ok(());
        };
        if apply_header(file, line, number)? {
            self.body_skip = true;
        }
        Ok(())
    }

    /// Starts a file block from the text after `diff --git `, honouring `max_files`.
    fn begin_file(&mut self, rest: &str, number: usize) -> Result<(), PatchError> {
        if self.files.len() >= self.limits.max_files {
            self.skipping = true;
            self.truncated = true;
            return Ok(());
        }
        self.skipping = false;
        // The `diff --git` header gives both paths; rename/copy lines and `+++` override them later.
        let (_, path) = split_git_header(rest).ok_or_else(|| malformed(number))?;
        self.current = Some(FileDiff {
            path,
            old_path: None,
            status: FileStatus::Modified,
            binary: false,
            submodule: false,
            old_mode: None,
            new_mode: None,
            similarity: None,
            additions: 0,
            deletions: 0,
            hunks: Vec::new(),
            truncated: false,
            token: String::new(),
        });
        Ok(())
    }

    /// Closes the current hunk and appends it to the current file with the next id.
    fn finish_hunk(&mut self) {
        if let Some(mut hunk) = self.hunk.take()
            && let Some(file) = self.current.as_mut()
        {
            hunk.id = u32::try_from(file.hunks.len()).unwrap_or(u32::MAX);
            file.hunks.push(hunk);
        }
    }

    /// Closes the current file: a submodule keeps no hunks or counts, then the file joins the output.
    fn finish_file(&mut self) {
        if let Some(mut file) = self.current.take() {
            if file.submodule {
                file.hunks.clear();
                file.additions = 0;
                file.deletions = 0;
            }
            self.files.push(file);
        }
    }

    /// Starts a hunk from the text after `@@`.
    fn start_hunk(&mut self, spec: &str, number: usize) -> Result<(), PatchError> {
        self.finish_hunk();
        let hunk = parse_hunk_header(spec).ok_or(malformed(number))?;
        self.old_no = hunk.old_start;
        self.new_no = hunk.new_start;
        self.hunk = Some(hunk);
        Ok(())
    }

    /// Reads one body line of the current hunk, enforcing `max_lines`.
    fn body_line(&mut self, line: &str, number: usize) -> Result<(), PatchError> {
        if self.lines >= self.limits.max_lines {
            if let Some(file) = self.current.as_mut() {
                file.truncated = true;
            }
            self.truncated = true;
            self.stop = true;
            return Ok(());
        }
        self.lines += 1;
        let text = line.get(1..).unwrap_or("");
        let Some(file) = self.current.as_mut() else {
            return Ok(());
        };
        match line.as_bytes().first() {
            Some(b'\\') => {
                if let Some(last) = self.hunk.as_mut().and_then(|hunk| hunk.lines.last_mut()) {
                    last.no_newline = true;
                }
                return Ok(());
            }
            Some(b'+' | b'-') if text.starts_with("Subproject commit") => file.submodule = true,
            _ => {}
        }
        let (kind, old_no, new_no) = match line.as_bytes().first() {
            Some(b'-') => {
                file.deletions += 1;
                (LineKind::Removed, Some(self.old_no), None)
            }
            Some(b'+') => {
                file.additions += 1;
                (LineKind::Added, None, Some(self.new_no))
            }
            Some(b' ') | None => (LineKind::Context, Some(self.old_no), Some(self.new_no)),
            Some(_) => return Err(malformed(number)),
        };
        match kind {
            LineKind::Removed => self.old_no += 1,
            LineKind::Added => self.new_no += 1,
            LineKind::Context => {
                self.old_no += 1;
                self.new_no += 1;
            }
        }
        let body = DiffLine { kind, old_no, new_no, text: text.to_owned(), no_newline: false };
        if let Some(hunk) = self.hunk.as_mut() {
            hunk.lines.push(body);
        }
        Ok(())
    }
}
