//! Right-to-left lint for the UI stylesheets (PFL5, P5 look).
//!
//! The stylesheets in `crates/dirigent-ui/style/*.css` must use logical properties (`margin-inline-start`,
//! `padding-inline-end`, `text-align: start`, ...) instead of physical left and right forms, so that an Arabic
//! layout mirrors correctly. Comments are ignored. A justified exception is listed in
//! `crates/dirigent-ui/style/rtl-exceptions.txt` as `file.css:LINE # reason`, and the reason is mandatory.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Declarations whose physical form is forbidden (a property name followed by a colon).
const FORBIDDEN_PROPERTIES: [&str; 6] =
    ["margin-left", "margin-right", "padding-left", "padding-right", "border-left", "border-right"];

/// Bare `left:` and `right:` offsets are forbidden too; `inset-inline-start:` is the logical form.
const FORBIDDEN_OFFSETS: [&str; 2] = ["left", "right"];

/// One forbidden declaration found by the scan.
#[derive(Debug, PartialEq, Eq)]
struct Violation {
    file: String,
    line: usize,
    text: String,
}

/// Replaces every comment byte with a space, keeping newlines so line numbers stay correct.
fn strip_comments(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(source.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let end = source[index + 2..].find("*/").map_or(bytes.len(), |pos| index + 2 + pos + 2);
            for &byte in &bytes[index..end] {
                out.push(if byte == b'\n' { '\n' } else { ' ' });
            }
            index = end;
        } else {
            let ch = source[index..].chars().next().unwrap_or(' ');
            out.push(ch);
            index += ch.len_utf8();
        }
    }
    out
}

/// True when `ch` can continue a CSS identifier, so a match must not be preceded by one.
fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
}

/// True when `name` appears in `line` as a whole property token followed by optional spaces and a colon.
fn declares(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(pos, _)| {
        let before_ok = line[..pos].chars().next_back().is_none_or(|ch| !is_ident_char(ch));
        let after = line[pos + name.len()..].trim_start();
        before_ok && after.starts_with(':')
    })
}

/// True when a `text-align` or `float` declaration on `line` takes the value `left` or `right`.
fn physical_value(line: &str) -> bool {
    ["text-align", "float"].iter().any(|prop| {
        line.match_indices(prop).any(|(pos, _)| {
            let before_ok = line[..pos].chars().next_back().is_none_or(|ch| !is_ident_char(ch));
            let after = line[pos + prop.len()..].trim_start();
            let value = after.strip_prefix(':').map(str::trim_start);
            before_ok
                && value.is_some_and(|v| {
                    ["left", "right"].iter().any(|side| {
                        v.strip_prefix(side)
                            .is_some_and(|rest| !rest.chars().next().is_some_and(is_ident_char))
                    })
                })
        })
    })
}

/// Finds forbidden physical declarations in one stylesheet. `file` is only used for the report.
fn scan(file: &str, source: &str) -> Vec<Violation> {
    let stripped = strip_comments(source);
    let mut found = Vec::new();
    for (index, line) in stripped.lines().enumerate() {
        let forbidden = FORBIDDEN_PROPERTIES.iter().any(|name| declares(line, name))
            || FORBIDDEN_OFFSETS.iter().any(|name| declares(line, name))
            || physical_value(line);
        if forbidden {
            found.push(Violation {
                file: file.to_string(),
                line: index + 1,
                text: source.lines().nth(index).unwrap_or("").trim().to_string(),
            });
        }
    }
    found
}

