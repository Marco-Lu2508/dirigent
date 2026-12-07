//! OOXML text (docx, xlsx, pptx). The archive is read entry by entry from memory; nothing is extracted to disk.
//!
//! Only the text parts are parsed: `word/document.xml`, `xl/sharedStrings.xml` and `ppt/slides/slideN.xml`. Macro parts
//! (`vbaProject.bin`) are reported by name and never read. Every entry is checked before any part is read: name, symlink
//! bit, declared size and compression ratio, entry count and declared total.

use std::io::{Cursor, Read, Seek};

use dirigent_types::platform::{DocKind, DocPreview};
use zip::ZipArchive;

use crate::error::DocsError;
use crate::limits::{MAX_ENTRIES, MAX_OUTPUT, MAX_PART, MAX_RATIO, MAX_TOTAL};

/// Entries smaller than this are exempt from the ratio check (a tiny file may compress well without being a bomb).
const RATIO_FLOOR: u64 = 1024 * 1024;

/// One archive entry that passed the checks: its index in the archive and its name.
type Entry = (usize, String);

/// Previews the OOXML document in `data`. The kind comes from the parts present, not from the extension.
///
/// # Errors
///
/// Any [`DocsError`] of the archive, entry or XML checks. See the module docs.
pub fn preview(data: &[u8]) -> Result<DocPreview, DocsError> {
    let mut archive = ZipArchive::new(Cursor::new(data)).map_err(|_| DocsError::Malformed)?;
    let (entries, macros_present) = inventory(&mut archive)?;
    let find = |name: &str| entries.iter().find(|(_, n)| n == name).map(|(index, _)| *index);
    let (kind, parts) = if let Some(index) = find("word/document.xml") {
        (DocKind::Word, vec![index])
    } else if find("xl/workbook.xml").is_some() {
        (DocKind::Spreadsheet, find("xl/sharedStrings.xml").into_iter().collect())
    } else if find("ppt/presentation.xml").is_some() {
        (DocKind::Presentation, slides(&entries))
    } else {
        return Err(DocsError::Malformed);
    };
    let mut total = 0u64;
    let mut text = String::new();
    for index in parts {
        let bytes = read_part(&mut archive, index, &mut total)?;
        text.push_str(&crate::xml::text(&bytes)?);
        if text.len() > MAX_OUTPUT {
            return Err(DocsError::TooLarge);
        }
    }
    while text.ends_with('\n') {
        text.pop();
    }
    Ok(DocPreview { kind, pages: Vec::new(), text: Some(text), macros_present })
}

/// Checks every entry without reading its data. Returns the accepted entries and whether a macro part is present.
fn inventory<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<(Vec<Entry>, bool), DocsError> {
    if archive.len() > MAX_ENTRIES {
        return Err(DocsError::TooManyEntries);
    }
    let mut entries = Vec::with_capacity(archive.len());
    let mut macros_present = false;
    let mut declared: u64 = 0;
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|_| DocsError::Malformed)?;
        let name = file.name().map_err(|_| DocsError::Malformed)?.into_owned();
        if file.is_symlink() || !safe_name(&name) || file.enclosed_name().is_none() {
            return Err(DocsError::UnsafeEntry);
        }
        if !file.is_dir() {
            let (size, packed) = (file.size(), file.compressed_size());
            if size > RATIO_FLOOR && (packed == 0 || size / packed > MAX_RATIO) {
                return Err(DocsError::ZipBomb);
            }
            declared = declared.saturating_add(size);
            if declared > MAX_TOTAL {
                return Err(DocsError::ZipBomb);
            }
        }
        if name.rsplit('/').next().is_some_and(|base| base.eq_ignore_ascii_case("vbaProject.bin")) {
            macros_present = true;
        }
        entries.push((index, name));
    }
    Ok((entries, macros_present))
}

/// `true` for a relative name with no empty, `..` or Windows-style component.
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.contains('\0')
        && name.split('/').all(|part| part != "..")
}

/// The slide parts in slide-number order (`ppt/slides/slide10.xml` after `slide9.xml`).
fn slides(entries: &[Entry]) -> Vec<usize> {
    let mut found: Vec<(u32, usize)> = entries
        .iter()
        .filter_map(|(index, name)| slide_number(name).map(|number| (number, *index)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, index)| index).collect()
}

/// The `N` of `ppt/slides/slideN.xml`, or `None` for any other name.
fn slide_number(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("ppt/slides/slide")?.strip_suffix(".xml")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Reads one part, refusing more than [`MAX_PART`] bytes of real data and more than [`MAX_TOTAL`] over all parts.
fn read_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    total: &mut u64,
) -> Result<Vec<u8>, DocsError> {
    let file = archive.by_index(index).map_err(|_| DocsError::Malformed)?;
    let mut buf = Vec::new();
    file.take(MAX_PART + 1).read_to_end(&mut buf).map_err(|_| DocsError::Malformed)?;
    let read = u64::try_from(buf.len()).unwrap_or(u64::MAX);
    if read > MAX_PART {
        return Err(DocsError::ZipBomb);
    }
    *total = total.saturating_add(read);
    if *total > MAX_TOTAL {
        return Err(DocsError::ZipBomb);
    }
    Ok(buf)
}
