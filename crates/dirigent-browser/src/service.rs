//! The browser service (P4 PB5): one Chromium per profile, its CDP connection and the tab table.
//!
//! Every method checks policy and ownership before it sends anything. The tab table mutex is held only for map
//! updates; no CDP call is made while it is held.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};

use dirigent_types::{
    ActionResult, Annotation, BrowserAction, BrowserEvent, BrowserFrame, PageShare, Rect, SessionId, TabId,
};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast};
use url::Url;

use crate::actions;
use crate::annotate::{self, Pending};
use crate::cdp::{CdpClient, SessionHandle};
use crate::control::{self, Takeovers};
use crate::error::BrowserError;
use crate::launch::{BrowserConfig, Launched, launch};
use crate::screencast::Screencast;
use crate::share::{self, ConsoleBuffer, PendingShares};
use crate::ssrf::{BlockReason, UrlPolicy, check_url};
use crate::tabs::{Registry, Tab};

/// Frame rate of the screencasts when the caller sets none: the `frame_fps` default of the settings.
const DEFAULT_FRAME_FPS: u32 = 10;
/// Browser events a slow subscriber can queue before it skips the oldest.
const EVENT_BUFFER: usize = 64;

/// The browser of one profile: the Chromium process, its `DevTools` connection and the tabs of every session.
pub struct BrowserService {
    /// Owns the Chromium process group; `None` when the service attaches to an external endpoint in tests.
    _launched: Option<Launched>,
    client: CdpClient,
    policy: UrlPolicy,
    max_tabs: u32,
    tabs: Mutex<Registry>,
    next_tab: AtomicU64,
    /// The screencast of each tab that has a frame subscriber, with the session that owns the tab.
    screencasts: Mutex<HashMap<TabId, (SessionId, Screencast)>>,
    frame_fps: u32,
    /// Annotations drawn by the user and not yet sent with a prompt, per browser session.
    pending: Mutex<Pending>,
    /// The sessions whose browser the user has taken over.
    takeovers: Mutex<Takeovers>,
    /// Browser events; takeover changes for now.
    events: broadcast::Sender<BrowserEvent>,
    /// The console events of each open tab, buffered from the moment the tab opened.
    consoles: Mutex<HashMap<TabId, ConsoleBuffer>>,
    /// Page shares not yet sent with a prompt, per browser and agent session.
    shares: Mutex<PendingShares>,
}

impl BrowserService {
    /// Starts Chromium for `profile` and connects to it.
    ///
    /// `max_tabs_per_session` is the cap of [`BrowserService::open_tab`]; `policy` is the host allow list.
    ///
    /// # Errors
    ///
    /// Any [`BrowserError`] from [`launch`] or the `DevTools` connection.
    pub async fn start(
        cfg: BrowserConfig,
        profile: &str,
        policy: UrlPolicy,
        max_tabs_per_session: u32,
    ) -> Result<Self, BrowserError> {
        let launched = launch(&cfg, profile).await?;
        let client = CdpClient::connect(launched.ws_url()).await?;
        Ok(Self::build(Some(launched), client, policy, max_tabs_per_session))
    }

    /// Connects to an already running `DevTools` endpoint, such as the fake of the test kit.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Cdp`] when the WebSocket handshake fails.
    #[cfg(feature = "testkit")]
    pub async fn connect_to(
        ws_url: &str,
        policy: UrlPolicy,
        max_tabs_per_session: u32,
    ) -> Result<Self, BrowserError> {
        let client = CdpClient::connect(ws_url).await?;
        Ok(Self::build(None, client, policy, max_tabs_per_session))
    }

    fn build(launched: Option<Launched>, client: CdpClient, policy: UrlPolicy, max_tabs: u32) -> Self {
        Self {
            _launched: launched,
            client,
            policy,
            max_tabs,
            tabs: Mutex::new(Registry::default()),
            next_tab: AtomicU64::new(1),
            screencasts: Mutex::new(HashMap::new()),
            frame_fps: DEFAULT_FRAME_FPS,
            pending: Mutex::new(Pending::default()),
            takeovers: Mutex::new(Takeovers::default()),
            events: broadcast::channel(EVENT_BUFFER).0,
            consoles: Mutex::new(HashMap::new()),
            shares: Mutex::new(PendingShares::default()),
        }
    }

