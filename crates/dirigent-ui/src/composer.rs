//! Composer: the prompt textarea, the queue above it, and a footer with send, queue, steer and stop.
//!
//! The decisions are pure and tested natively: [`decide_action`] maps a key press to an action, [`hint`] and
//! [`steer_disabled_reason`] give the footer text.

use dirigent_types::{Chord, ProjectId, SessionId, SessionState, ShortcutError, ShortcutSettings};
use leptos::ev::SubmitEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::act_queue::{self, SendKind};
use crate::app::Ctx;
use crate::attach::{AttachButton, AttachmentTray};
use crate::browser::chips::AnnotationChips;
use crate::composer_input::{ComposerInput, KeyInfo, chord_matches, is_mac};
use crate::context::{CompactButton, ContextMeter};
use crate::controls::ControlsBar;
use crate::git::WorktreeSwitcher;
use crate::queue_view::QueueView;
use crate::wb_icons as ico;
use crate::wb_state::{WorkbenchState, resolved_draft_agent};

/// What a key press or button asks the composer to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComposerAction {
    /// Send the draft to an idle session.
    Send,
    /// Add the draft to the queue behind the running turn.
    Queue,
    /// Deliver the draft into the running turn.
    Steer,
    /// Insert a line break (the browser default is kept).
    Newline,
    /// Stop the running turn.
    Cancel,
    /// Nothing.
    None,
}

impl ComposerAction {
    /// True when the key press must not reach the textarea (so Enter does not also insert a newline).
    #[must_use]
    pub fn consumes_key(self) -> bool {
        !matches!(self, Self::Newline | Self::None)
    }
}

/// The composer chords, parsed. `send` and `queue` may be equal: one applies while idle, the other while busy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    /// Send while idle.
    pub send: Chord,
    /// Line break.
    pub newline: Chord,
    /// Queue while busy.
    pub queue: Chord,
    /// Steer while busy.
    pub steer: Chord,
    /// Cancel while busy.
    pub cancel: Chord,
}

impl Keymap {
    /// Parses the settings' chords.
    ///
    /// # Errors
    ///
    /// Returns the first [`ShortcutError`] for a chord that does not parse.
    pub fn from_settings(shortcuts: &ShortcutSettings) -> Result<Self, ShortcutError> {
        Ok(Self {
            send: Chord::parse(&shortcuts.send)?,
            newline: Chord::parse(&shortcuts.newline)?,
            queue: Chord::parse(&shortcuts.queue)?,
            steer: Chord::parse(&shortcuts.steer)?,
            cancel: Chord::parse(&shortcuts.cancel)?,
        })
    }

    /// The default chords, built without parsing so the fallback cannot fail.
    #[must_use]
    pub fn builtin() -> Self {
        let enter = Chord { key: "Enter".to_owned(), ..Chord::default() };
        Self {
            send: enter.clone(),
            newline: Chord { shift: true, ..enter.clone() },
            queue: enter,
            steer: Chord { modkey: true, ..Chord { key: "Enter".to_owned(), ..Chord::default() } },
            cancel: Chord { key: "Escape".to_owned(), ..Chord::default() },
        }
    }
}

/// Everything the key decision depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub struct ComposerCtx {
    /// The parsed chords.
    pub keys: Keymap,
    /// The session is working on a turn.
    pub busy: bool,
    /// The agent accepts messages into a running turn (`capabilities.steer`).
    pub steer_supported: bool,
    /// The draft has text or attachments.
    pub has_content: bool,
    /// The platform is macOS (`Mod` is Meta there).
    pub mac: bool,
}

