//! Terminal output to console text: escape sequences removed, lines assembled, links found.
//!
//! [`strip_ansi`] and [`find_urls`] are the pure helpers. [`OutputFilter`] is the streaming form the login runner
//! uses: it takes raw PTY bytes in chunks of any size (an escape sequence or a UTF-8 character may be cut in two)
//! and hands out finished lines at once. A half-written line, such as a prompt, leaves only when asked for.

use std::collections::HashSet;

/// Longest escape string (OSC, DCS, APC, ...) that is swallowed. A longer one is abandoned so output cannot vanish.
const MAX_STRING: usize = 4096;
/// Longest part of a line held back before it is handed out as a partial line.
const MAX_LINE: usize = 8192;
/// Longest URL that is reported; a longer one is more likely a mangled token than a link.
const MAX_URL: usize = 4096;
/// Most distinct links one filter reports.
const MAX_LINKS: usize = 64;

/// Removes terminal control sequences from `input` and returns what a person would read.
///
/// Colours, cursor moves, window titles and other escape sequences (CSI, OSC, DCS, APC and the two-character forms)
/// are dropped. `\r\n` becomes `\n`. A lone `\r`, or an erase-line, returns to the start of the line, so a progress
/// line that rewrites itself keeps only its last version; a backspace removes the previous character. Other control
/// characters are dropped; tabs and all printable text are kept.
#[must_use]
pub fn strip_ansi(input: &str) -> String {
    let mut filter = OutputFilter::new();
    let mut out = filter.feed(input.as_bytes()).text;
    out.push_str(&filter.finish().text);
    out
}

/// Returns the `http` and `https` URLs in `text`, in order of appearance.
///
/// A URL ends at whitespace or at a character that cannot be part of one (`<`, `>`, `"`, a backtick, ...). Trailing
/// sentence punctuation is not part of it, and a closing bracket only when an opening one inside the URL matches it.
/// Other schemes, a scheme glued to a word (`xhttps://`) and a scheme without a host are not links.
#[must_use]
pub fn find_urls(text: &str) -> Vec<String> {
    text.split(|c: char| !is_url_char(c)).filter_map(url_in).map(str::to_owned).collect()
}

fn is_url_char(c: char) -> bool {
    c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '`' | '\\' | '^' | '{' | '}' | '|')
}

/// The URL inside one run of URL characters: `(see:https://x.test/a),` holds `https://x.test/a`.
fn url_in(word: &str) -> Option<&str> {
    let colon = word.find("://")?;
    let scheme_len = word[..colon].bytes().rev().take_while(u8::is_ascii_alphabetic).count();
    let start = colon - scheme_len;
    let scheme = &word[start..colon];
    let glued = word[..start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "+-_".contains(c));
    let url = trim_url(&word[start..]);
    let host = url.get(scheme_len + 3..)?.chars().next()?;
    let known = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    (known && !glued && url.len() <= MAX_URL && (host.is_ascii_alphanumeric() || host == '[')).then_some(url)
}

/// Drops trailing punctuation, and closing brackets that have no opening one inside the URL.
fn trim_url(mut url: &str) -> &str {
    while let Some(last) = url.chars().next_back() {
        let unbalanced =
            |open: char, close: char| last == close && url.matches(close).count() > url.matches(open).count();
        if !(".,;:!?'*".contains(last) || unbalanced('(', ')') || unbalanced('[', ']')) {
            break;
        }
        url = &url[..url.len() - 1];
    }
    url
}

/// Where the escape-sequence parser is.
#[derive(Default)]
enum Esc {
    #[default]
    Ground,
    /// After ESC.
    Escape,
    /// Inside a CSI sequence, with the parameter bytes seen so far.
    Csi(String),
    /// Inside an OSC (`osc`) or a DCS/SOS/PM/APC string. `esc` is set after an ESC that may start the terminator.
    Str { osc: bool, esc: bool, body: String },
}

/// What one call of an [`OutputFilter`] hands out.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleaned {
    /// Clean text, ready for a console.
    pub text: String,
    /// Links seen for the first time, in order.
    pub links: Vec<String>,
}

/// Streaming form of [`strip_ansi`] with link detection. See the module documentation.
#[derive(Default)]
pub struct OutputFilter {
    /// The start of a UTF-8 character that the last chunk cut off.
    utf8: Vec<u8>,
    esc: Esc,
    /// The line being written, including the part already handed out.
    line: String,
    /// How many bytes of `line` were handed out as a partial line.
    sent: usize,
    /// A carriage return came last: the next character starts the line again.
    cr: bool,
    seen: HashSet<String>,
}