/// Parses `rtl-exceptions.txt`: `file.css:LINE # reason` per line; blank lines and `#` comments are skipped.
/// Panics when an entry has no reason, because an exception without a reason is not allowed.
fn parse_exceptions(source: &str) -> BTreeSet<(String, usize)> {
    let mut set = BTreeSet::new();
    for raw in source.lines() {
        let entry = raw.trim();
        if entry.is_empty() || entry.starts_with('#') {
            continue;
        }
        let (location, reason) = entry.split_once('#').unwrap_or((entry, ""));
        assert!(!reason.trim().is_empty(), "rtl exception without a reason: {entry}");
        let (file, line) =
            location.trim().rsplit_once(':').unwrap_or_else(|| panic!("bad exception: {entry}"));
        let number: usize = line.trim().parse().unwrap_or_else(|_| panic!("bad line number: {entry}"));
        set.insert((file.trim().to_string(), number));
    }
    set
}

/// Removes the violations that an exception covers.
fn apply_exceptions(found: Vec<Violation>, exceptions: &BTreeSet<(String, usize)>) -> Vec<Violation> {
    found.into_iter().filter(|v| !exceptions.contains(&(v.file.clone(), v.line))).collect()
}

/// Path of the UI stylesheet directory, relative to this crate.
fn style_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("dirigent-ui").join("style")
}

#[test]
fn rtl_lint_passes_on_real_stylesheets() {
    let dir = style_dir();
    let exceptions_source =
        fs::read_to_string(dir.join("rtl-exceptions.txt")).expect("rtl-exceptions.txt exists");
    let exceptions = parse_exceptions(&exceptions_source);
    let mut all = Vec::new();
    for entry in fs::read_dir(&dir).expect("style directory exists") {
        let path = entry.expect("directory entry").path();
        if path.extension().is_some_and(|ext| ext == "css") {
            let name = path.file_name().expect("file name").to_string_lossy().into_owned();
            let source = fs::read_to_string(&path).expect("stylesheet is readable");
            all.extend(scan(&name, &source));
        }
    }
    let remaining = apply_exceptions(all, &exceptions);
    let report: Vec<String> =
        remaining.iter().map(|v| format!("{}:{}: {}", v.file, v.line, v.text)).collect();
    assert!(remaining.is_empty(), "physical CSS properties found, use logical forms:\n{}", report.join("\n"));
}

#[test]
fn physical_declaration_is_reported_with_file_and_line() {
    let source = ".a { color: red; }\n.x { margin-left: 4px; }\n";
    let found = scan("fixture.css", source);
    assert_eq!(
        found,
        vec![Violation { file: "fixture.css".into(), line: 2, text: ".x { margin-left: 4px; }".into() }]
    );
}

#[test]
fn exception_entry_silences_the_violation() {
    let source = ".x { margin-left: 4px; }\n";
    let exceptions = parse_exceptions("# header\nfixture.css:1 # the widget is mirrored by the host\n");
    assert_eq!(apply_exceptions(scan("fixture.css", source), &exceptions), Vec::new());
}

#[test]
fn exception_without_reason_is_rejected() {
    let result = std::panic::catch_unwind(|| parse_exceptions("fixture.css:1\n"));
    assert!(result.is_err());
}

#[test]
fn commented_physical_declaration_is_ignored() {
    let source = "/* .x { margin-left: 4px; } */\n.y {\n  /* padding-right: 2px;\n     text-align: left; */\n  margin-inline-start: 2px;\n}\n";
    assert_eq!(scan("fixture.css", source), Vec::new());
}

#[test]
fn logical_forms_and_offsets_pass() {
    let source = ".x { margin-inline-start: 1px; padding-inline-end: 2px; inset-inline-start: 0; text-align: end; float: inline-end; border-inline-end: 1px solid red; border-left-width: 1px; }\n";
    assert_eq!(scan("fixture.css", source), Vec::new());
}

#[test]
fn physical_offsets_and_values_are_reported() {
    for line in [
        ".x { left: 0; }",
        ".x { right: 0; }",
        ".x { text-align: right; }",
        ".x { float: left; }",
        ".x { border-right: 1px solid; }",
    ] {
        assert_eq!(scan("fixture.css", line).len(), 1, "expected a violation in: {line}");
    }
}