/// Decides what a key press means. IME composition never triggers an action.
#[must_use]
pub fn decide_action(ctx: &ComposerCtx, key: &KeyInfo) -> ComposerAction {
    if key.composing {
        return ComposerAction::None;
    }
    let hit = |chord: &Chord| chord_matches(chord, key, ctx.mac);
    if ctx.busy {
        if hit(&ctx.keys.steer) {
            return if ctx.steer_supported && ctx.has_content {
                ComposerAction::Steer
            } else {
                ComposerAction::None
            };
        }
        if hit(&ctx.keys.queue) {
            return if ctx.has_content { ComposerAction::Queue } else { ComposerAction::None };
        }
        if hit(&ctx.keys.cancel) {
            return ComposerAction::Cancel;
        }
    } else if hit(&ctx.keys.send) {
        return if ctx.has_content { ComposerAction::Send } else { ComposerAction::None };
    }
    if hit(&ctx.keys.newline) { ComposerAction::Newline } else { ComposerAction::None }
}

/// True when a send-type chord was pressed, even with nothing to send: the browser must not add a newline then.
#[must_use]
pub fn swallows_key(ctx: &ComposerCtx, key: &KeyInfo, action: ComposerAction) -> bool {
    if key.composing {
        return false;
    }
    match action {
        ComposerAction::Newline => false,
        ComposerAction::None => {
            let hit = |chord: &Chord| chord_matches(chord, key, ctx.mac);
            hit(&ctx.keys.send) || hit(&ctx.keys.queue) || hit(&ctx.keys.steer)
        }
        _ => true,
    }
}

/// Footer hint for the session state; `None` means no session is open.
#[must_use]
pub fn hint(state: Option<&SessionState>) -> &'static str {
    match state {
        None => "Open a session to write a message.",
        Some(SessionState::Closed | SessionState::Failed { .. }) => "Sending resumes this session.",
        Some(state) if state.is_busy() => {
            "The agent is working. Queue your message, or steer the running turn."
        }
        Some(_) => "Enter sends. Shift+Enter adds a line.",
    }
}

/// Why steering is disabled, or `None` when it is available.
#[must_use]
pub fn steer_disabled_reason(steer_supported: bool) -> Option<&'static str> {
    if steer_supported {
        None
    } else {
        Some("This agent cannot take messages while it works. Your message is queued instead.")
    }
}

/// True when the draft has text (after trimming) or at least one attachment.
#[must_use]
pub fn has_content(text: &str, attachments: usize) -> bool {
    !text.trim().is_empty() || attachments > 0
}

/// The candidates of the `@session` picker for the current draft: a trailing `@<id prefix>` token (at least
/// 8 id characters) asks the server for candidates (`GET sessions/mention-candidates`). Whether the send
/// path stores the mention link is the server's side (not wired there yet).
fn mention_candidates_for(ctx: Ctx, text: RwSignal<String>) -> RwSignal<Vec<SessionId>> {
    let candidates = RwSignal::new(Vec::<SessionId>::new());
    Effect::new(move |_| {
        let draft = text.get();
        let Some((_, prefix)) = crate::session_extras_logic::mention_token(&draft) else {
            candidates.set(Vec::new());
            return;
        };
        let Some(from) = ctx.state.with_untracked(|s| s.open.clone()) else { return };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            let path = crate::session_extras_logic::mention_candidates_path(&prefix, &from);
            if let Ok(found) =
                crate::api::get::<dirigent_protocol::api::MentionCandidates>(&path, Some(csrf.as_str())).await
                && crate::session_extras_logic::mention_token(&text.get_untracked())
                    .is_some_and(|(_, p)| p == prefix)
            {
                candidates.set(found.candidates);
            }
        });
    });
    candidates
}

/// Mirrors the composer's text and tray signals into the per-session draft store (audit 05 F06). On a
/// session switch the current view is saved under the previous session (or the welcome draft) and the new
/// session's own draft is restored — a text typed for one session can never be sent to another. Uploads
/// that finish later land in the draft of the session they were picked in (see `attach::add_candidates`),
/// never in whichever session is open by then.
fn sync_session_draft(
    ctx: Ctx,
    text: RwSignal<String>,
    attachments: RwSignal<Vec<crate::act_attach::Entry>>,
) {
    let last_open = StoredValue::new(None::<Option<SessionId>>);
    Effect::new(move |_| {
        let open = ctx.state.with(|s| s.open.clone());
        if last_open.get_value() != Some(open.clone()) {
            let previous = last_open.get_value().flatten();
            let current = open.clone();
            let tray_now = attachments.get_untracked();
            let text_now = text.get_untracked();
            ctx.state.update(|s| {
                let draft = s.drafts.draft_mut(previous.as_ref());
                draft.text = text_now;
                draft.tray = tray_now;
            });
            let restored = ctx.state.with(|s| s.drafts.draft(current.as_ref()).clone());
            text.set(restored.text);
            attachments.set(restored.tray);
            last_open.set_value(Some(open));
        }
    });
}

