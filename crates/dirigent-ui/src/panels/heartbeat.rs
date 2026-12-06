//! The heartbeat panel: the session's own scheduled prompt, with a form to set it and pause, resume and clear.

use dirigent_i18n::{CalendarDate, Locale, format_date};
use dirigent_types::{ExtensionCommand, HeartbeatCommand, ScheduleDelivery, ScheduleStatus, ScheduledJob};
use leptos::prelude::*;
use web_sys::js_sys::Date;

use crate::app::Ctx;
use crate::panels::{FormError, send_extension, with_detail};

/// What the heartbeat form holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeartbeatForm {
    /// Schedule text, for example a cron expression or "every 30m".
    pub schedule: String,
    /// The prompt to send.
    pub prompt: String,
    /// How it reaches a running session.
    pub delivery: ScheduleDelivery,
}

impl Default for HeartbeatForm {
    /// An empty form that delivers by steering the running turn.
    fn default() -> Self {
        Self { schedule: String::new(), prompt: String::new(), delivery: ScheduleDelivery::Steer }
    }
}

impl HeartbeatForm {
    /// The command that sets this heartbeat.
    ///
    /// # Errors
    ///
    /// An empty schedule or an empty prompt.
    pub fn command(&self) -> Result<HeartbeatCommand, FormError> {
        let schedule = self.schedule.trim();
        if schedule.is_empty() {
            return Err(FormError("Schedule is required".into()));
        }
        let prompt = self.prompt.trim();
        if prompt.is_empty() {
            return Err(FormError("Prompt is required".into()));
        }
        Ok(HeartbeatCommand::Set {
            schedule: schedule.to_owned(),
            prompt: prompt.to_owned(),
            delivery: self.delivery,
        })
    }
}

/// The form value of a delivery.
#[must_use]
pub fn delivery_value(delivery: ScheduleDelivery) -> &'static str {
    match delivery {
        ScheduleDelivery::Steer => "steer",
        ScheduleDelivery::FollowUp => "follow_up",
        ScheduleDelivery::NewSession => "new_session",
    }
}

/// The delivery for a form value; anything unknown falls back to steer.
#[must_use]
pub fn parse_delivery(value: &str) -> ScheduleDelivery {
    match value {
        "follow_up" => ScheduleDelivery::FollowUp,
        "new_session" => ScheduleDelivery::NewSession,
        _ => ScheduleDelivery::Steer,
    }
}

/// The delivery in words.
#[must_use]
pub fn delivery_label(delivery: ScheduleDelivery) -> &'static str {
    match delivery {
        ScheduleDelivery::Steer => "Steer the running turn",
        ScheduleDelivery::FollowUp => "Follow up after the turn",
        ScheduleDelivery::NewSession => "Start a new session",
    }
}

/// Which buttons a job offers: (pause, resume).
#[must_use]
pub fn heartbeat_buttons(job: &ScheduledJob) -> (bool, bool) {
    (job.status == ScheduleStatus::Active, job.status == ScheduleStatus::Paused)
}

fn status_word(status: ScheduleStatus) -> &'static str {
    match status {
        ScheduleStatus::Active => "active",
        ScheduleStatus::Paused => "paused",
        ScheduleStatus::Completed => "completed",
        ScheduleStatus::Cancelled => "cancelled",
        ScheduleStatus::Other => "unknown",
    }
}

fn when(ms: i64) -> String {
    #[allow(clippy::cast_precision_loss)]
    // Milliseconds since the epoch fit a double exactly until the year 285,000.
    let date = Date::new(&ms_to_js(ms as f64));
    let calendar = CalendarDate {
        year: i32::try_from(date.get_full_year()).unwrap_or(0),
        month: u8::try_from(date.get_month() + 1).unwrap_or(0),
        day: u8::try_from(date.get_date()).unwrap_or(0),
    };
    // The panel has no locale signal yet (PFL3); English keeps the dd/mm/yyyy output it had before.
    format_date(Locale::En.tag(), calendar)
}

fn ms_to_js(ms: f64) -> web_sys::wasm_bindgen::JsValue {
    web_sys::wasm_bindgen::JsValue::from_f64(ms)
}

fn command(ctx: Ctx, cmd: HeartbeatCommand) {
    send_extension(ctx, ExtensionCommand::Heartbeat(cmd));
}

