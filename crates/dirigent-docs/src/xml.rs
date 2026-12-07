//! Text extraction from OOXML XML parts.
//!
//! Text inside `t` elements is kept. A `p` (paragraph) or `si` (shared string) element ends a line. A DTD is refused
//! outright, so no entity can be declared; an entity reference that is not predefined (or a character reference) is an
//! error. Nesting deeper than [`MAX_DEPTH`] is an error, and the output is capped at [`MAX_OUTPUT`].

use quick_xml::Reader;
use quick_xml::escape::unescape;
use quick_xml::events::Event;

use crate::error::DocsError;
use crate::limits::{MAX_DEPTH, MAX_OUTPUT};

/// Returns the text of one XML part. Lines end at `p` and `si` elements; the result may end with a newline.
///
/// # Errors
///
/// [`DocsError::DtdRefused`] for a DTD, [`DocsError::Malformed`] for a syntax error, an unknown entity reference or
/// nesting deeper than [`MAX_DEPTH`], and [`DocsError::TooLarge`] when the text is longer than [`MAX_OUTPUT`].
pub fn text(data: &[u8]) -> Result<String, DocsError> {
    let mut reader = Reader::from_reader(data);
    let mut out = String::new();
    let mut buf = Vec::new();
    let mut depth: usize = 0;
    let mut in_text = false;
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|_| DocsError::Malformed)?;
        match event {
            Event::Start(start) => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return Err(DocsError::Malformed);
                }
                if start.local_name().as_ref() == "t" {
                    in_text = true;
                }
            }
            Event::End(end) => {
                depth = depth.saturating_sub(1);
                match end.local_name().as_ref() {
                    "t" => in_text = false,
                    "p" | "si" => out.push('\n'),
                    _ => {}
                }
            }
            Event::Empty(empty) => {
                if matches!(empty.local_name().as_ref(), "p" | "si") {
                    out.push('\n');
                }
            }
            Event::Text(text) => {
                if in_text {
                    out.push_str(&text.xml10_content());
                }
            }
            Event::GeneralRef(reference) => {
                if in_text {
                    let raw = format!("&{};", &*reference);
                    let resolved = unescape(&raw).map_err(|_| DocsError::Malformed)?;
                    out.push_str(&resolved);
                }
            }
            Event::DocType(_) => return Err(DocsError::DtdRefused),
            Event::Eof => break,
            _ => {}
        }
        if out.len() > MAX_OUTPUT {
            return Err(DocsError::TooLarge);
        }
        buf.clear();
    }
    Ok(out)
}
