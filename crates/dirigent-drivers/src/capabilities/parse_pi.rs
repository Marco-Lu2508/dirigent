//! Parser of `pi list` (the Pi coding agent's package listing).
//!
//! Documented shape (Pi 0.84): headings `User packages:` and `Project packages:` at column 0; under each heading a
//! two-line record per package: the source spec indented by two spaces (`npm:@scope/name`, `git:host/user/repo`, a
//! URL or a local path) and the directory it resolved to indented by four. `No packages installed.` is an empty
//! list. Pi prints no version; when the spec is an npm spec with a `@version` suffix that suffix is the version.
//! A listed package is an installed, enabled package.

use dirigent_types::CapabilityKind;

use super::text::{Collector, Parsed, clean_text, valid_source};
use super::{MAX_INPUT_BYTES, MAX_LINE_BYTES, ParseError};

/// A record waiting for its directory line.
struct Pending {
    spec: String,
    heading: &'static str,
}

fn heading(line: &str) -> Option<&'static str> {
    match line.trim_end() {
        "User packages:" => Some("user packages"),
        "Project packages:" => Some("project packages"),
        _ => None,
    }
}

/// Splits `npm:name@1.2.3` or `npm:@scope/name@1.2.3` into the spec and its version, when the spec has one.
fn spec_version(spec: &str) -> Option<&str> {
    let rest = spec.strip_prefix("npm:")?;
    let (_, version) = rest.rsplit_once('@')?;
    (!version.is_empty() && version.chars().next().is_some_and(|c| c.is_ascii_digit())).then_some(version)
}

fn flush(found: &mut Collector, pending: Option<Pending>, path: Option<&str>) {
    let Some(Pending { spec, heading }) = pending else { return };
    let source = path.filter(|path| valid_source(path)).unwrap_or(heading);
    found.push(CapabilityKind::Package, &spec, spec_version(&spec), source, true);
}

/// Parses the output of `pi list`. Output with neither a heading nor the empty-list line is `NoPackageList`.
pub fn parse_pi(output: &str) -> Result<Parsed, ParseError> {
    if output.len() > MAX_INPUT_BYTES {
        return Err(ParseError::InputTooLarge);
    }
    let mut found = Collector::default();
    let mut current: Option<&'static str> = None;
    let mut recognised = false;
    let mut pending: Option<Pending> = None;
    for raw in output.split('\n') {
        if found.is_done() {
            break;
        }
        if raw.len() > MAX_LINE_BYTES {
            found.skip();
            continue;
        }
        let line = clean_text(raw);
        if line.trim().is_empty() {
            continue;
        }
        if line.trim() == "No packages installed." {
            recognised = true;
            continue;
        }
        if let Some(label) = heading(&line) {
            flush(&mut found, pending.take(), None);
            current = Some(label);
            recognised = true;
            continue;
        }
        let Some(label) = current else { continue };
        let indent = line.len() - line.trim_start_matches(' ').len();
        match indent {
            2 => {
                flush(&mut found, pending.take(), None);
                pending = Some(Pending { spec: line.trim().to_owned(), heading: label });
            }
            4.. => flush(&mut found, pending.take(), Some(line.trim())),
            _ => found.skip(),
        }
    }
    flush(&mut found, pending.take(), None);
    if recognised { Ok(found.finish()) } else { Err(ParseError::NoPackageList) }
}
