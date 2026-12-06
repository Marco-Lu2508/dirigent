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

/// The pending annotations of every session, with the id counter that numbers them.
#[derive(Default)]
pub struct Pending {
    next_id: u64,
    by_session: HashMap<SessionId, Vec<Annotation>>,
}

impl Pending {
    /// Fails with [`BrowserError::AnnotationLimit`] when `session` already holds [`MAX_PENDING`] annotations.
    ///
    /// # Errors
    ///
    /// [`BrowserError::AnnotationLimit`] at the cap.
    pub fn check_room(&self, session: &SessionId) -> Result<(), BrowserError> {
        if self.by_session.get(session).map_or(0, Vec::len) >= MAX_PENDING {
            Err(BrowserError::AnnotationLimit)
        } else {
            Ok(())
        }
    }

    /// Numbers `annotation` and keeps it pending for `session`. Returns the stored copy.
    ///
    /// # Errors
    ///
    /// [`BrowserError::AnnotationLimit`] at the cap.
    pub fn add(
        &mut self,
        session: &SessionId,
        mut annotation: Annotation,
    ) -> Result<Annotation, BrowserError> {
        self.check_room(session)?;
        self.next_id = self.next_id.saturating_add(1);
        annotation.id = self.next_id;
        self.by_session.entry(session.clone()).or_default().push(annotation.clone());
        Ok(annotation)
    }

    /// Removes and returns the pending annotations of `session`. A second call returns nothing.
    pub fn take(&mut self, session: &SessionId) -> Vec<Annotation> {
        self.by_session.remove(session).unwrap_or_default()
    }
}

/// The text block a prompt carries for `annotations`, one line each. The text is the page's own text, unchanged: the
/// agent reads it as data, and the UI escapes it where it renders.
#[must_use]
pub fn render_block(annotations: &[Annotation]) -> String {
    annotations
        .iter()
        .map(|a| format!("Annotation {}: selector={}, text={}, note={}", a.id, a.selector, a.text, a.note))
        .collect::<Vec<_>>()
        .join("\n")
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

fn invalid(reason: &str) -> BrowserError {
    BrowserError::Invalid(reason.to_owned())
}
