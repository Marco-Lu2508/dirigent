//! Output of one script run: decoded text kept in memory and addressed by byte offsets of the decoded text.

/// Decoded bytes kept per run; the oldest are dropped beyond this.
pub const KEEP_BYTES: usize = 256 * 1024;

/// Decodes a byte stream as lossy UTF-8 across read boundaries: an incomplete sequence at the end of a read waits
/// for the next read instead of becoming a replacement character.
#[derive(Debug, Default)]
pub struct Utf8Carry {
    pending: Vec<u8>,
}

impl Utf8Carry {
    /// Appends raw bytes and returns the text that can be decoded now.
    pub fn push(&mut self, input: &[u8]) -> String {
        let mut bytes = std::mem::take(&mut self.pending);
        bytes.extend_from_slice(input);
        let mut out = String::new();
        let mut rest = bytes.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(valid) => {
                    out.push_str(valid);
                    break;
                }
                Err(err) => {
                    let (valid, after) = rest.split_at(err.valid_up_to());
                    // `valid_up_to` marks a prefix that is valid UTF-8 by definition.
                    out.push_str(std::str::from_utf8(valid).unwrap_or_default());
                    if let Some(len) = err.error_len() {
                        out.push(char::REPLACEMENT_CHARACTER);
                        rest = &after[len..];
                    } else {
                        self.pending = after.to_vec();
                        break;
                    }
                }
            }
        }
        out
    }

    /// Flushes what is left at the end of the stream: an incomplete sequence becomes one replacement character.
    pub fn finish(&mut self) -> String {
        if self.pending.is_empty() {
            String::new()
        } else {
            self.pending.clear();
            char::REPLACEMENT_CHARACTER.to_string()
        }
    }
}

/// The retained tail of a run's decoded output.
#[derive(Debug, Default)]
pub struct OutputBuffer {
    text: String,
    total: u64,
}

impl OutputBuffer {
    /// Bytes of decoded output produced so far, including dropped ones.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Offset of the first retained byte.
    #[must_use]
    pub fn start(&self) -> u64 {
        self.total - self.text.len() as u64
    }

    /// Appends a chunk and drops the oldest text beyond [`KEEP_BYTES`], cutting at a character boundary.
    pub fn append(&mut self, chunk: &str) {
        self.text.push_str(chunk);
        self.total += chunk.len() as u64;
        if self.text.len() > KEEP_BYTES {
            let mut cut = self.text.len() - KEEP_BYTES;
            while !self.text.is_char_boundary(cut) {
                cut += 1;
            }
            self.text.drain(..cut);
        }
    }

    /// The retained text from `since` on, with the offset it actually starts at. An offset older than the retained
    /// text starts at the oldest retained byte; one past the end yields an empty text at the end.
    #[must_use]
    pub fn read_from(&self, since: u64) -> (u64, &str) {
        let start = self.start();
        // The distance from `start` is at most the retained length, which always fits in `usize`.
        let mut index = usize::try_from(since.clamp(start, self.total) - start).unwrap_or(self.text.len());
        while !self.text.is_char_boundary(index) {
            index += 1;
        }
        (start + index as u64, &self.text[index..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_sequence_waits_for_the_next_read() {
        let mut carry = Utf8Carry::default();
        let euro = "€".as_bytes();
        assert_eq!(carry.push(&euro[..2]), "");
        assert_eq!(carry.push(&euro[2..]), "€");
    }

    #[test]
    fn invalid_bytes_become_replacement_characters() {
        let mut carry = Utf8Carry::default();
        assert_eq!(carry.push(b"a\xffb"), "a\u{FFFD}b");
        assert_eq!(carry.push(&[0xE2]), "");
        assert_eq!(carry.finish(), "\u{FFFD}");
    }

    #[test]
    fn buffer_keeps_the_tail_and_offsets_stay_absolute() {
        let mut buf = OutputBuffer::default();
        let chunk = "x".repeat(KEEP_BYTES);
        buf.append(&chunk);
        buf.append("tail");
        assert_eq!(buf.total(), (KEEP_BYTES + 4) as u64);
        assert_eq!(buf.start(), 4);
        let (offset, text) = buf.read_from(0);
        assert_eq!(offset, 4);
        assert_eq!(text.len(), KEEP_BYTES);
        let (offset, text) = buf.read_from(buf.total() - 4);
        assert_eq!((offset, text), (buf.total() - 4, "tail"));
    }
}
