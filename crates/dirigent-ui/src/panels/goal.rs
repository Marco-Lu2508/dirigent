//! The goal panel: objective, status and token budget, with pause, resume, clear and a form to set a new goal.

use dirigent_types::{AutonomyCommand, AutonomyLimits, ExtensionCommand, GoalCommand, GoalInfo, GoalStatus};
use leptos::ev::KeyboardEvent;
use leptos::prelude::*;

use crate::app::Ctx;
use crate::panels::{FormError, parse_optional_u64, send_extension, with_detail};
use crate::session_controls::focus_id;
use crate::sidebar_sessions::focus_cycle;

/// A whole number with a comma between thousands, as in "9,435".
#[must_use]
pub fn group_thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Token use against a budget: "9,435 / 5,000 (189%)", or "unlimited" without a budget (`None` or zero).
///
/// `used` of `None` counts as nothing used yet.
#[must_use]
pub fn budget_label(budget: impl Into<Option<u64>>, used: Option<u64>) -> String {
    let Some(budget) = budget.into().filter(|budget| *budget > 0) else {
        return "unlimited".to_owned();
    };
    let used = used.unwrap_or(0);
    let percent = (u128::from(used) * 100 + u128::from(budget) / 2) / u128::from(budget);
    format!("{} / {} ({percent}%)", group_thousands(used), group_thousands(budget))
}

/// The goal status in words.
#[must_use]
pub fn status_label(status: GoalStatus) -> &'static str {
    match status {
        GoalStatus::Idle => "idle",
        GoalStatus::Active => "active",
        GoalStatus::Paused => "paused",
        GoalStatus::BudgetLimited => "budget reached",
        GoalStatus::Complete => "complete",
        GoalStatus::Error => "failed",
        GoalStatus::Other => "unknown",
    }
}

/// Builds the command that sets a goal from the form's text.
///
/// # Errors
///
/// An empty objective, or a budget that is not a whole number.
pub fn set_goal_command(objective: &str, budget: &str) -> Result<GoalCommand, FormError> {
    let objective = objective.trim();
    if objective.is_empty() {
        return Err(FormError("Objective is required".into()));
    }
    let token_budget = parse_optional_u64("Token budget", budget)?;
    Ok(GoalCommand::Set { objective: objective.to_owned(), token_budget })
}

/// Which buttons the goal offers: (pause, resume, clear).
#[must_use]
pub fn goal_buttons(goal: &GoalInfo) -> (bool, bool, bool) {
    (
        goal.status == GoalStatus::Active,
        matches!(goal.status, GoalStatus::Paused | GoalStatus::BudgetLimited),
        !goal.objective.is_empty(),
    )
}

fn command(ctx: Ctx, goal: GoalCommand) {
    send_extension(ctx, ExtensionCommand::Goal(goal));
}

/// Goal of the open session.
#[component]
pub fn GoalPanel(ctx: Ctx) -> impl IntoView {
    let goal = move || with_detail(ctx, |d| d.goal.clone()).flatten();
    let objective = RwSignal::new(String::new());
    let budget = RwSignal::new(String::new());
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        match set_goal_command(&objective.get_untracked(), &budget.get_untracked()) {
            Ok(cmd) => {
                error.set(None);
                command(ctx, cmd);
                objective.set(String::new());
                budget.set(String::new());
            }
            Err(FormError(message)) => error.set(Some(message)),
        }
    };
    let current = move || {
        goal().map(|g| {
            let (pause, resume, clear) = goal_buttons(&g);
            view! {
                <p class="goal-objective">{g.objective.clone()}</p>
                <p class="muted">
                    {format!("Status: {}. Tokens: {}.", status_label(g.status), budget_label(g.token_budget, Some(g.tokens_used)))}
                </p>
                {g.last_error.clone().map(|e| view! { <p class="field-error" role="alert">{e}</p> })}
                <div class="actions">
                    {move || (pause).then(|| view! { <button type="button" on:click=move |_| command(ctx, GoalCommand::Pause)>"Pause goal"</button> }.into_any())}
                    {move || (resume).then(|| view! { <button type="button" on:click=move |_| command(ctx, GoalCommand::Resume)>"Resume goal"</button> }.into_any())}
                    {move || (clear).then(|| view! { <button type="button" on:click=move |_| command(ctx, GoalCommand::Clear)>"Clear goal"</button> }.into_any())}
                </div>
            }
        })
    };
    view! {
        <section class="prime-panel goal" aria-label="Goal">
            <h3>"Goal"</h3>
            {move || (goal().is_none()).then(|| view! { <p class="muted empty">"No goal set."</p> }.into_any())}
            {current}
            <form class="goal-form" on:submit=submit>
                <label for="goal-objective">"Objective"</label>
                <input id="goal-objective" type="text" autocomplete="off"
                    prop:value=move || objective.get() on:input=move |ev| objective.set(event_target_value(&ev)) />
                <label for="goal-budget">"Token budget (empty for unlimited)"</label>
                <input id="goal-budget" type="text" inputmode="numeric" autocomplete="off"
                    prop:value=move || budget.get() on:input=move |ev| budget.set(event_target_value(&ev)) />
                {move || (error.get().is_some()).then(|| view! { <p class="field-error" role="alert">{move || error.get().unwrap_or_default()}</p> }.into_any())}
                <button type="submit">"Set goal"</button>
            </form>
        </section>
    }
}

