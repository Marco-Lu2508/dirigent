//! The context-usage meter and the compact button in the composer footer. Drawn by CV-21.
//!
//! The view models are pure functions so they are tested natively. The components read the open session from
//! [`Ctx`] and send `COMPACT_SESSION` through the shared POST helper.

use dirigent_protocol::api::CompactRequest;
use dirigent_protocol::routes;
use dirigent_types::{
    AgentCommandInfo, ContextUsage, SessionId, SessionState, UsageCost, compaction_command,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::api::post_empty;
use crate::app::Ctx;
use crate::state::AppState;

/// Meter text when the agent reports no usage.
pub const NOT_REPORTED: &str = "Context usage: not reported by this agent";
/// Button reason when the agent has no compaction command.
pub const NO_COMPACTION_COMMAND: &str = "This agent has no compaction command.";
/// Button reason while the session is not idle.
pub const WAIT_FOR_TURN: &str = "Wait for the current turn to finish.";

/// Colour level of the meter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeterLevel {
    /// Below 70 %.
    Normal,
    /// From 70 % to 89 %.
    Warn,
    /// From 90 % up to and including 100 %.
    High,
    /// The agent reported no usage.
    Unknown,
}

impl MeterLevel {
    /// CSS class suffix for the level.
    #[must_use]
    pub fn class(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Warn => "warn",
            Self::High => "high",
            Self::Unknown => "unknown",
        }
    }
}

/// What the meter shows for one session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeterView {
    /// Whole percent in use, clamped to 100; `None` when not reported.
    pub percent: Option<u8>,
    /// Colour level.
    pub level: MeterLevel,
    /// Short text for the meter, for example `Context 45 %`.
    pub label: String,
    /// Tooltip text: token counts and cost when reported.
    pub detail: String,
}

/// Builds the meter view. No usage, or a window size of 0, counts as not reported.
#[must_use]
pub fn meter_view(usage: Option<&ContextUsage>) -> MeterView {
    let Some(usage) = usage.filter(|usage| usage.size > 0) else {
        return MeterView {
            percent: None,
            level: MeterLevel::Unknown,
            label: NOT_REPORTED.to_owned(),
            detail: NOT_REPORTED.to_owned(),
        };
    };
    let percent = percent_of(usage.used, usage.size);
    let mut detail = format!("{} of {} tokens", format_tokens(usage.used), format_tokens(usage.size));
    if let Some(cost) = &usage.cost {
        detail.push_str(" · ");
        detail.push_str(&format_cost(cost));
    }
    MeterView {
        percent: Some(percent),
        level: level_for(percent),
        label: format!("Context {percent} %"),
        detail,
    }
}

/// The value a `meter` element exposes to assistive technology: the whole percent in use, or nothing when not
/// reported.
#[must_use]
pub fn aria_value(view: &MeterView) -> Option<String> {
    view.percent.map(|percent| percent.to_string())
}

/// `used / size` as a whole percent, rounded half up and clamped to 100. A size of 0 counts as 1.
#[must_use]
pub fn percent_of(used: u64, size: u64) -> u8 {
    let size = u128::from(size.max(1));
    let rounded = (u128::from(used) * 100 + size / 2) / size;
    u8::try_from(rounded.min(100)).unwrap_or(100)
}

/// Colour level for a percent: `Warn` from 70, `High` from 90.
#[must_use]
pub fn level_for(percent: u8) -> MeterLevel {
    if percent >= 90 {
        MeterLevel::High
    } else if percent >= 70 {
        MeterLevel::Warn
    } else {
        MeterLevel::Normal
    }
}

/// Token count for people: `999`, `1.2k`, `12k`, `1.2M`, `12M`.
#[must_use]
pub fn format_tokens(count: u64) -> String {
    if count < 1_000 {
        count.to_string()
    } else if count < 10_000 {
        let tenths = (count + 50) / 100;
        format!("{}.{}k", tenths / 10, tenths % 10)
    } else if count < 1_000_000 {
        format!("{}k", (count + 500) / 1_000)
    } else if count < 10_000_000 {
        let tenths = (count + 50_000) / 100_000;
        format!("{}.{}M", tenths / 10, tenths % 10)
    } else {
        format!("{}M", (count + 500_000) / 1_000_000)
    }
}

