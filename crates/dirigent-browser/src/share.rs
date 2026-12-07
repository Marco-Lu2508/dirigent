//! Page shares of the browser service (P4 PB10): the console errors of a tab and an optional snapshot, handed to the
//! agent with its next prompt.
//!
//! [`ConsoleBuffer`] runs one pump per tab from the moment the tab opens. It enables the `Runtime` and `Log` domains
//! and keeps the last [`EVENT_WINDOW`] console events, so a share reads what the page logged before it. Nothing from
//! the page is executed. Error text is bounded and kept as plain text; escaping happens in [`render_share`].

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_types::{ConsoleError, PageShare, SessionId};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use crate::annotate::escape;
use crate::cdp::{CdpEvent, SessionHandle};
use crate::error::BrowserError;

/// Console events kept per tab. Older events are dropped before a share reads the buffer.
pub const EVENT_WINDOW: usize = 200;
/// Most errors one share carries, whatever the caller asks for.
pub const MAX_ERRORS: usize = 200;
/// Largest MHTML snapshot kept, in bytes.
pub const SNAPSHOT_LIMIT: usize = 2 * 1024 * 1024;
/// Longest error message kept, in characters.
pub const MAX_MESSAGE_CHARS: usize = 2_000;
/// Pending shares per pair of browser and agent session. The next one past this is refused until a prompt takes them.
pub const MAX_PENDING_SHARES: usize = 20;

/// The console events of one tab, pumped from the moment the tab opened.
pub struct ConsoleBuffer {
    events: Arc<Mutex<VecDeque<CdpEvent>>>,
    pump: JoinHandle<()>,
}

impl ConsoleBuffer {
    /// Subscribes to the tab's events, then enables the `Runtime` and `Log` domains in the background. The
    /// subscription is taken before this returns, so no event after it is lost.
    #[must_use]
    pub fn start(cdp: SessionHandle) -> Self {
        let mut rx = cdp.subscribe();
        let events = Arc::new(Mutex::new(VecDeque::with_capacity(EVENT_WINDOW)));
        let sink = Arc::clone(&events);
        let pump = tokio::spawn(async move {
            // Best effort: a browser that refuses a domain leaves the buffer empty, and the share says so by having no errors.
            let _ = cdp.send("Runtime.enable", json!({})).await;
            let _ = cdp.send("Log.enable", json!({})).await;
            while let Some(event) = rx.recv().await {
                if !is_console(&event.method) {
                    continue;
                }
                let mut queue = lock(&sink);
                if queue.len() == EVENT_WINDOW {
                    queue.pop_front();
                }
                queue.push_back(event);
            }
        });
        Self { events, pump }
    }

    /// The most recent `max` error entries in the buffer, oldest first.
    #[must_use]
    pub fn errors(&self, max: usize) -> Vec<ConsoleError> {
        let queue = lock(&self.events);
        console_errors(&queue, max)
    }
}

impl Drop for ConsoleBuffer {
    fn drop(&mut self) {
        self.pump.abort();
    }
}

fn is_console(method: &str) -> bool {
    matches!(method, "Runtime.consoleAPICalled" | "Log.entryAdded")
}

/// The error entries among `events`, keeping the `max` most recent (capped at [`MAX_ERRORS`]).
#[must_use]
pub fn console_errors(events: &VecDeque<CdpEvent>, max: usize) -> Vec<ConsoleError> {
    let mut found: Vec<ConsoleError> = events.iter().filter_map(error_of).collect();
    let keep_from = found.len().saturating_sub(max.min(MAX_ERRORS));
    found.split_off(keep_from)
}

/// The error entry of one event: a `console.error` call or a `Log` entry of level `error`. Anything else is `None`.
fn error_of(event: &CdpEvent) -> Option<ConsoleError> {
    let message = match event.method.as_str() {
        "Runtime.consoleAPICalled" => {
            if event.params.get("type").and_then(Value::as_str) != Some("error") {
                return None;
            }
            let args = event.params.get("args").and_then(Value::as_array)?;
            args.iter().map(remote_text).collect::<Vec<_>>().join(" ")
        }
        "Log.entryAdded" => {
            let entry = event.params.get("entry")?;
            if entry.get("level").and_then(Value::as_str) != Some("error") {
                return None;
            }
            entry.get("text").and_then(Value::as_str)?.to_owned()
        }
        _ => return None,
    };
    Some(ConsoleError {
        level: "error".to_owned(),
        message: message.chars().take(MAX_MESSAGE_CHARS).collect(),
    })
}

