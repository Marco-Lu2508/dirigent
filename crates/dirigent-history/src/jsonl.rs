//! A tolerant JSON Lines reader: one record per line, bad lines skipped and counted, memory bounded.

use std::io::BufRead;
use std::path::Path;

use crate::error::HistoryError;

/// Lines longer than this are skipped without being held in memory (a pasted image can make one line huge).
pub const MAX_LINE_BYTES: usize = 64 * 1024 * 1024;

/// What one pass over a JSONL stream saw.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JsonlStats {
    /// Lines handed to the callback.
    pub records: u32,
    /// Lines that were not UTF-8, not valid JSON, not a JSON object, over [`MAX_LINE_BYTES`], or cut off.
    pub skipped: u32,
}

/// Reads the file at `path` and calls `on_record` with every line that parses as a JSON object, in file order.
/// Blank lines are ignored. Bad lines (see [`JsonlStats::skipped`]) never stop the pass.
pub fn read_file(path: &Path, on_record: impl FnMut(serde_json::Value)) -> Result<JsonlStats, HistoryError> {
    let file = std::fs::File::open(path).map_err(|err| HistoryError::io(path, err))?;
    read_from(std::io::BufReader::with_capacity(256 * 1024, file), on_record)
        .map_err(|err| HistoryError::io(path, err))
}

/// [`read_file`] over any buffered reader. Fails only on an I/O error of the reader itself.
pub fn read_from(
    mut reader: impl BufRead,
    mut on_record: impl FnMut(serde_json::Value),
) -> std::io::Result<JsonlStats> {
    let mut stats = JsonlStats::default();
    let mut line = Vec::new();
    while let Some(complete) = next_line(&mut reader, &mut line)? {
        if !complete {
            stats.skipped = stats.skipped.saturating_add(1);
            continue;
        }
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        match std::str::from_utf8(&line).ok().and_then(|text| serde_json::from_str(text).ok()) {
            Some(value @ serde_json::Value::Object(_)) => {
                stats.records = stats.records.saturating_add(1);
                on_record(value);
            }
            _ => stats.skipped = stats.skipped.saturating_add(1),
        }
    }
    Ok(stats)
}

/// Reads the next line into `line` without its newline. `None` at the end of the stream; `Some(false)` when the
/// line exceeded [`MAX_LINE_BYTES`] and was dropped.
fn next_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> std::io::Result<Option<bool>> {
    line.clear();
    let mut too_long = false;
    let mut read_any = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Ok(read_any.then_some(!too_long));
        }
        read_any = true;
        let newline = available.iter().position(|&byte| byte == b'\n');
        let chunk = &available[..newline.unwrap_or(available.len())];
        if !too_long {
            if line.len() + chunk.len() > MAX_LINE_BYTES {
                too_long = true;
                line.clear();
            } else {
                line.extend_from_slice(chunk);
            }
        }
        let consumed = newline.map_or(available.len(), |at| at + 1);
        reader.consume(consumed);
        if newline.is_some() {
            return Ok(Some(!too_long));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &[u8]) -> (Vec<serde_json::Value>, JsonlStats) {
        let mut records = Vec::new();
        let stats = read_from(input, |value| records.push(value)).unwrap();
        (records, stats)
    }

    #[test]
    fn good_lines_are_read_and_bad_ones_counted() {
        let input = b"{\"a\":1}\n\n  \nnot json\n[1,2]\n\xff\xfe\n{\"b\":2}\r\n{\"cut\":";
        let (records, stats) = read(input);
        assert_eq!(records, vec![serde_json::json!({"a": 1}), serde_json::json!({"b": 2})]);
        assert_eq!(stats, JsonlStats { records: 2, skipped: 4 });
    }

    #[test]
    fn a_final_line_without_newline_is_read_when_complete() {
        let (records, stats) = read(b"{\"a\":1}\n{\"b\":2}");
        assert_eq!(records.len(), 2);
        assert_eq!(stats.skipped, 0);
    }

    #[test]
    fn empty_input_reads_nothing() {
        assert_eq!(read(b"").1, JsonlStats::default());
    }
}
