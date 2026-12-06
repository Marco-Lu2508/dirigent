//! Annotations of the browser service (P4 PB9): a box the user drew over a page, resolved to the element under it.
//!
//! Nothing from the page is executed: the only script is the fixed [`ELEMENT_READER`] string, which reads the element
//! and writes nothing. Every value that comes back is length-checked before it is kept. Pending annotations are held in
//! memory per session and are taken (and so cleared) once the prompt that carries them has been sent.

use std::collections::HashMap;

use dirigent_types::{Annotation, Rect, SessionId};
use serde_json::{Value, json};

use crate::cdp::SessionHandle;
use crate::error::BrowserError;

/// Longest note the user can write, in characters.
pub const MAX_NOTE_CHARS: usize = 2_000;
/// Longest selector kept, in characters.
pub const MAX_SELECTOR_CHARS: usize = 512;
/// Longest element text kept, in characters.
pub const MAX_TEXT_CHARS: usize = 500;
/// Pending annotations per session. The next one past this is refused until a prompt takes the list.
pub const MAX_PENDING: usize = 50;

/// The fixed function run on the element under the box. It reads the element's id or its `nth-child` path and its
/// `innerText`, and returns both as an object. It only reads; the id is used only when it is a plain identifier.
const ELEMENT_READER: &str = r"function () {
  const el = this;
  let selector = '';
  if (el.id && /^[A-Za-z0-9_-]+$/.test(el.id) && document.querySelectorAll('#' + el.id).length === 1) {
    selector = '#' + el.id;
  } else {
    const parts = [];
    let node = el;
    while (node && node.nodeType === 1 && node !== document.documentElement) {
      const parent = node.parentElement;
      const index = parent ? Array.prototype.indexOf.call(parent.children, node) + 1 : 1;
      parts.unshift(node.tagName.toLowerCase() + ':nth-child(' + index + ')');
      node = parent;
    }
    selector = ['html'].concat(parts).join(' > ');
  }
  return { selector: selector, text: String(el.innerText || '') };
}";

/// Checks a note: at most [`MAX_NOTE_CHARS`] characters, and no control character except newline and tab.
///
/// # Errors
///
/// [`BrowserError::Invalid`] when the note is too long or holds a control character (such as NUL).
pub fn validate_note(note: &str) -> Result<(), BrowserError> {
    if note.chars().count() > MAX_NOTE_CHARS {
        return Err(invalid("note is longer than 2,000 characters"));
    }
    if note.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(invalid("note has a control character"));
    }
    Ok(())
}

/// Checks a box: every value finite, a positive size, and the whole box inside the viewport.
///
/// # Errors
///
/// [`BrowserError::Invalid`] for a non-finite value, an empty box, or a box outside the viewport.
pub fn validate_rect(rect: &Rect, viewport: (f64, f64)) -> Result<(), BrowserError> {
    if ![rect.x, rect.y, rect.w, rect.h].iter().all(|v| v.is_finite()) {
        return Err(invalid("box has a value that is not finite"));
    }
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return Err(invalid("box has no area"));
    }
    let inside =
        rect.x >= 0.0 && rect.y >= 0.0 && rect.x + rect.w <= viewport.0 && rect.y + rect.h <= viewport.1;
    if !inside {
        return Err(invalid("box is outside the viewport"));
    }
    Ok(())
}

/// Reads the viewport size in CSS pixels, as `(width, height)`.
///
/// # Errors
///
/// [`BrowserError::Cdp`] when the browser's answer is not two numbers.
pub async fn read_viewport(cdp: &SessionHandle) -> Result<(f64, f64), BrowserError> {
    let reply = cdp
        .send("Runtime.evaluate", json!({"expression": "[innerWidth, innerHeight]", "returnByValue": true}))
        .await?;
    let pair = reply.pointer("/result/value").and_then(Value::as_array);
    match pair.map(|p| (p.first().and_then(Value::as_f64), p.get(1).and_then(Value::as_f64))) {
        Some((Some(w), Some(h))) => Ok((w, h)),
        _ => Err(BrowserError::Cdp("malformed viewport size".to_owned())),
    }
}