/// What the autonomy form holds. Empty limits mean unlimited.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutonomyForm {
    /// Most continuations without the user.
    pub max_continuations: String,
    /// Most turns.
    pub max_turns: String,
    /// Most tokens.
    pub max_tokens: String,
    /// Time limit in milliseconds.
    pub timeout_ms: String,
}

impl AutonomyForm {
    /// The limits the form describes.
    ///
    /// # Errors
    ///
    /// Names the first field that is not a whole number.
    pub fn limits(&self) -> Result<AutonomyLimits, FormError> {
        Ok(AutonomyLimits {
            max_continuations: parse_optional_u64("Continuations", &self.max_continuations)?,
            max_turns: parse_optional_u64("Turns", &self.max_turns)?,
            max_tokens: parse_optional_u64("Tokens", &self.max_tokens)?,
            timeout_ms: parse_optional_u64("Timeout", &self.timeout_ms)?,
        })
    }
}

/// DOM ids of the autonomy dialog's controls in Tab order. "Turn off" exists only while autonomy is on.
#[must_use]
pub fn autonomy_focus_ids(enabled: bool) -> Vec<&'static str> {
    let mut ids = vec![
        "autonomy-continuations",
        "autonomy-turns",
        "autonomy-tokens",
        "autonomy-timeout",
        "autonomy-on",
    ];
    if enabled {
        ids.push("autonomy-off");
    }
    ids.push("autonomy-cancel");
    ids
}

