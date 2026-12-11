//! Pure logic of the personal agent pane (P3 CS13b): persona and rules validation that mirrors the server limits, the
//! brain choices, the hand-off option restriction (Q2: `Conversation` only), the timeline cursor paging state and the
//! push permission state machine with the subscription validation. No DOM here; `tests/personal_view.rs` runs it
//! natively.

use std::fmt::Write;

use dirigent_protocol::api::{
    BrainRefBody, HandOffTarget, PersonalCreateRequest, PersonalHandOffRequest, PersonalTimelineResponse,
    PersonalUpdateRequest, PushSubscribeRequest, TimelineEntryBody,
};

/// Longest persona the server accepts, in characters (`MAX_PERSONA_CHARS`).
pub const PERSONA_MAX_CHARS: usize = 4_000;
/// Longest rules text the server accepts, in characters (`MAX_RULES_CHARS`).
pub const RULES_MAX_CHARS: usize = 4_000;
/// Most rule lines the server accepts (`MAX_RULE_LINES`).
pub const RULE_MAX_LINES: usize = 50;
/// Longest agent name, in characters. Chosen to mirror the automation name limit; the server is the authority.
pub const NAME_MAX_CHARS: usize = 120;
/// Page size the timeline asks for.
pub const TIMELINE_PAGE: usize = 50;

/// Why a persona draft is refused on the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonaError {
    /// The name is empty or too long.
    Name,
    /// The persona is longer than [`PERSONA_MAX_CHARS`].
    Persona,
    /// The rules are longer than [`RULES_MAX_CHARS`].
    Rules,
    /// The rules have more than [`RULE_MAX_LINES`] lines.
    RuleLines,
}

impl PersonaError {
    /// Inline message for the field.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::Name => "The name must be 1 to 120 characters.",
            Self::Persona => "The persona must be at most 4,000 characters.",
            Self::Rules => "The rules must be at most 4,000 characters.",
            Self::RuleLines => "The rules must be at most 50 lines.",
        }
    }
}

/// The persona form as typed by the user.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PersonaDraft {
    /// Display name (used on create only).
    pub name: String,
    /// Persona text.
    pub persona: String,
    /// Rules, one per line.
    pub rules: String,
    /// Identifier of the brain agent; empty when none is chosen.
    pub brain_agent_id: String,
    /// Profile of the brain; empty means none.
    pub brain_profile: String,
}

/// Checks the draft against the server limits. The name is checked only when `check_name` is set (create).
///
/// # Errors
///
/// Returns the first [`PersonaError`] that the draft breaks.
pub fn validate_persona(draft: &PersonaDraft, check_name: bool) -> Result<(), PersonaError> {
    if check_name {
        let name_len = draft.name.chars().count();
        if name_len == 0 || name_len > NAME_MAX_CHARS {
            return Err(PersonaError::Name);
        }
    }
    if draft.persona.chars().count() > PERSONA_MAX_CHARS {
        return Err(PersonaError::Persona);
    }
    if draft.rules.chars().count() > RULES_MAX_CHARS {
        return Err(PersonaError::Rules);
    }
    if draft.rules.lines().count() > RULE_MAX_LINES {
        return Err(PersonaError::RuleLines);
    }
    Ok(())
}

/// Optional text: an empty string means no value.
fn optional(text: &str) -> Option<String> {
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

/// The brain of the draft as the protocol body.
fn brain(draft: &PersonaDraft) -> BrainRefBody {
    BrainRefBody { agent_id: draft.brain_agent_id.trim().to_owned(), profile: optional(&draft.brain_profile) }
}

/// Builds the `PUT personal` body for an existing agent. The timeline and memory are kept by the server.
#[must_use]
pub fn update_body(id: &str, draft: &PersonaDraft) -> PersonalUpdateRequest {
    PersonalUpdateRequest {
        id: id.to_owned(),
        persona: draft.persona.clone(),
        rules: draft.rules.clone(),
        brain: brain(draft),
    }
}

/// Builds the `POST personal/create` body for a new agent. The name is trimmed (a name of only spaces is
/// refused by [`validate_persona`] with `check_name` before this is sent); persona, rules and brain come
/// from the same draft the form edits.
#[must_use]
pub fn create_body(draft: &PersonaDraft) -> PersonalCreateRequest {
    PersonalCreateRequest {
        name: draft.name.trim().to_owned(),
        persona: draft.persona.clone(),
        rules: draft.rules.clone(),
        brain: brain(draft),
    }
}

/// The brain choices offered by the selector: the ids of the configured agents that are available, in their order.
pub fn brain_choices<'a>(agents: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<String> {
    agents.into_iter().filter(|(_, available)| *available).map(|(id, _)| id.to_owned()).collect()
}