/// The heartbeat of the open session.
#[component]
pub fn HeartbeatPanel(ctx: Ctx) -> impl IntoView {
    let job = move || with_detail(ctx, |d| d.heartbeat.clone()).flatten();
    let form = RwSignal::new(HeartbeatForm::default());
    let error: RwSignal<Option<String>> = RwSignal::new(None);
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        match form.get_untracked().command() {
            Ok(cmd) => {
                error.set(None);
                command(ctx, cmd);
            }
            Err(FormError(message)) => error.set(Some(message)),
        }
    };
    let current = move || {
        job().map(|job| {
            let (pause, resume) = heartbeat_buttons(&job);
            let next = job.next_run_at_ms.map_or_else(String::new, |ms| format!(" Next run: {}.", when(ms)));
            view! {
                <p>{format!("{} ({})", job.schedule, status_word(job.status))}</p>
                <p class="muted">{job.prompt.clone()}</p>
                <p class="muted">{format!("Runs so far: {}.{next}", job.run_count)}</p>
                {job.last_error.clone().map(|e| view! { <p class="field-error" role="alert">{e}</p> })}
                <div class="actions">
                    {move || (pause).then(|| view! { <button type="button" on:click=move |_| command(ctx, HeartbeatCommand::Pause)>"Pause heartbeat"</button> }.into_any())}
                    {move || (resume).then(|| view! { <button type="button" on:click=move |_| command(ctx, HeartbeatCommand::Resume)>"Resume heartbeat"</button> }.into_any())}
                    <button type="button" on:click=move |_| command(ctx, HeartbeatCommand::Clear)>"Clear heartbeat"</button>
                </div>
            }
        })
    };
    view! {
        <section class="prime-panel heartbeat" aria-label="Heartbeat">
            <h3>"Heartbeat"</h3>
            {move || (job().is_none()).then(|| view! { <p class="muted empty">"No heartbeat scheduled."</p> }.into_any())}
            {current}
            <form class="heartbeat-form" on:submit=submit>
                <label for="heartbeat-schedule">"Schedule"</label>
                <input id="heartbeat-schedule" type="text" autocomplete="off"
                    prop:value=move || form.with(|f| f.schedule.clone())
                    on:input=move |ev| form.update(|f| f.schedule = event_target_value(&ev)) />
                <label for="heartbeat-prompt">"Prompt"</label>
                <input id="heartbeat-prompt" type="text" autocomplete="off"
                    prop:value=move || form.with(|f| f.prompt.clone())
                    on:input=move |ev| form.update(|f| f.prompt = event_target_value(&ev)) />
                <label for="heartbeat-delivery">"Delivery"</label>
                <select id="heartbeat-delivery"
                    prop:value=move || delivery_value(form.with(|f| f.delivery))
                    on:change=move |ev| form.update(|f| f.delivery = parse_delivery(&event_target_value(&ev)))>
                    {[ScheduleDelivery::Steer, ScheduleDelivery::FollowUp, ScheduleDelivery::NewSession]
                        .into_iter()
                        .map(|d| view! { <option value=delivery_value(d)>{delivery_label(d)}</option> })
                        .collect_view()}
                </select>
                {move || (error.get().is_some()).then(|| view! { <p class="field-error" role="alert">{move || error.get().unwrap_or_default()}</p> }.into_any())}
                <button type="submit">"Set heartbeat"</button>
            </form>
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_schedule_is_rejected_and_the_default_delivery_is_steer() {
        let mut form = HeartbeatForm::default();
        assert_eq!(form.delivery, ScheduleDelivery::Steer);
        form.prompt = "check the build".into();
        assert_eq!(form.command(), Err(FormError("Schedule is required".into())));
        form.schedule = "   ".into();
        assert!(form.command().is_err());
        form.schedule = "every 30m".into();
        assert_eq!(
            form.command(),
            Ok(HeartbeatCommand::Set {
                schedule: "every 30m".into(),
                prompt: "check the build".into(),
                delivery: ScheduleDelivery::Steer
            })
        );
        form.prompt.clear();
        assert!(form.command().is_err());
    }

    #[test]
    fn delivery_values_round_trip_and_unknown_means_steer() {
        for d in [ScheduleDelivery::Steer, ScheduleDelivery::FollowUp, ScheduleDelivery::NewSession] {
            assert_eq!(parse_delivery(delivery_value(d)), d);
        }
        assert_eq!(parse_delivery("later"), ScheduleDelivery::Steer);
    }

    #[test]
    fn buttons_follow_the_status() {
        let job = |status| ScheduledJob {
            id: "j".into(),
            name: None,
            schedule: "s".into(),
            prompt: "p".into(),
            status,
            delivery: None,
            owner: None,
            next_run_at_ms: None,
            last_run_at_ms: None,
            run_count: 0,
            last_error: None,
        };
        assert_eq!(heartbeat_buttons(&job(ScheduleStatus::Active)), (true, false));
        assert_eq!(heartbeat_buttons(&job(ScheduleStatus::Paused)), (false, true));
        assert_eq!(heartbeat_buttons(&job(ScheduleStatus::Completed)), (false, false));
    }
}