/// Prompt input at the bottom of the main pane: queue, attachments, input, and a footer with the controls.
#[component]
pub fn Composer(ctx: Ctx) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    // The attachment tray's rows (upload progress); the uploaded ones also sit in the session's draft.
    let attachments = RwSignal::new(Vec::<crate::act_attach::Entry>::new());

    let wb = use_context::<RwSignal<WorkbenchState>>();
    let session = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            s.sessions.iter().find(|info| &info.id == id).map(|info| info.state.clone())
        })
    };
    let busy = move || session().is_some_and(|state| state.is_busy());
    let has_draft_agent =
        move || wb.is_some_and(|w| w.with(|st| ctx.state.with(|s| resolved_draft_agent(st, s).is_some())));
    let can_send_idle = move || {
        session().map_or_else(has_draft_agent, |st| {
            matches!(st, SessionState::Idle | SessionState::Closed | SessionState::Failed { .. })
        })
    };
    let steer_supported = move || {
        ctx.state
            .with(|s| s.open.as_ref().and_then(|id| s.details.get(id)).is_some_and(|d| d.capabilities.steer))
    };
    let attachment_ids = move || ctx.state.with_untracked(|s| s.drafts.attachment_ids(s.open.as_ref()));

    // Per-session drafts (F06): the text and tray signals mirror the draft of the open session.
    sync_session_draft(ctx, text, attachments);

    // Prefill fills the draft once, when the server asks for it (for example after a fork) — and only into
    // an empty draft, so it can never overwrite text the user already typed for this session.
    Effect::new(move |_| {
        let prefill = ctx.state.with(|s| s.prefill.clone());
        if let Some(prefill) = prefill {
            ctx.state.update(|s| s.prefill = None);
            if text.get_untracked().trim().is_empty() {
                text.set(prefill);
            }
        }
    });

    let current_ctx = move || ComposerCtx {
        keys: ctx
            .state
            .with(|s| Keymap::from_settings(&s.settings.shortcuts))
            .unwrap_or_else(|_| Keymap::builtin()),
        busy: busy(),
        steer_supported: steer_supported(),
        has_content: has_content(&text.get_untracked(), attachment_ids().len()),
        mac: is_mac(),
    };

    // Runs an action. The draft is cleared only after the server accepts it — and only the draft of the
    // session it was sent from (captured now), never the draft of a session opened in the meantime.
    let run = move |action: ComposerAction| {
        let body = text.get_untracked().trim().to_owned();
        let sent = body.clone();
        let sent_session = ctx.state.with_untracked(|s| s.open.clone());
        let ids = ctx.state.with_untracked(|s| s.drafts.attachment_ids(sent_session.as_ref()));
        let done = Callback::new(move |result: Result<(), String>| match result {
            Ok(()) => {
                ctx.state.update(|s| s.drafts.clear(sent_session.as_ref()));
                if ctx.state.with_untracked(|s| s.open.clone()) == sent_session {
                    text.update(|draft| {
                        if draft.trim() == sent {
                            draft.clear();
                        }
                    });
                    attachments.set(Vec::new());
                }
                error.set(None);
            }
            Err(message) => error.set(Some(message)),
        });
        match action {
            ComposerAction::Send => {
                if session().is_some() {
                    act_queue::send(ctx, SendKind::Prompt, body, ids, done);
                } else if let Some(wb_sig) = wb
                    && let Some(agent) =
                        wb_sig.with_untracked(|w| ctx.state.with_untracked(|s| resolved_draft_agent(w, s)))
                {
                    let project = wb_sig.with_untracked(|w| w.draft_project.clone());
                    act_queue::send_draft(ctx, agent.id, project, body, ids, done);
                } else {
                    error.set(Some("No available agent selected.".to_owned()));
                }
            }
            ComposerAction::Queue => act_queue::send(ctx, SendKind::Queue, body, ids, done),
            ComposerAction::Steer => act_queue::send(ctx, SendKind::Steer, body, ids, done),
            ComposerAction::Cancel => crate::actions::cancel_turn(ctx),
            ComposerAction::Newline | ComposerAction::None => {}
        }
    };

    let on_key = Callback::new(move |key: KeyInfo| {
        let ctx_now = current_ctx();
        let action = decide_action(&ctx_now, &key);
        if action.consumes_key() {
            run(action);
        }
        swallows_key(&ctx_now, &key, action)
    });

    let on_submit = move |ev: SubmitEvent| {
        ev.prevent_default();
        let ctx_now = current_ctx();
        if can_send_idle() && ctx_now.has_content {
            run(ComposerAction::Send);
        }
    };
    let on_paste = crate::attach::paste_handler(ctx, attachments);

    // `@session` picker candidates for a trailing `@<id prefix>` token (see `mention_candidates_for`).
    let mention_candidates = mention_candidates_for(ctx, text);

    view! {
        <div class="wb-composer-shell">
            <form class="composer" on:submit=on_submit on:paste=on_paste>
                <AnnotationChips ctx=ctx />
                <QueueView ctx=ctx />
                <AttachmentTray ctx=ctx entries=attachments />
                <Show when=move || !mention_candidates.get().is_empty()>
                    <div class="mention-picker" role="group" aria-label="Mention a session">
                        {move || mention_candidates.get().into_iter().map(|id| {
                            let pick = id.clone();
                            view! {
                                <button
                                    type="button"
                                    class="mention-chip"
                                    on:click=move |_| {
                                        let draft = text.get_untracked();
                                        if let Some((start, _)) = crate::session_extras_logic::mention_token(&draft) {
                                            text.set(crate::session_extras_logic::insert_mention(&draft, start, &pick));
                                        }
                                    }
                                >{format!("@{}", id.as_str())}</button>
                            }
                        }).collect_view()}
                    </div>
                </Show>
                <ComposerInput text=text on_key=on_key />
                <p id="composer-hint" class="composer-hint sr-only">
                    {move || match session() {
                        None => "Enter sends with the selected agent. Shift+Enter adds a line.",
                        Some(_) => hint(session().as_ref()),
                    }}
                </p>
                <Show when=move || error.get().is_some()>
                    <p class="composer-error" role="alert">{move || error.get().unwrap_or_default()}</p>
                </Show>
                <ComposerFooter
                    ctx=ctx
                    attachments=attachments
                    text=text
                    run=Callback::new(run)
                />
            </form>
            <ComposerBelow ctx=ctx wb=wb />
        </div>
    }
}