    /// Records a box the user drew over `tab` as a pending annotation of `session`.
    ///
    /// The note and the box are checked before anything is sent. The element under the box is read with fixed
    /// CDP calls; the page's script is never run. The pending list is checked for room before the browser is asked.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Invalid`] for a bad note or box, [`BrowserError::UnknownTab`] for a tab of another session,
    /// [`BrowserError::AnnotationLimit`] when the session has no room, and CDP errors from the browser.
    pub async fn annotate(
        &self,
        browser: &SessionId,
        agent: &SessionId,
        tab: &TabId,
        rect: Rect,
        note: &str,
    ) -> Result<Annotation, BrowserError> {
        annotate::validate_note(note)?;
        let owned = self.tabs.lock().await.owned(browser, tab)?;
        let viewport = annotate::read_viewport(&owned.cdp).await?;
        annotate::validate_rect(&rect, viewport)?;
        self.pending.lock().await.check_room(browser, agent)?;
        let (selector, text) = annotate::read_element(&owned.cdp, &rect).await?;
        let draft = Annotation { id: 0, tab: tab.clone(), selector, text, note: note.to_owned(), rect };
        self.pending.lock().await.add(browser, agent, draft)
    }

    /// The pending annotations for `agent` from every browser session, without removing them. Used to build the
    /// prompt block.
    pub async fn peek_agent_annotations(&self, agent: &SessionId) -> Vec<Annotation> {
        self.pending.lock().await.peek_agent(agent)
    }

    /// Clears the annotations of `agent` whose ids are in `sent`. Called only after the prompt carrying them was
    /// accepted; annotations added meanwhile and any not sent stay pending.
    pub async fn clear_agent_annotations(&self, agent: &SessionId, sent: &[u64]) {
        self.pending.lock().await.clear_agent(agent, sent);
    }

    /// Reads the console errors and the page's URL and title for `tab`, plus an MHTML snapshot when it is small enough.
    /// The buffered events are the last 200 of the tab. Nothing on the page is run.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] for a tab of another session, and CDP errors from the browser.
    pub async fn share_page(
        &self,
        session: &SessionId,
        tab: &TabId,
        max_errors: usize,
    ) -> Result<PageShare, BrowserError> {
        let owned = self.tabs.lock().await.owned(session, tab)?;
        let errors = match self.consoles.lock().await.get(tab) {
            Some(buffer) => buffer.errors(max_errors),
            None => Vec::new(),
        };
        let state = actions::read_state(&owned.cdp).await?;
        let snapshot_base64 = share::capture(&owned.cdp).await?;
        Ok(PageShare { tab: tab.clone(), url: state.url, title: state.title, errors, snapshot_base64 })
    }

    /// Keeps `share` pending for `agent`, to travel with its next prompt. Returns the share's id.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Invalid`] when the pair already holds too many pending shares.
    pub async fn add_share(
        &self,
        browser: &SessionId,
        agent: &SessionId,
        share: PageShare,
    ) -> Result<u64, BrowserError> {
        self.shares.lock().await.add(browser, agent, share)
    }

    /// The pending page shares of `agent` with their ids, oldest first. Nothing is removed.
    pub async fn peek_agent_shares(&self, agent: &SessionId) -> Vec<(u64, PageShare)> {
        self.shares.lock().await.peek_agent(agent)
    }

    /// Clears the page shares of `agent` whose ids are in `sent`, after the prompt carrying them was accepted.
    pub async fn clear_agent_shares(&self, agent: &SessionId, sent: &[u64]) {
        self.shares.lock().await.clear_agent(agent, sent);
    }

    /// Subscribes to the browser events. Takeover changes are the only events so far.
    #[must_use]
    pub fn events(&self) -> broadcast::Receiver<BrowserEvent> {
        self.events.subscribe()
    }

    /// Starts or ends the user's takeover of the browser of `session`. A change emits one `Takeover` event and clears
    /// the pointer of the session's screencasts; a repeated call changes nothing. The caller checks the owner.
    pub async fn takeover(&self, session: &SessionId, on: bool) {
        let changed = self.takeovers.lock().await.set(session, on);
        if !changed {
            return;
        }
        for (owner, cast) in self.screencasts.lock().await.values() {
            if owner == session {
                cast.clear_cursor();
            }
        }
        // A send error only means no subscriber is listening; the state change holds either way.
        let _ = self.events.send(BrowserEvent::Takeover { session: session.clone(), on });
    }