/// Cost as `$0.42` for USD and `0.42 credits` for any other currency. Amounts are in millionths, shown to cents.
#[must_use]
pub fn format_cost(cost: &UsageCost) -> String {
    let cents = (u128::from(cost.amount_micros.unsigned_abs()) + 5_000) / 10_000;
    let sign = if cost.amount_micros < 0 { "-" } else { "" };
    let amount = format!("{sign}{}.{:02}", cents / 100, cents % 100);
    if cost.currency.eq_ignore_ascii_case("USD") { format!("${amount}") } else { format!("{amount} credits") }
}

/// Whether the compact button is enabled, and why not when it is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactButtonState {
    /// True when a click sends `COMPACT_SESSION`.
    pub enabled: bool,
    /// Why the button is disabled; `None` when enabled.
    pub reason: Option<&'static str>,
}

/// Enabled when the agent advertises a compaction command and the session is idle.
#[must_use]
pub fn compact_button_state(
    commands: &[AgentCommandInfo],
    state: Option<&SessionState>,
) -> CompactButtonState {
    if compaction_command(commands).is_none() {
        return CompactButtonState { enabled: false, reason: Some(NO_COMPACTION_COMMAND) };
    }
    match state {
        Some(SessionState::Idle) => CompactButtonState { enabled: true, reason: None },
        _ => CompactButtonState { enabled: false, reason: Some(WAIT_FOR_TURN) },
    }
}

/// The open session's id, state and commands, if a session is open and known.
fn open_snapshot(state: &AppState) -> Option<(SessionId, SessionState, Vec<AgentCommandInfo>)> {
    let id = state.open.as_ref()?;
    let info = state.sessions.iter().find(|info| &info.id == id)?;
    let commands = state.details.get(id).map_or_else(Vec::new, |detail| detail.commands.clone());
    Some((id.clone(), info.state.clone(), commands))
}

/// Context usage meter: a `meter` element whose value is the percent in use, with a tooltip.
#[component]
pub fn ContextMeter(ctx: Ctx) -> impl IntoView {
    let view = move || {
        let usage = ctx.state.with(|s| {
            s.open.as_ref().and_then(|id| s.details.get(id)).and_then(|detail| detail.usage.clone())
        });
        meter_view(usage.as_ref())
    };
    move || {
        let view = view();
        let class = format!("context-meter context-meter-{}", view.level.class());
        let value = aria_value(&view);
        let style = format!("--percent: {}", view.percent.unwrap_or(0));
        let text = view.label.clone();
        view! {
            <div class=class role="meter" aria-label="Context usage" aria-valuemin="0" aria-valuemax="100"
                aria-valuenow=value aria-valuetext=text.clone() title=view.detail style=style>
                <span class="context-meter-text">{text.clone()}</span>
            </div>
        }
    }
}

/// Button that asks the agent to compact its context. The reason is shown beside it when it is disabled.
#[component]
pub fn CompactButton(ctx: Ctx) -> impl IntoView {
    let button = move || {
        let snapshot = ctx.state.with(open_snapshot);
        match snapshot {
            Some((_, state, commands)) => compact_button_state(&commands, Some(&state)),
            None => compact_button_state(&[], None),
        }
    };
    let on_click = move |_| {
        if let Some((id, state, commands)) = ctx.state.with_untracked(open_snapshot)
            && compact_button_state(&commands, Some(&state)).enabled
        {
            request_compact(ctx, id);
        }
    };
    view! {
        <div class="compact-button">
            <button type="button" class="btn compact" disabled=move || !button().enabled
                aria-describedby="compact-reason" on:click=on_click>
                "Compact"
            </button>
            <p id="compact-reason" class="compact-reason muted">{move || button().reason.unwrap_or("")}</p>
        </div>
    }
}