/// Resolves the centre of `rect` to the element under it and reads its selector and text.
///
/// # Errors
///
/// [`BrowserError::Cdp`] when no element is under the box or the browser's answer is malformed.
pub async fn read_element(cdp: &SessionHandle, rect: &Rect) -> Result<(String, String), BrowserError> {
    let hit = cdp
        .send("DOM.getNodeForLocation", json!({"x": rect.x + rect.w / 2.0, "y": rect.y + rect.h / 2.0}))
        .await?;
    let backend = hit
        .get("backendNodeId")
        .and_then(Value::as_u64)
        .ok_or_else(|| BrowserError::Cdp("no element under the box".to_owned()))?;
    let resolved = cdp.send("DOM.resolveNode", json!({"backendNodeId": backend})).await?;
    let object = resolved
        .pointer("/object/objectId")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowserError::Cdp("element has no object id".to_owned()))?;
    let reply = cdp
        .send(
            "Runtime.callFunctionOn",
            json!({"objectId": object, "functionDeclaration": ELEMENT_READER, "returnByValue": true}),
        )
        .await?;
    let value = reply.pointer("/result/value");
    let selector = value.and_then(|v| v.get("selector")).and_then(Value::as_str);
    let text = value.and_then(|v| v.get("text")).and_then(Value::as_str);
    match (selector, text) {
        (Some(s), Some(t)) => Ok((truncate(s, MAX_SELECTOR_CHARS), truncate(t, MAX_TEXT_CHARS))),
        _ => Err(BrowserError::Cdp("malformed element reply".to_owned())),
    }
}

/// Pending annotations, keyed by the pair (browser session, agent session), with the id counter that numbers them.
/// An annotation is kept for one agent session only: another agent session never sees it.
#[derive(Default)]
pub struct Pending {
    next_id: u64,
    by_key: HashMap<(SessionId, SessionId), Vec<Annotation>>,
}

impl Pending {
    /// Fails with [`BrowserError::AnnotationLimit`] when the pair already holds [`MAX_PENDING`] annotations.
    ///
    /// # Errors
    ///
    /// [`BrowserError::AnnotationLimit`] at the cap.
    pub fn check_room(&self, browser: &SessionId, agent: &SessionId) -> Result<(), BrowserError> {
        if self.by_key.get(&key(browser, agent)).map_or(0, Vec::len) >= MAX_PENDING {
            Err(BrowserError::AnnotationLimit)
        } else {
            Ok(())
        }
    }

    /// Numbers `annotation` and keeps it pending for the pair. Returns the stored copy.
    ///
    /// # Errors
    ///
    /// [`BrowserError::AnnotationLimit`] at the cap.
    pub fn add(
        &mut self,
        browser: &SessionId,
        agent: &SessionId,
        mut annotation: Annotation,
    ) -> Result<Annotation, BrowserError> {
        self.check_room(browser, agent)?;
        self.next_id = self.next_id.saturating_add(1);
        annotation.id = self.next_id;
        self.by_key.entry(key(browser, agent)).or_default().push(annotation.clone());
        Ok(annotation)
    }

    /// The pending annotations of every browser session for `agent`, oldest first. Nothing is removed.
    #[must_use]
    pub fn peek_agent(&self, agent: &SessionId) -> Vec<Annotation> {
        let mut out: Vec<Annotation> = self
            .by_key
            .iter()
            .filter(|((_, a), _)| a == agent)
            .flat_map(|(_, list)| list.iter().cloned())
            .collect();
        out.sort_by_key(|a| a.id);
        out
    }

    /// Removes the annotations of `agent` whose ids are in `sent`; the others stay pending. Ids are unique across
    /// sessions, so the id alone identifies an annotation.
    pub fn clear_agent(&mut self, agent: &SessionId, sent: &[u64]) {
        self.by_key.retain(|(_, a), list| {
            if a == agent {
                list.retain(|ann| !sent.contains(&ann.id));
            }
            !list.is_empty()
        });
    }
}

fn key(browser: &SessionId, agent: &SessionId) -> (SessionId, SessionId) {
    (browser.clone(), agent.clone())
}

/// The text block a prompt carries for `annotations`, or an empty string when there are none.
///
/// The block is delimited by `<dirigent-annotations>` and `</dirigent-annotations>`. Every value from the page or the
/// user is escaped first (`&`, `<`, `>`, and control characters as numeric references), so a note cannot write the
/// closing tag or start a line of its own. The agent reads the block as data.
#[must_use]
pub fn render_block(annotations: &[Annotation]) -> String {
    if annotations.is_empty() {
        return String::new();
    }
    let mut out = String::from("<dirigent-annotations>\n");
    for a in annotations {
        out.push_str("Annotation ");
        out.push_str(&a.id.to_string());
        out.push_str(": selector=");
        out.push_str(&escape(&a.selector));
        out.push_str(", text=");
        out.push_str(&escape(&a.text));
        out.push_str(", note=");
        out.push_str(&escape(&a.note));
        out.push('\n');
    }
    out.push_str("</dirigent-annotations>");
    out
}

/// Escapes text for the annotation block. Every character that could end the block or start a line is replaced.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_control() => {
                out.push_str("&#");
                out.push_str(&(c as u32).to_string());
                out.push(';');
            }
            c => out.push(c),
        }
    }
    out
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn invalid(reason: &str) -> BrowserError {
    BrowserError::Invalid(reason.to_owned())
}