/// The hand-off targets the dialog may offer. Only `Conversation` exists (Q2); the `Task` option is never offered.
pub const HANDOFF_OPTIONS: &[&str] = &["conversation"];

/// Why a hand-off request is refused on the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandOffError {
    /// The working directory is empty.
    EmptyCwd,
    /// The chosen target is not in [`HANDOFF_OPTIONS`].
    UnknownTarget,
}

/// Builds the hand-off request. Only the `conversation` target can be built; any other name is refused.
///
/// # Errors
///
/// Returns [`HandOffError::UnknownTarget`] for a target outside [`HANDOFF_OPTIONS`], and
/// [`HandOffError::EmptyCwd`] when no working directory is given.
pub fn handoff_request(
    target: &str,
    agent_id: &str,
    cwd: &str,
    title: &str,
) -> Result<PersonalHandOffRequest, HandOffError> {
    if !HANDOFF_OPTIONS.contains(&target) {
        return Err(HandOffError::UnknownTarget);
    }
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return Err(HandOffError::EmptyCwd);
    }
    Ok(PersonalHandOffRequest {
        agent_id: agent_id.to_owned(),
        target: HandOffTarget::Conversation { cwd: cwd.to_owned(), title: optional(title) },
    })
}

/// Cursor paging state of the timeline. Entries stay oldest first; a page only appends entries newer than the last
/// one held, so a repeated page cannot duplicate rows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimelineState {
    /// Entries loaded so far, oldest first.
    pub entries: Vec<TimelineEntryBody>,
    /// Cursor of the next page (the `seq` of the last entry of the previous page).
    pub next_cursor: Option<i64>,
    /// A page request is in flight.
    pub loading: bool,
    /// The server reported no further page.
    pub exhausted: bool,
}

impl TimelineState {
    /// The URL of the next page, or `None` when the timeline is exhausted. The loading guard is in [`Self::start`].
    #[must_use]
    pub fn next_page_url(&self, agent: &str) -> Option<String> {
        if self.exhausted {
            return None;
        }
        let mut url = format!(
            "{}?agent={}&limit={TIMELINE_PAGE}",
            dirigent_protocol::routes::PERSONAL_TIMELINE,
            encode_query(agent)
        );
        if let Some(cursor) = self.next_cursor {
            let _ = write!(url, "&cursor={cursor}");
        }
        Some(url)
    }

    /// Marks a request as started. Returns `false` when nothing should be requested.
    pub fn start(&mut self) -> bool {
        if self.loading || self.exhausted {
            return false;
        }
        self.loading = true;
        true
    }

    /// Appends one page. Entries not newer than the last held entry are dropped.
    pub fn apply_page(&mut self, page: PersonalTimelineResponse) {
        let last = self.entries.last().map_or(0, |e| e.seq);
        self.entries.extend(page.entries.into_iter().filter(|e| e.seq > last));
        self.next_cursor = page.next_cursor;
        self.exhausted = page.next_cursor.is_none();
        self.loading = false;
    }

    /// Ends a failed request without changing the entries; the user can retry.
    pub fn fail(&mut self) {
        self.loading = false;
    }

    /// Clears the state, for another agent.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Display text of a timeline entry kind. Unknown kinds show a neutral label.
#[must_use]
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "message" => "Message",
        "hand_off" => "Hand-off",
        "summary" => "Summary",
        "memory" => "Memory",
        _ => "Entry",
    }
}