/// Sends `COMPACT_SESSION` for `session_id`. A failure goes to the banner.
fn request_compact(ctx: Ctx, session_id: SessionId) {
    spawn_local(async move {
        let token = ctx.csrf.get_untracked();
        let body = CompactRequest { session_id, instructions: None };
        if let Err(err) = post_empty(routes::COMPACT_SESSION, Some(token.as_str()), &body).await {
            ctx.error.set(Some(err.message));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(used: u64, size: u64) -> ContextUsage {
        ContextUsage { used, size, cost: None, last_turn: None }
    }

    fn command(name: &str) -> AgentCommandInfo {
        AgentCommandInfo { name: name.into(), description: String::new(), input_hint: None }
    }

    #[test]
    fn meter_percent_and_level_table() {
        let cases = [
            (0, 100, 0, MeterLevel::Normal),
            (69, 100, 69, MeterLevel::Normal),
            (70, 100, 70, MeterLevel::Warn),
            (89, 100, 89, MeterLevel::Warn),
            (90, 100, 90, MeterLevel::High),
            (100, 100, 100, MeterLevel::High),
            (250, 100, 100, MeterLevel::High),
        ];
        for (used, size, percent, level) in cases {
            let view = meter_view(Some(&usage(used, size)));
            assert_eq!(view.percent, Some(percent), "used {used} of {size}");
            assert_eq!(view.level, level, "used {used} of {size}");
            assert_eq!(view.label, format!("Context {percent} %"));
        }
    }

    #[test]
    fn meter_aria_value_is_the_percent_in_use() {
        assert_eq!(aria_value(&meter_view(Some(&usage(70, 100)))), Some("70".to_owned()));
        assert_eq!(aria_value(&meter_view(Some(&usage(250, 100)))), Some("100".to_owned()));
        assert_eq!(aria_value(&meter_view(None)), None);
    }

    #[test]
    fn meter_rounds_half_up() {
        assert_eq!(percent_of(1, 200), 1);
        assert_eq!(percent_of(1, 3), 33);
        assert_eq!(percent_of(2, 3), 67);
    }

    #[test]
    fn meter_not_reported_when_missing_or_size_zero() {
        for view in [meter_view(None), meter_view(Some(&usage(5, 0)))] {
            assert_eq!(view.percent, None);
            assert_eq!(view.level, MeterLevel::Unknown);
            assert_eq!(view.label, NOT_REPORTED);
        }
    }

    #[test]
    fn meter_detail_shows_cost_in_usd_and_credits() {
        let usd = ContextUsage {
            cost: Some(UsageCost { amount_micros: 420_000, currency: "USD".into() }),
            ..usage(1_200, 200_000)
        };
        assert_eq!(meter_view(Some(&usd)).detail, "1.2k of 200k tokens · $0.42");
        let credits = ContextUsage {
            cost: Some(UsageCost { amount_micros: 420_000, currency: "CRD".into() }),
            ..usage(0, 1)
        };
        assert!(meter_view(Some(&credits)).detail.ends_with("0.42 credits"));
    }

    #[test]
    fn format_tokens_table() {
        let cases = [
            (0, "0"),
            (999, "999"),
            (1_000, "1.0k"),
            (1_249, "1.2k"),
            (12_345, "12k"),
            (1_200_000, "1.2M"),
            (12_000_000, "12M"),
        ];
        for (count, text) in cases {
            assert_eq!(format_tokens(count), text, "count {count}");
        }
    }

    #[test]
    fn compact_button_state_table() {
        type Case<'a> = (&'a [AgentCommandInfo], Option<&'a SessionState>, bool, Option<&'static str>);
        let with = [command("review"), command("compact")];
        let without = [command("review")];
        let cases: [Case; 6] = [
            (&with, Some(&SessionState::Idle), true, None),
            (&with, Some(&SessionState::Running), false, Some(WAIT_FOR_TURN)),
            (&with, None, false, Some(WAIT_FOR_TURN)),
            (&without, Some(&SessionState::Idle), false, Some(NO_COMPACTION_COMMAND)),
            (&without, Some(&SessionState::Running), false, Some(NO_COMPACTION_COMMAND)),
            (&[], None, false, Some(NO_COMPACTION_COMMAND)),
        ];
        for (commands, state, enabled, reason) in cases {
            let view = compact_button_state(commands, state);
            assert_eq!(view.enabled, enabled);
            assert_eq!(view.reason, reason);
        }
    }

    #[test]
    fn slash_compaction_command_is_recognised() {
        assert!(compact_button_state(&[command("/Compact")], Some(&SessionState::Idle)).enabled);
    }
}