#[component]
fn ComposerBelow(ctx: Ctx, wb: Option<RwSignal<WorkbenchState>>) -> impl IntoView {
    let session_open = move || ctx.state.with(|s| s.open.is_some());
    let projects = move || ctx.state.with(|s| s.projects.clone());
    view! {
        <div class="wb-composer-below">
            <div class="wb-composer-below-left">
                <Show when=move || !session_open()>
                    <div class="wb-project-pill">
                        {ico::icon(ico::FOLDER, 13)}
                        <label class="sr-only" for="wb-draft-project-select">"Project workspace"</label>
                        <select
                            id="wb-draft-project-select"
                            class="wb-draft-project"
                            aria-label="Project workspace"
                            prop:value=move || {
                                wb.and_then(|w| w.with(|st| st.draft_project.as_ref().map(ToString::to_string)))
                                    .unwrap_or_default()
                            }
                            on:change=move |ev| {
                                let val = event_target_value(&ev);
                                if let Some(w) = wb {
                                    w.update(|st| st.draft_project = (!val.is_empty()).then(|| ProjectId::new(val)));
                                }
                            }
                        >
                            <option value="">"Chat mode (no project)"</option>
                            <For
                                each=projects
                                key=|p| p.id.clone()
                                children=move |p| {
                                    let val = p.id.to_string();
                                    view! { <option value=val>{p.name.clone()}</option> }
                                }
                            />
                        </select>
                    </div>
                </Show>
                <WorktreeSwitcher ctx=ctx />
            </div>
            <div class="wb-composer-below-right">
                <ContextMeter ctx=ctx />
            </div>
        </div>
    }
}