/// Percent-encodes a query value: unreserved bytes pass, everything else becomes `%XX`.
#[must_use]
pub fn encode_query(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Where the push toggle stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushState {
    /// The browser has no Push API or no notifications.
    Unsupported,
    /// Permission not decided yet.
    Default,
    /// Permission granted, not subscribed yet.
    Granted,
    /// Permission refused.
    Denied,
    /// Subscribed on the server.
    Subscribed,
}

/// What a click on the toggle does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushAction {
    /// Nothing: unsupported, or denied (the toggle shows the state and does no more).
    None,
    /// Ask the browser for permission. Only after a click.
    RequestPermission,
    /// Subscribe through the service worker and register with the server.
    Subscribe,
    /// Remove the subscription on the server.
    Unsubscribe,
}

/// The action of a toggle click in `state`.
#[must_use]
pub fn toggle_action(state: PushState) -> PushAction {
    match state {
        PushState::Unsupported | PushState::Denied => PushAction::None,
        PushState::Default => PushAction::RequestPermission,
        PushState::Granted => PushAction::Subscribe,
        PushState::Subscribed => PushAction::Unsubscribe,
    }
}

/// The browser's answer to a permission request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAnswer {
    /// The user allowed notifications.
    Granted,
    /// The user refused.
    Denied,
    /// The prompt was dismissed; the state stays undecided.
    Dismissed,
}

/// The state after a permission answer.
#[must_use]
pub fn after_permission(answer: PermissionAnswer) -> PushState {
    match answer {
        PermissionAnswer::Granted => PushState::Granted,
        PermissionAnswer::Denied => PushState::Denied,
        PermissionAnswer::Dismissed => PushState::Default,
    }
}

/// The state after a subscribe attempt: subscribed on success; on failure the permission stays granted.
#[must_use]
pub fn after_subscribe(ok: bool) -> PushState {
    if ok { PushState::Subscribed } else { PushState::Granted }
}

/// Longest push endpoint accepted on the client, in bytes.
pub const ENDPOINT_MAX_BYTES: usize = 2_048;
/// Bounds of the browser's P-256 public key (base64url), in characters.
pub const P256DH_CHARS: (usize, usize) = (16, 128);
/// Bounds of the browser's auth secret (base64url), in characters.
pub const AUTH_CHARS: (usize, usize) = (8, 64);

/// Why a browser subscription is refused before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubscriptionError {
    /// The endpoint is empty, too long, has whitespace, or is not `https://`.
    Endpoint,
    /// The public key length or alphabet is wrong.
    P256dh,
    /// The auth secret length or alphabet is wrong.
    Auth,
}

/// True when `value` is base64url text (no padding) with a length in the inclusive bounds.
fn base64url_within(value: &str, (min, max): (usize, usize)) -> bool {
    (min..=max).contains(&value.len())
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Validates what the browser returned before it is sent: an `https://` endpoint only, base64url keys with bounded
/// lengths. The server checks again; this keeps junk off the wire.
///
/// # Errors
///
/// Returns the first [`SubscriptionError`] that the values break.
pub fn validate_subscription(
    endpoint: &str,
    p256dh: &str,
    auth: &str,
) -> Result<PushSubscribeRequest, SubscriptionError> {
    let endpoint_ok = endpoint.len() <= ENDPOINT_MAX_BYTES
        && endpoint.starts_with("https://")
        && endpoint.len() > "https://".len()
        && !endpoint.chars().any(char::is_whitespace);
    if !endpoint_ok {
        return Err(SubscriptionError::Endpoint);
    }
    if !base64url_within(p256dh, P256DH_CHARS) {
        return Err(SubscriptionError::P256dh);
    }
    if !base64url_within(auth, AUTH_CHARS) {
        return Err(SubscriptionError::Auth);
    }
    Ok(PushSubscribeRequest {
        endpoint: endpoint.to_owned(),
        p256dh: p256dh.to_owned(),
        auth: auth.to_owned(),
    })
}

/// Decodes base64url (no padding) into bytes. Used for the VAPID public key. `None` on any bad character.
#[must_use]
pub fn decode_base64url(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4 + 1);
    let mut buffer: u32 = 0;
    let mut bits = 0_u8;
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xFF).ok()?);
        }
    }
    Some(out)
}