    /// Runs one action the user made by hand on a tab of `session` while that browser is taken over. Clicks are
    /// checked against the viewport and move the cursor.
    ///
    /// # Errors
    ///
    /// [`BrowserError::NotTakenOver`] when the takeover is off, [`BrowserError::Invalid`] for a bad action or a point
    /// outside the viewport (nothing is sent), [`BrowserError::UnknownTab`] for a tab of another session.
    pub async fn input(
        &self,
        session: &SessionId,
        tab: &TabId,
        action: BrowserAction,
    ) -> Result<ActionResult, BrowserError> {
        if !self.takeovers.lock().await.is_on(session) {
            return Err(BrowserError::NotTakenOver);
        }
        actions::validate(&action)?;
        let owned = self.tabs.lock().await.owned(session, tab)?;
        if let BrowserAction::Click { x, y } = &action {
            let viewport = annotate::read_viewport(&owned.cdp).await?;
            control::validate_cursor(*x, *y, viewport)?;
        }
        actions::run(&owned.cdp, &action).await?;
        if let BrowserAction::Click { x, y } = &action {
            self.set_cursor(tab, *x, *y).await;
        }
        actions::read_state(&owned.cdp).await
    }

    /// Closes one tab of `session`. The tab is forgotten and its target closed; another session's tab is refused.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] when the tab is missing or belongs to another session.
    pub async fn close_tab(&self, session: &SessionId, tab: &TabId) -> Result<(), BrowserError> {
        let target = self.tabs.lock().await.remove(session, tab)?;
        // Removing the screencast stops its pump and closes its frame subscriptions.
        self.screencasts.lock().await.remove(tab);
        self.consoles.lock().await.remove(tab);
        self.close_target(&target).await;
        Ok(())
    }

    /// Sets the frame rate of the screencasts started after this call. The default is 10 frames per second.
    #[must_use]
    pub fn with_frame_fps(mut self, frame_fps: u32) -> Self {
        self.frame_fps = frame_fps;
        self
    }

    /// Subscribes `session` to the screencast frames of `tab`. The first subscriber starts the screencast; later ones
    /// share it. Frames end when the session closes.
    ///
    /// # Errors
    ///
    /// [`BrowserError::UnknownTab`] when the tab is missing or belongs to another session; CDP errors from the start.
    pub async fn subscribe_frames(
        &self,
        session: &SessionId,
        tab: &TabId,
    ) -> Result<broadcast::Receiver<BrowserFrame>, BrowserError> {
        let owned = self.tabs.lock().await.owned(session, tab)?;
        if let Some((_, existing)) = self.screencasts.lock().await.get(tab) {
            return Ok(existing.subscribe());
        }
        let started = Screencast::start(owned.cdp, tab.clone(), self.frame_fps).await?;
        let mut casts = self.screencasts.lock().await;
        let (_, entry) = casts.entry(tab.clone()).or_insert_with(|| (session.clone(), started));
        Ok(entry.subscribe())
    }

    /// Records the pointer position of a click on `tab` for the frames that follow.
    async fn set_cursor(&self, tab: &TabId, x: f64, y: f64) {
        if let Some((_, screencast)) = self.screencasts.lock().await.get(tab) {
            screencast.set_cursor(x, y);
        }
    }

    /// Opens `url` in a new tab owned by `session`.
    ///
    /// The URL is checked against the policy before any request is sent.
    ///
    /// # Errors
    ///
    /// [`BrowserError::BlockedUrl`] when the policy refuses the URL, [`BrowserError::TabLimit`] when the session
    /// is at its cap, and CDP errors from the browser. A failed open leaves no target open.
    pub async fn open_tab(&self, session: SessionId, url: &Url) -> Result<TabId, BrowserError> {
        self.check_target(url).await?;
        self.tabs.lock().await.reserve(&session, self.max_tabs)?;
        let created = self.create(url).await;
        let mut table = self.tabs.lock().await;
        table.release(&session);
        let (target_id, cdp) = created?;
        let id = TabId::new(format!("tab-{}", self.next_tab.fetch_add(1, Ordering::Relaxed)));
        table.insert(id.clone(), Tab { session, target_id, cdp: cdp.clone() });
        drop(table);
        self.consoles.lock().await.insert(id.clone(), ConsoleBuffer::start(cdp));
        Ok(id)
    }