#[component]
fn ComposerFooter(
    ctx: Ctx,
    attachments: RwSignal<Vec<crate::act_attach::Entry>>,
    text: RwSignal<String>,
    run: Callback<ComposerAction>,
) -> impl IntoView {
    let session = move || {
        ctx.state.with(|s| {
            let id = s.open.as_ref()?;
            s.sessions.iter().find(|info| &info.id == id).map(|info| info.state.clone())
        })
    };
    let busy = move || session().is_some_and(|state| state.is_busy());
    let steer_supported = move || {
        ctx.state
            .with(|s| s.open.as_ref().and_then(|id| s.details.get(id)).is_some_and(|d| d.capabilities.steer))
    };
    let attachment_ids = move || ctx.state.with(|s| s.drafts.attachment_ids(s.open.as_ref()));
    let paused = move || {
        ctx.state.with(|s| s.open.as_ref().and_then(|id| s.details.get(id)).is_some_and(|d| d.queue.paused))
    };

    view! {
        <div class="composer-footer">
            <div class="wb-composer-tools">
                <AttachButton ctx=ctx entries=attachments />
                <crate::voice::button::DictationButton ctx=ctx />
                <ControlsBar ctx=ctx />
                <CompactButton ctx=ctx />
            </div>
            <div class="composer-actions">
                <Show when=busy>
                    <button type="button" class="btn" on:click=move |_| run.run(ComposerAction::Queue)>
                        "Queue"
                    </button>
                    <button
                        type="button"
                        class="btn"
                        disabled=move || !steer_supported()
                        aria-describedby="steer-reason"
                        on:click=move |_| run.run(ComposerAction::Steer)
                    >
                        "Steer"
                    </button>
                    <p id="steer-reason" class="composer-hint sr-only">
                        {move || steer_disabled_reason(steer_supported()).unwrap_or("")}
                    </p>
                    <button type="button" class="btn btn-reject" on:click=move |_| run.run(ComposerAction::Cancel)>
                        "Stop"
                    </button>
                </Show>
                <Show when=move || !busy()>
                    <button
                        type="submit"
                        class="wb-send-circle"
                        title="Send message (Enter)"
                        aria-label="Send message"
                        disabled=move || !has_content(&text.get(), attachment_ids().len())
                    >
                        {ico::icon(ico::SEND, 15)}
                    </button>
                </Show>
                <Show when=paused>
                    <span class="composer-hint">"Queue paused"</span>
                </Show>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> KeyInfo {
        KeyInfo { key: name.into(), ctrl: false, alt: false, shift: false, meta: false, composing: false }
    }

    fn ctx(busy: bool, steer_supported: bool, has_content: bool) -> ComposerCtx {
        ComposerCtx { keys: Keymap::builtin(), busy, steer_supported, has_content, mac: false }
    }

    #[test]
    fn decision_table() {
        let enter = key("Enter");
        let shift_enter = KeyInfo { shift: true, ..key("Enter") };
        let mod_enter = KeyInfo { ctrl: true, ..key("Enter") };
        let escape = key("Escape");
        let idle = ctx(false, true, true);
        let busy = ctx(true, true, true);
        let busy_no_steer = ctx(true, false, true);
        let busy_empty = ctx(true, true, false);
        let idle_empty = ctx(false, true, false);

        // Idle: Enter sends; Shift+Enter is a newline; Escape does nothing.
        assert_eq!(decide_action(&idle, &enter), ComposerAction::Send);
        assert_eq!(decide_action(&idle, &shift_enter), ComposerAction::Newline);
        assert_eq!(decide_action(&idle, &escape), ComposerAction::None);
        // Busy: Enter queues; Mod+Enter steers when supported and does nothing otherwise; Escape cancels.
        assert_eq!(decide_action(&busy, &enter), ComposerAction::Queue);
        assert_eq!(decide_action(&busy, &mod_enter), ComposerAction::Steer);
        assert_eq!(decide_action(&busy_no_steer, &mod_enter), ComposerAction::None);
        assert_eq!(decide_action(&busy, &escape), ComposerAction::Cancel);
        assert_eq!(decide_action(&idle, &mod_enter), ComposerAction::None);
        // Empty input sends or queues nothing.
        assert_eq!(decide_action(&idle_empty, &enter), ComposerAction::None);
        assert_eq!(decide_action(&busy_empty, &enter), ComposerAction::None);
        // Composing: Enter does nothing, and the IME keeps the key.
        let composing = KeyInfo { composing: true, ..key("Enter") };
        assert_eq!(decide_action(&idle, &composing), ComposerAction::None);
        assert!(!swallows_key(&idle, &composing, ComposerAction::None));
    }

    #[test]
    fn swapped_chords_follow_the_settings() {
        // Send on Mod+Enter, queue on Enter: busy Enter queues, idle Mod+Enter sends.
        let mut swapped = ctx(true, true, true);
        swapped.keys.send = Chord { modkey: true, ..Chord { key: "Enter".into(), ..Chord::default() } };
        swapped.keys.queue = Chord { key: "Enter".into(), ..Chord::default() };
        swapped.keys.steer = Chord { key: "Enter".into(), ctrl: true, ..Chord::default() };
        assert_eq!(decide_action(&swapped, &key("Enter")), ComposerAction::Queue);
        let mut idle = swapped.clone();
        idle.busy = false;
        assert_eq!(decide_action(&idle, &KeyInfo { ctrl: true, ..key("Enter") }), ComposerAction::Send);
    }

    #[test]
    fn paused_queue_with_idle_enter_sends_directly() {
        // The paused flag is not part of the decision: an idle session sends at once.
        assert_eq!(decide_action(&ctx(false, true, true), &key("Enter")), ComposerAction::Send);
    }

    #[test]
    fn enter_with_nothing_to_send_is_swallowed_but_shift_enter_is_not() {
        let idle_empty = ctx(false, true, false);
        let enter = decide_action(&idle_empty, &key("Enter"));
        assert!(swallows_key(&idle_empty, &key("Enter"), enter));
        let shift_enter = KeyInfo { shift: true, ..key("Enter") };
        let newline = decide_action(&idle_empty, &shift_enter);
        assert!(!swallows_key(&idle_empty, &shift_enter, newline));
    }

    #[test]
    fn hint_and_disabled_reason_table() {
        assert_eq!(hint(None), "Open a session to write a message.");
        assert_eq!(hint(Some(&SessionState::Closed)), "Sending resumes this session.");
        assert_eq!(hint(Some(&SessionState::Failed { reason: "x".into() })), "Sending resumes this session.");
        assert!(hint(Some(&SessionState::Running)).starts_with("The agent is working"));
        assert_eq!(hint(Some(&SessionState::Idle)), "Enter sends. Shift+Enter adds a line.");
        assert_eq!(
            steer_disabled_reason(false),
            Some("This agent cannot take messages while it works. Your message is queued instead.")
        );
        assert_eq!(steer_disabled_reason(true), None);
        assert!(has_content("  ", 1));
        assert!(!has_content(" \n ", 0));
    }

    #[test]
    fn keymap_from_settings_reports_bad_chords() {
        let mut shortcuts = ShortcutSettings::default();
        assert!(Keymap::from_settings(&shortcuts).is_ok());
        shortcuts.steer = "Mod+Mod+Enter".into();
        assert!(Keymap::from_settings(&shortcuts).is_err());
    }
}