impl OutputFilter {
    /// A filter at the start of a stream.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds raw bytes and returns the lines they finished. A half-written line stays inside.
    pub fn feed(&mut self, bytes: &[u8]) -> Cleaned {
        let mut out = Cleaned::default();
        let mut data = std::mem::take(&mut self.utf8);
        data.extend_from_slice(bytes);
        let mut rest = data.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    self.chars(text, &mut out);
                    break;
                }
                Err(err) => {
                    let (good, bad) = rest.split_at(err.valid_up_to());
                    self.chars(&String::from_utf8_lossy(good), &mut out);
                    if let Some(skip) = err.error_len() {
                        self.chars("\u{fffd}", &mut out);
                        rest = bad.get(skip..).unwrap_or_default();
                    } else {
                        self.utf8 = bad.to_vec();
                        break;
                    }
                }
            }
        }
        out
    }

    /// True while a half-written line waits that [`Self::flush_partial`] would hand out.
    #[must_use]
    pub fn has_partial(&self) -> bool {
        !self.cr && self.line.len() > self.sent
    }

    /// Hands out the half-written line, so a prompt shows although no newline follows it. A line that a carriage
    /// return is about to rewrite (a spinner frame) stays back.
    pub fn flush_partial(&mut self) -> Cleaned {
        let mut out = Cleaned::default();
        if !self.cr {
            self.emit_partial(&mut out);
        }
        out
    }

    /// The stream ended: hands out whatever is left and forgets any unfinished sequence.
    pub fn finish(&mut self) -> Cleaned {
        let mut out = Cleaned::default();
        self.cr = false;
        self.emit_partial(&mut out);
        self.utf8.clear();
        self.esc = Esc::Ground;
        out
    }

    fn chars(&mut self, text: &str, out: &mut Cleaned) {
        for c in text.chars() {
            match std::mem::take(&mut self.esc) {
                Esc::Ground => self.ground(c, out),
                Esc::Escape => self.after_escape(c, out),
                Esc::Csi(params) => self.in_csi(c, params, out),
                Esc::Str { osc, esc, body } => self.in_string(c, osc, esc, body, out),
            }
        }
    }

    fn ground(&mut self, c: char, out: &mut Cleaned) {
        match c {
            '\u{1b}' => self.esc = Esc::Escape,
            '\r' => self.cr = true,
            '\n' => {
                self.cr = false;
                self.line.push('\n');
                out.text.push_str(&self.line[self.sent..]);
                let line = std::mem::take(&mut self.line);
                self.scan(&line, out);
                self.sent = 0;
            }
            '\u{8}' => {
                if self.line.len() > self.sent {
                    self.line.pop();
                }
            }
            c if c.is_control() && c != '\t' => {}
            c => {
                if std::mem::take(&mut self.cr) {
                    self.restart_line(out);
                }
                self.line.push(c);
                if self.line.len() - self.sent >= MAX_LINE {
                    self.emit_partial(out);
                }
            }
        }
    }

    fn after_escape(&mut self, c: char, out: &mut Cleaned) {
        match c {
            '[' => self.esc = Esc::Csi(String::new()),
            ']' => self.esc = Esc::Str { osc: true, esc: false, body: String::new() },
            'P' | 'X' | '^' | '_' => self.esc = Esc::Str { osc: false, esc: false, body: String::new() },
            // Intermediate bytes (`ESC ( B` selects a character set) and a repeated ESC: the final byte follows.
            '\u{20}'..='\u{2f}' | '\u{1b}' => self.esc = Esc::Escape,
            // Any other final byte (`ESC 7`, `ESC =`, `ESC c`, `ESC \`) completes a two-character sequence.
            '\u{30}'..='\u{7e}' => {}
            _ => self.ground(c, out),
        }
    }

    fn in_csi(&mut self, c: char, mut params: String, out: &mut Cleaned) {
        match c {
            '\u{30}'..='\u{3f}' => {
                if params.len() < 32 {
                    params.push(c);
                }
                self.esc = Esc::Csi(params);
            }
            '\u{20}'..='\u{2f}' => self.esc = Esc::Csi(params),
            // Erase the whole line, or move to the first column: both start the line again. Other finals are dropped.
            '\u{40}'..='\u{7e}' => match (c, params.as_str()) {
                ('K', "2") => self.restart_line(out),
                ('G', "" | "0" | "1") => self.cr = true,
                _ => {}
            },
            '\u{1b}' => self.esc = Esc::Escape,
            _ => self.ground(c, out),
        }
    }

    fn in_string(&mut self, c: char, osc: bool, esc: bool, mut body: String, out: &mut Cleaned) {
        if c == '\u{7}' || (esc && c == '\\') {
            // OSC 8 is a hyperlink, `8;<params>;<uri>`: the uri is a link even when the visible text says otherwise.
            let uri = body.strip_prefix("8;").and_then(|rest| rest.split_once(';')).map(|(_, uri)| uri);
            for url in uri.filter(|_| osc).map_or_default(find_urls) {
                self.report(url, out);
            }
        } else if esc {
            self.after_escape(c, out);
        } else if c == '\u{1b}' {
            self.esc = Esc::Str { osc, esc: true, body };
        } else if body.len() < MAX_STRING {
            body.push(c);
            self.esc = Esc::Str { osc, esc: false, body };
        }
    }

    /// Starts the line again. Text of it that was already handed out stays, so the new text goes below it.
    fn restart_line(&mut self, out: &mut Cleaned) {
        if self.sent > 0 {
            out.text.push('\n');
        }
        self.line.clear();
        self.sent = 0;
    }

    fn emit_partial(&mut self, out: &mut Cleaned) {
        if self.line.len() > self.sent {
            out.text.push_str(&self.line[self.sent..]);
            self.sent = self.line.len();
            let line = std::mem::take(&mut self.line);
            self.scan(&line, out);
            self.line = line;
        }
    }

    fn scan(&mut self, line: &str, out: &mut Cleaned) {
        for url in find_urls(line) {
            self.report(url, out);
        }
    }

    fn report(&mut self, url: String, out: &mut Cleaned) {
        if self.seen.len() < MAX_LINKS && self.seen.insert(url.clone()) {
            out.links.push(url);
        }
    }
}