/// The autonomy dialog: limits as text fields (empty is unlimited), focus trapped, Escape cancels.
#[component]
pub fn AutonomyDialog(ctx: Ctx, shown: RwSignal<bool>) -> impl IntoView {
    let form = RwSignal::new(AutonomyForm::default());
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let enabled =
        move || with_detail(ctx, |d| d.autonomy.as_ref().is_some_and(|a| a.enabled)).unwrap_or(false);
    let close = move || {
        shown.set(false);
        error.set(None);
        form.set(AutonomyForm::default());
        focus_id("autonomy-btn");
    };
    let turn_on = move || match form.get_untracked().limits() {
        Ok(limits) => {
            send_extension(ctx, ExtensionCommand::Autonomy(AutonomyCommand::On { limits }));
            close();
        }
        Err(FormError(message)) => error.set(Some(message)),
    };
    let on_key = move |ev: KeyboardEvent| match ev.key().as_str() {
        "Escape" => {
            ev.prevent_default();
            close();
        }
        "Tab" => {
            ev.prevent_default();
            let ids = autonomy_focus_ids(enabled());
            let active = document().active_element().map(|el| el.id());
            let current = ids.iter().position(|id| active.as_deref() == Some(*id)).unwrap_or(0);
            focus_id(ids[focus_cycle(current, ids.len(), ev.shift_key())]);
        }
        _ => {}
    };
    let field = move |id: &'static str, label: &'static str, pick: fn(&mut AutonomyForm) -> &mut String| {
        view! {
            <label for=id>{label}</label>
            <input id=id type="text" inputmode="numeric" autocomplete="off" placeholder="unlimited"
                on:input=move |ev| form.update(|f| *pick(f) = event_target_value(&ev)) />
        }
    };
    view! {
        <div role="dialog" aria-modal="true" aria-labelledby="autonomy-title" class="dialog autonomy-dialog" on:keydown=on_key>
            <p id="autonomy-title">"Autonomy limits (empty means unlimited)"</p>
            {field("autonomy-continuations", "Continuations", |f| &mut f.max_continuations)}
            {field("autonomy-turns", "Turns", |f| &mut f.max_turns)}
            {field("autonomy-tokens", "Tokens", |f| &mut f.max_tokens)}
            {field("autonomy-timeout", "Timeout (ms)", |f| &mut f.timeout_ms)}
            {move || (error.get().is_some()).then(|| view! { <p class="field-error" role="alert">{move || error.get().unwrap_or_default()}</p> }.into_any())}
            <button type="button" id="autonomy-on" on:click=move |_| turn_on()>"Turn on"</button>
            {move || (enabled()).then(|| view! { <button type="button" id="autonomy-off" on:click=move |_| {
                    send_extension(ctx, ExtensionCommand::Autonomy(AutonomyCommand::Off));
                    close();
                }>"Turn off"</button> }.into_any())}
            <button type="button" id="autonomy-cancel" on:click=move |_| close()>"Cancel"</button>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_label_shows_use_against_the_budget_or_unlimited() {
        assert_eq!(budget_label(5000, Some(9435)), "9,435 / 5,000 (189%)");
        assert_eq!(budget_label(None, Some(9435)), "unlimited");
        assert_eq!(budget_label(None, None), "unlimited");
        assert_eq!(budget_label(0, Some(3)), "unlimited");
        assert_eq!(budget_label(1_000_000, None), "0 / 1,000,000 (0%)");
        assert_eq!(budget_label(Some(200), Some(100)), "100 / 200 (50%)");
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(group_thousands(0), "0");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1000), "1,000");
        assert_eq!(group_thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn goal_form_needs_an_objective_and_a_numeric_budget() {
        assert!(set_goal_command("  ", "").is_err());
        assert!(set_goal_command("ship", "lots").is_err());
        assert_eq!(
            set_goal_command(" ship it ", "").unwrap(),
            GoalCommand::Set { objective: "ship it".into(), token_budget: None }
        );
        assert_eq!(
            set_goal_command("ship", "5000").unwrap(),
            GoalCommand::Set { objective: "ship".into(), token_budget: Some(5000) }
        );
    }

    #[test]
    fn buttons_follow_the_status() {
        let goal = |status| GoalInfo {
            id: None,
            objective: "x".into(),
            status,
            token_budget: None,
            tokens_used: 0,
            time_used_seconds: 0,
            continuations_used: 0,
            last_reason: None,
            last_error: None,
        };
        assert_eq!(goal_buttons(&goal(GoalStatus::Active)), (true, false, true));
        assert_eq!(goal_buttons(&goal(GoalStatus::Paused)), (false, true, true));
        assert_eq!(goal_buttons(&goal(GoalStatus::Complete)), (false, false, true));
    }

    #[test]
    fn empty_autonomy_limits_are_unlimited_and_text_is_rejected() {
        assert_eq!(
            AutonomyForm::default().limits(),
            Ok(AutonomyLimits {
                max_continuations: None,
                max_turns: None,
                max_tokens: None,
                timeout_ms: None
            })
        );
        let form = AutonomyForm { max_turns: "5".into(), max_tokens: " 9000 ".into(), ..Default::default() };
        let limits = form.limits().unwrap();
        assert_eq!(
            (limits.max_turns, limits.max_tokens, limits.max_continuations),
            (Some(5), Some(9000), None)
        );
        let bad = AutonomyForm { max_turns: "many".into(), ..Default::default() };
        assert_eq!(bad.limits(), Err(FormError("Turns must be a whole number".into())));
        let bad_timeout = AutonomyForm { timeout_ms: "1s".into(), ..Default::default() };
        assert!(bad_timeout.limits().is_err());
    }

    #[test]
    fn the_autonomy_focus_trap_lists_turn_off_only_while_enabled() {
        assert!(!autonomy_focus_ids(false).contains(&"autonomy-off"));
        assert!(autonomy_focus_ids(true).contains(&"autonomy-off"));
        assert_eq!(autonomy_focus_ids(false).last(), Some(&"autonomy-cancel"));
    }
}
