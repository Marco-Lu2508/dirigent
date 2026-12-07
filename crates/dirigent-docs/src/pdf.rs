//! PDF preview through the external poppler tools (ADR 0004, design D5). `pdftotext` gives the text; `pdftoppm`
//! renders one page as PNG. The PDF is written to a private work directory and never parsed in this process.
//! No JavaScript is run and nothing is fetched: poppler is given a local file only.

use std::path::Path;

use dirigent_types::platform::{DocKind, DocPreview};

use crate::convert::{Tools, WorkDir, run_tool};
use crate::error::DocsError;
use crate::limits::{MAX_PAGES, TIMEOUT};

/// File name of the PDF inside the work directory.
const INPUT: &str = "document.pdf";

/// Text of the PDF, with at most [`MAX_PAGES`] pages.
///
/// # Errors
///
/// [`DocsError::Unavailable`] when `pdftotext` is not in `tools`, and the errors of [`run_tool`] otherwise.
pub fn preview(data: &[u8], tools: &Tools) -> Result<DocPreview, DocsError> {
    let exe = tools.pdftotext.as_deref().ok_or(DocsError::Unavailable)?;
    let work = WorkDir::new()?;
    let input = work.path().join(INPUT);
    std::fs::write(&input, data).map_err(|e| DocsError::Io(e.kind()))?;
    let pages = MAX_PAGES.to_string();
    let input_arg = input.to_string_lossy().into_owned();
    let out = run_tool(
        exe,
        &["-enc", "UTF-8", "-nopgbrk", "-l", pages.as_str(), input_arg.as_str(), "-"],
        work.path(),
        TIMEOUT,
    )?;
    let text = String::from_utf8_lossy(&out).into_owned();
    Ok(DocPreview { kind: DocKind::Pdf, pages: Vec::new(), text: Some(text), macros_present: false })
}

/// Renders page `page` (1-based, at most [`MAX_PAGES`]) of the PDF as PNG bytes at 96 dpi.
///
/// # Errors
///
/// [`DocsError::Unavailable`] when `pdftoppm` is absent, [`DocsError::Malformed`] for a page outside the bound, and
/// the errors of [`run_tool`] otherwise.
pub fn render_page(data: &[u8], tools: &Tools, page: u32) -> Result<Vec<u8>, DocsError> {
    let exe = tools.pdftoppm.as_deref().ok_or(DocsError::Unavailable)?;
    if page == 0 || page > MAX_PAGES {
        return Err(DocsError::Malformed);
    }
    let work = WorkDir::new()?;
    let input = work.path().join(INPUT);
    std::fs::write(&input, data).map_err(|e| DocsError::Io(e.kind()))?;
    let prefix = work.path().join("page");
    let number = page.to_string();
    let input_arg = input.to_string_lossy().into_owned();
    let prefix_arg = prefix.to_string_lossy().into_owned();
    let _ = run_tool(
        exe,
        &[
            "-png",
            "-r",
            "96",
            "-singlefile",
            "-f",
            number.as_str(),
            "-l",
            number.as_str(),
            input_arg.as_str(),
            prefix_arg.as_str(),
        ],
        work.path(),
        TIMEOUT,
    )?;
    let png = Path::new(&prefix_arg).with_extension("png");
    std::fs::read(png).map_err(|e| DocsError::Io(e.kind()))
}
