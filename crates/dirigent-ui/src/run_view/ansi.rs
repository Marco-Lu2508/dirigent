//! Terminal text cleanup for script output: strips escape sequences and lays out carriage returns.

/// Longest escape sequence the stripper keeps; a longer one is dropped as invalid.
const MAX_ESCAPE_LEN: usize = 4096;

/// Where the stripper stands inside an escape sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Plain text.
    Text,
    /// After ESC.
    Escape,
    /// Inside a CSI sequence (`ESC [`).
    Csi,
    /// Inside an OSC sequence (`ESC ]`).
    Osc,
    /// After ESC inside an OSC sequence; `\` ends it.
    OscEscape,
    /// After CR, until the next character shows whether it is CRLF.
    CarriageReturn,
}

/// Removes CSI and OSC escape sequences from terminal output, one chunk at a time.
///
/// An incomplete sequence at the end of a chunk is kept and finished by the next chunk. CRLF becomes LF. A lone CR is
/// kept as `\r` for [`render_text`]. An invalid sequence is dropped up to the offending character, which is then kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnsiStripper {
    mode: Mode,
    seq_len: usize,
}

impl Default for AnsiStripper {
    fn default() -> Self {
        Self::new()
    }
}

impl AnsiStripper {
    /// A stripper at the start of a stream.
    #[must_use]
    pub const fn new() -> Self {
        Self { mode: Mode::Text, seq_len: 0 }
    }

    /// Feeds one chunk and returns the visible text it produced.
    pub fn push(&mut self, chunk: &str) -> String {
        let mut out = String::with_capacity(chunk.len());
        for c in chunk.chars() {
            self.feed(c, &mut out);
        }
        out
    }

    /// Ends the stream: a CR still waiting for its LF is emitted as a lone CR.
    pub fn finish(&mut self) -> String {
        if self.mode == Mode::CarriageReturn {
            self.mode = Mode::Text;
            "\r".to_owned()
        } else {
            String::new()
        }
    }

    fn feed(&mut self, c: char, out: &mut String) {
        match self.mode {
            Mode::Text => self.text(c, out),
            Mode::CarriageReturn => {
                self.mode = Mode::Text;
                if c == '\n' {
                    out.push('\n');
                } else {
                    out.push('\r');
                    self.text(c, out);
                }
            }
            Mode::Escape => match c {
                '[' => self.enter(Mode::Csi),
                ']' => self.enter(Mode::Osc),
                '\u{1b}' => {}
                // A two-byte escape such as `ESC 7`.
                ' '..='~' => self.enter(Mode::Text),
                _ => self.abort(c, out),
            },
            Mode::Csi => {
                self.seq_len += 1;
                match c {
                    _ if self.seq_len > MAX_ESCAPE_LEN => self.abort(c, out),
                    '\u{20}'..='\u{3f}' => {}
                    '\u{40}'..='\u{7e}' => self.enter(Mode::Text),
                    _ => self.abort(c, out),
                }
            }
            Mode::Osc => {
                self.seq_len += 1;
                match c {
                    _ if self.seq_len > MAX_ESCAPE_LEN => self.abort(c, out),
                    '\u{7}' => self.enter(Mode::Text),
                    '\u{1b}' => self.mode = Mode::OscEscape,
                    '\n' | '\r' => self.abort(c, out),
                    _ => {}
                }
            }
            Mode::OscEscape => match c {
                '\\' => self.enter(Mode::Text),
                _ => self.abort(c, out),
            },
        }
    }

    fn text(&mut self, c: char, out: &mut String) {
        match c {
            '\u{1b}' => self.enter(Mode::Escape),
            '\r' => self.mode = Mode::CarriageReturn,
            _ => out.push(c),
        }
    }

    fn enter(&mut self, mode: Mode) {
        self.mode = mode;
        self.seq_len = 0;
    }

    /// Drops the sequence in progress and handles `c` as plain text.
    fn abort(&mut self, c: char, out: &mut String) {
        self.enter(Mode::Text);
        self.text(c, out);
    }
}

/// Strips escape sequences from a complete text. Used to render the whole buffer.
#[must_use]
pub fn strip_all(raw: &str) -> String {
    let mut stripper = AnsiStripper::new();
    let mut out = stripper.push(raw);
    out.push_str(&stripper.finish());
    out
}