/// The text of one console argument: its value when it is a primitive, else its description.
fn remote_text(arg: &Value) -> String {
    match arg.get("value") {
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => arg.get("description").and_then(Value::as_str).unwrap_or_default().to_owned(),
    }
}

/// Captures the tab as MHTML and returns it base64 encoded, or `None` when it is larger than [`SNAPSHOT_LIMIT`].
///
/// # Errors
///
/// [`BrowserError::Cdp`] when the browser's answer has no `data` text.
pub async fn capture(cdp: &SessionHandle) -> Result<Option<String>, BrowserError> {
    let reply = cdp.send("Page.captureSnapshot", json!({"format": "mhtml"})).await?;
    let data = reply
        .get("data")
        .and_then(Value::as_str)
        .ok_or_else(|| BrowserError::Cdp("malformed snapshot reply".to_owned()))?;
    Ok(snapshot_base64(data))
}

/// Base64 of the snapshot, or `None` when it is over the limit.
#[must_use]
pub fn snapshot_base64(mhtml: &str) -> Option<String> {
    (mhtml.len() <= SNAPSHOT_LIMIT).then(|| STANDARD.encode(mhtml.as_bytes()))
}

/// The text block a prompt carries for one share. Every value is escaped with the annotation rule, so the page's text
/// cannot close the block or start a line of its own. The agent reads it as data.
#[must_use]
pub fn render_share(share: &PageShare) -> String {
    let mut out = String::from("<dirigent-page-share>\n");
    out.push_str("Page: url=");
    out.push_str(&escape(&share.url));
    out.push_str(", title=");
    out.push_str(&escape(&share.title));
    out.push('\n');
    for error in &share.errors {
        out.push_str("Console error: level=");
        out.push_str(&escape(&error.level));
        out.push_str(", message=");
        out.push_str(&escape(&error.message));
        out.push('\n');
    }
    out.push_str("</dirigent-page-share>");
    out
}

/// Page shares waiting for the next prompt of an agent session, keyed by the browser session that made them.
#[derive(Default)]
pub struct PendingShares {
    next_id: u64,
    items: Vec<PendingShare>,
}

struct PendingShare {
    id: u64,
    browser: SessionId,
    agent: SessionId,
    share: PageShare,
}

impl PendingShares {
    /// Keeps `share` pending for the pair and returns its id.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Invalid`] when the pair already holds [`MAX_PENDING_SHARES`] shares.
    pub fn add(
        &mut self,
        browser: &SessionId,
        agent: &SessionId,
        share: PageShare,
    ) -> Result<u64, BrowserError> {
        let held = self.items.iter().filter(|p| &p.browser == browser && &p.agent == agent).count();
        if held >= MAX_PENDING_SHARES {
            return Err(BrowserError::Invalid("too many pending page shares".to_owned()));
        }
        self.next_id = self.next_id.saturating_add(1);
        let id = self.next_id;
        self.items.push(PendingShare { id, browser: browser.clone(), agent: agent.clone(), share });
        Ok(id)
    }

    /// The pending shares of `agent` from every browser session, oldest first. Nothing is removed.
    #[must_use]
    pub fn peek_agent(&self, agent: &SessionId) -> Vec<(u64, PageShare)> {
        self.items.iter().filter(|p| &p.agent == agent).map(|p| (p.id, p.share.clone())).collect()
    }

    /// Removes the shares of `agent` whose ids are in `sent`; the others stay pending.
    pub fn clear_agent(&mut self, agent: &SessionId, sent: &[u64]) {
        self.items.retain(|p| &p.agent != agent || !sent.contains(&p.id));
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