    /// Runs one action on a tab that `session` owns and returns the tab's URL and title afterwards.
    ///
    /// `Navigate` passes the policy check again before it is sent.
    ///
    /// # Errors
    ///
    /// [`BrowserError::Invalid`] for a bad action, [`BrowserError::UnknownTab`] for a tab of another session,
    /// [`BrowserError::BlockedUrl`] for a refused navigation, and CDP errors from the browser.
    pub async fn act(
        &self,
        session: &SessionId,
        tab: &TabId,
        action: BrowserAction,
    ) -> Result<ActionResult, BrowserError> {
        actions::validate(&action)?;
        let owned = self.tabs.lock().await.owned(session, tab)?;
        if self.takeovers.lock().await.is_on(session) {
            return Err(BrowserError::TakenOver);
        }
        if let BrowserAction::Navigate { url } = &action {
            let url = Url::parse(url).map_err(|_| BrowserError::Invalid("URL does not parse".to_owned()))?;
            self.check_target(&url).await?;
            navigate_on(&owned.cdp, &url).await?;
        } else {
            actions::run(&owned.cdp, &action).await?;
            if let BrowserAction::Click { x, y } = &action {
                self.set_cursor(tab, *x, *y).await;
            }
        }
        actions::read_state(&owned.cdp).await
    }

    /// Closes every tab of `session`. Each target is closed once; a second call finds no tabs and does nothing.
    pub async fn close_session(&self, session: &SessionId) {
        // A session that ends releases its takeover, and the UI hears about it.
        if self.takeovers.lock().await.set(session, false) {
            let _ = self.events.send(BrowserEvent::Takeover { session: session.clone(), on: false });
        }
        let ids = self.tabs.lock().await.tab_ids(session);
        let targets = self.tabs.lock().await.take_session(session);
        // Dropping a screencast stops its pump and closes its frame subscriptions.
        self.screencasts.lock().await.retain(|_, (owner, _)| owner != session);
        // Dropping a console buffer stops its pump.
        self.consoles.lock().await.retain(|tab, _| !ids.contains(tab));
        for target in &targets {
            self.close_target(target).await;
        }
    }

    /// Creates a target, attaches it flattened and navigates it. Closes the target again when a step fails.
    async fn create(&self, url: &Url) -> Result<(String, SessionHandle), BrowserError> {
        let created = self.client.send("Target.createTarget", json!({"url": "about:blank"}), None).await?;
        let target_id = string_field(&created, "targetId")?;
        let attached = self
            .client
            .send("Target.attachToTarget", json!({"targetId": target_id, "flatten": true}), None)
            .await;
        let attached = match attached {
            Ok(value) => value,
            Err(e) => {
                self.close_target(&target_id).await;
                return Err(e);
            }
        };
        let cdp = SessionHandle::new(self.client.clone(), string_field(&attached, "sessionId")?);
        if let Err(e) = navigate_on(&cdp, url).await {
            self.close_target(&target_id).await;
            return Err(e);
        }
        Ok((target_id, cdp))
    }

    /// Best-effort close of one target. A failed close is ignored: the tab is already out of the table.
    async fn close_target(&self, target_id: &str) {
        let _ = self.client.send("Target.closeTarget", json!({"targetId": target_id}), None).await;
    }

    /// Resolves the URL's host and applies the policy. Nothing is sent to the browser for a refused URL.
    async fn check_target(&self, url: &Url) -> Result<(), BrowserError> {
        let host = url.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
        let port = url.port_or_known_default().unwrap_or(0);
        let resolved: Vec<IpAddr> = match tokio::net::lookup_host((host, port)).await {
            Ok(addrs) => addrs.map(|addr| addr.ip()).collect(),
            Err(_) => Vec::new(),
        };
        check_url(url, &self.policy, &resolved)
            .map_err(|reason| BrowserError::BlockedUrl(reason_text(reason)))
    }
}

/// Sends `Page.navigate` on an attached tab. The caller has checked the URL.
async fn navigate_on(cdp: &SessionHandle, url: &Url) -> Result<(), BrowserError> {
    let reply = cdp.send("Page.navigate", json!({"url": url.as_str()})).await?;
    match reply.get("errorText").and_then(Value::as_str) {
        Some(text) => Err(BrowserError::Cdp(text.to_owned())),
        None => Ok(()),
    }
}

fn string_field(value: &Value, key: &str) -> Result<String, BrowserError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| BrowserError::Cdp(format!("reply has no {key}")))
}

/// A short reason for the error text. The URL itself is never included.
fn reason_text(reason: BlockReason) -> String {
    match reason {
        BlockReason::Scheme => "scheme is not http or https",
        BlockReason::HostNotAllowed => "host is not on the allow list",
        BlockReason::PrivateAddress(_) => "address is in a blocked range",
        BlockReason::NoAddress => "host did not resolve",
        BlockReason::Userinfo => "URL carries credentials",
    }
    .to_owned()
}