/// Lays out stripped output as a terminal would: CR returns to the start of the line and later characters overwrite
/// it, LF starts a new line.
#[must_use]
pub fn render_text(stripped: &str) -> String {
    let mut lines: Vec<Vec<char>> = vec![Vec::new()];
    let mut col = 0usize;
    for c in stripped.chars() {
        match c {
            '\n' => {
                lines.push(Vec::new());
                col = 0;
            }
            '\r' => col = 0,
            _ => {
                let Some(line) = lines.last_mut() else { continue };
                if col < line.len() {
                    line[col] = c;
                } else {
                    line.push(c);
                }
                col += 1;
            }
        }
    }
    lines.iter().map(|line| line.iter().collect::<String>()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(chunks: &[&str]) -> String {
        let mut stripper = AnsiStripper::new();
        let mut out: String = chunks.iter().map(|c| stripper.push(c)).collect();
        out.push_str(&stripper.finish());
        out
    }

    #[test]
    fn strips_sgr_cursor_and_osc_sequences() {
        assert_eq!(strip(&["\x1b[31mred\x1b[0m plain"]), "red plain");
        assert_eq!(strip(&["a\x1b[2K\x1b[1;5Hb"]), "ab");
        assert_eq!(strip(&["\x1b]0;window title\x07text"]), "text");
        assert_eq!(strip(&["\x1b]8;;http://x\x1b\\link"]), "link");
        assert_eq!(strip(&["\x1b7saved\x1b8"]), "saved");
    }

    #[test]
    fn keeps_lone_cr_and_converts_crlf() {
        assert_eq!(strip(&["10%\r20%"]), "10%\r20%");
        assert_eq!(strip(&["one\r\ntwo\n"]), "one\ntwo\n");
        assert_eq!(strip(&["end\r"]), "end\r");
    }

    #[test]
    fn carries_split_escapes_across_chunks() {
        assert_eq!(strip(&["\x1b[3", "1mred"]), "red");
        assert_eq!(strip(&["\x1b", "[0mok"]), "ok");
        assert_eq!(strip(&["\x1b]0;ti", "tle\x07done"]), "done");
        assert_eq!(strip(&["x\r", "\ny"]), "x\ny");
    }

    #[test]
    fn drops_invalid_sequences_and_keeps_the_offending_character() {
        assert_eq!(strip(&["\x1b\x01x"]), "\x01x");
        assert_eq!(strip(&["\x1b[1\x07ok"]), "\x07ok");
        assert_eq!(strip(&["\x1b[\n"]), "\n");
        assert_eq!(strip(&["\x1b\x1b[0mz"]), "z");
    }

    #[test]
    fn oversized_escape_is_dropped_not_kept_forever() {
        let long = format!("\x1b]{}", "x".repeat(MAX_ESCAPE_LEN + 10));
        assert!(strip(&[&long, "tail"]).ends_with("tail"));
    }

    #[test]
    #[allow(clippy::cast_possible_truncation)] // Fuzz helper: indices are reduced modulo a small length first.
    fn random_input_never_panics() {
        let pool: Vec<char> = "\u{1b}[]\\\r\n\u{7}; 1mé\u{7f}ü\u{0}".chars().collect();
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..1000 {
            let len = (next() % 64) as usize;
            let text: String = (0..len).map(|_| pool[(next() % pool.len() as u64) as usize]).collect();
            let mut stripper = AnsiStripper::new();
            let mut rest = text.as_str();
            while !rest.is_empty() {
                let take = (next() % 5 + 1) as usize;
                let cut: usize = rest.chars().take(take).map(char::len_utf8).sum();
                let (head, tail) = rest.split_at(cut);
                let _ = stripper.push(head);
                rest = tail;
            }
            let _ = stripper.finish();
        }
    }

    #[test]
    fn render_text_applies_carriage_returns() {
        assert_eq!(render_text("10%\r20%\nnext"), "20%\nnext");
        assert_eq!(render_text("abcd\rxy"), "xycd");
        assert_eq!(render_text("héllo\rH"), "Héllo");
    }
}
