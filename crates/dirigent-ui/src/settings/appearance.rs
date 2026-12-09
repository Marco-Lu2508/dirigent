//! Appearance settings pane (P5 look, PFL8c): theme, locale, shape, text size, reduced motion, the custom CSS text and
//! the wallpaper. Appearance values go through `PUT /api/v1/appearance` (its answer is the appearance section, so this
//! pane does not use `act_settings::update`, which expects the whole document). The CSS text and the wallpaper go to
//! their own routes first and their ids are then stored in the appearance section.

use dirigent_protocol::CSRF_HEADER;
use dirigent_protocol::routes;
use dirigent_types::AppearanceSettings;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use web_sys::{HtmlInputElement, HtmlTextAreaElement, RequestCredentials};

use super::appearance_view::{
    CssStatus, LOCALE_TAGS, css_feedback, css_status, mime_for, precheck, refusal, save_enabled, stored_id,
};
use crate::act_settings::{SettingError, SettingErrors};
use crate::app::Ctx;
use crate::panel_settings::field_error;
use crate::theme::catalog::THEMES;

/// Server path of the appearance section (`GET` and `PUT`). Shared with `dirigent-protocol`.
const APPEARANCE: &str = routes::APPEARANCE;

/// Sends a `PUT` with a raw body, the CSRF header and the given content type. `Ok` carries the response text, `Err` the
/// response text of a refusal (the server's JSON error).
async fn put_raw(path: &str, csrf: &str, content_type: &str, body: &str) -> Result<String, String> {
    let request = gloo_net::http::Request::put(path)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header("content-type", content_type)
        .body(body)
        .map_err(|err| err.to_string())?;
    let response = request.send().await.map_err(|err| err.to_string())?;
    let ok = response.ok();
    let text = response.text().await.unwrap_or_default();
    if ok { Ok(text) } else { Err(text) }
}

/// Sends a wallpaper file as the raw `POST` body, with the CSRF header and the type from the file name.
async fn post_file(csrf: &str, content_type: &str, file: &web_sys::File) -> Result<String, String> {
    let request = gloo_net::http::Request::post(routes::WALLPAPERS)
        .credentials(RequestCredentials::Include)
        .header(CSRF_HEADER, csrf)
        .header("content-type", content_type)
        .body(file.clone())
        .map_err(|err| err.to_string())?;
    let response = request.send().await.map_err(|err| err.to_string())?;
    let ok = response.ok();
    let text = response.text().await.unwrap_or_default();
    if ok { Ok(text) } else { Err(text) }
}

/// The message of a server error body, or a generic line when the body is not one.
fn server_message(body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|value| value.get("message").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| "The server did not accept the change.".to_owned())
}

/// `PUT /api/v1/appearance` with `patch`. On success the returned section replaces the stored one; on refusal the
/// message goes to `errors`, tagged with the field the server named, or with `key` when it named none.
fn put_appearance(ctx: Ctx, errors: SettingErrors, key: &'static str, patch: Value) {
    errors.set(None);
    spawn_local(async move {
        let csrf = ctx.csrf.get_untracked();
        match put_raw(APPEARANCE, &csrf, "application/json", &patch.to_string()).await {
            Ok(text) => match serde_json::from_str::<AppearanceSettings>(&text) {
                Ok(section) => ctx.state.update(|state| state.settings.appearance = section),
                Err(_) => {
                    errors.set(Some(SettingError { path: key.to_owned(), message: server_message(&text) }));
                }
            },
            Err(text) => {
                let error = refusal(&text)
                    .unwrap_or(SettingError { path: key.to_owned(), message: server_message(&text) });
                errors.set(Some(error));
            }
        }
    });
}

/// The stylesheet text box with the live sanitiser feedback and the Save and Remove controls.
#[component]
fn CustomCssField(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let save_error = RwSignal::new(None::<String>);
    let status = Memo::new(move |_| css_status(&text.get()));
    let feedback = move || match status.get() {
        CssStatus::Refused(err) => Some(css_feedback(err)),
        CssStatus::Accepted | CssStatus::Empty => None,
    };
    let save = move |_| {
        let css = text.get_untracked();
        let csrf = ctx.csrf.get_untracked();
        busy.set(true);
        save_error.set(None);
        spawn_local(async move {
            match put_raw(routes::CUSTOM_CSS, &csrf, "text/css", &css).await {
                Ok(body) => {
                    if let Some(id) = stored_id(&body) {
                        busy.set(false);
                        put_appearance(
                            ctx,
                            errors,
                            "appearance.custom_css_id",
                            json!({ "custom_css_id": id }),
                        );
                    } else {
                        busy.set(false);
                        save_error.set(Some("The server did not return a stylesheet id.".to_owned()));
                    }
                }
                Err(body) => {
                    busy.set(false);
                    save_error.set(Some(server_message(&body)));
                }
            }
        });
    };
    let remove =
        move |_| put_appearance(ctx, errors, "appearance.custom_css_id", json!({ "custom_css_id": null }));
    view! {
        <div class="settings-field custom-css">
            <label for="appearance-custom-css">"Custom CSS"</label>
            <textarea
                id="appearance-custom-css"
                rows="8"
                prop:value=move || text.get()
                on:input=move |ev| {
                    if let Some(area) = ev.target().and_then(|t| t.dyn_into::<HtmlTextAreaElement>().ok()) {
                        text.set(area.value());
                    }
                }
            ></textarea>
            <p role="status" class="field-note">{feedback}</p>
            <button type="button" disabled=move || !save_enabled(&status.get(), busy.get()) on:click=save>
                "Save CSS"
            </button>
            <button type="button" on:click=remove>"Remove CSS"</button>
            <p class="field-note">"Removing the CSS keeps the stored stylesheet; only the link to it is removed."</p>
            {move || save_error.get().map(|message| view! { <span role="alert" class="field-error">{message}</span> })}
            {field_error(errors, "appearance.custom_css_id".to_owned())}
        </div>
    }
}

/// The wallpaper picker: a client-side pre-check, then the upload, then the id is stored in the appearance section.
#[component]
fn WallpaperField(ctx: Ctx, errors: SettingErrors) -> impl IntoView {
    let upload_error = RwSignal::new(None::<&'static str>);
    let on_pick = move |ev: leptos::ev::Event| {
        let Some(input) = ev.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok()) else { return };
        let Some(file) = input.files().and_then(|files| files.get(0)) else { return };
        let name = file.name();
        let size = file.size();
        // `size` is a non-negative byte count far below 2^53, so the conversion to an integer is exact.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let size = size as u64;
        if let Some(message) = precheck(&name, size) {
            upload_error.set(Some(message));
            return;
        }
        upload_error.set(None);
        let Some(content_type) = mime_for(&name) else { return };
        let csrf = ctx.csrf.get_untracked();
        spawn_local(async move {
            match post_file(&csrf, content_type, &file).await {
                Ok(body) => {
                    if let Some(id) = stored_id(&body) {
                        put_appearance(ctx, errors, "appearance.wallpaper_id", json!({ "wallpaper_id": id }));
                    } else {
                        upload_error.set(Some("The server did not return a wallpaper id."));
                    }
                }
                Err(_) => upload_error.set(Some("The server refused the image.")),
            }
        });
    };
    let remove =
        move |_| put_appearance(ctx, errors, "appearance.wallpaper_id", json!({ "wallpaper_id": null }));
    view! {
        <div class="settings-field wallpaper">
            <label for="appearance-wallpaper">"Wallpaper"</label>
            <input
                id="appearance-wallpaper"
                type="file"
                accept="image/png,image/jpeg,image/webp"
                on:change=on_pick
            />
            {move || upload_error.get().map(|message| view! { <span role="alert" class="field-error">{message}</span> })}
            <button type="button" on:click=remove>"Remove wallpaper"</button>
            <p class="field-note">"Removing the wallpaper keeps the stored image; only the link to it is removed."</p>
            {field_error(errors, "appearance.wallpaper_id".to_owned())}
        </div>
    }
}

/// The appearance pane. Every bounded value is sent as its own patch; the server's 400 shows next to that control.
#[component]
pub fn AppearancePane(ctx: Ctx) -> impl IntoView {
    let errors: SettingErrors = RwSignal::new(None);
    let current = move || ctx.state.with(|s| s.settings.appearance.clone());
    // `path` is the dotted settings path (the key of the error slot); `field` is the flat key `PUT appearance` expects.
    let number = move |ev: leptos::ev::Event, path: &'static str, field: &'static str| {
        if let Some(input) = ev.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok())
            && let Ok(value) = input.value().parse::<u64>()
        {
            put_appearance(ctx, errors, path, json!({ field: value }));
        }
    };
    let themes = THEMES.iter().map(|theme| theme.name).chain(std::iter::once("system"));
    view! {
        <section class="settings-pane appearance-pane" aria-labelledby="appearance-title">
            <h3 id="appearance-title">"Look"</h3>
            <div class="settings-field">
                <label for="appearance-theme">"Theme palette"</label>
                <div class="wb-theme-swatches" role="group" aria-label="Theme presets">
                    <button
                        type="button"
                        class="wb-swatch-card"
                        aria-pressed=move || (current().theme == "system").to_string()
                        on:click=move |_| put_appearance(ctx, errors, "appearance.theme", json!({ "theme": "system" }))
                    >
                        <span class="wb-swatch-dots" aria-hidden="true">
                            <span class="wb-swatch-dot wb-swatch-sys"></span>
                        </span>
                        <span>"system"</span>
                    </button>
                    {THEMES
                        .iter()
                        .map(|theme| {
                            let name = theme.name;
                            let bg = theme.values[0];
                            let surface = theme.values[1];
                            let accent = theme.values[5];
                            view! {
                                <button
                                    type="button"
                                    class="wb-swatch-card"
                                    aria-pressed=move || (current().theme == name).to_string()
                                    on:click=move |_| {
                                        put_appearance(ctx, errors, "appearance.theme", json!({ "theme": name }));
                                    }
                                >
                                    <span class="wb-swatch-dots" aria-hidden="true">
                                        <span class="wb-swatch-dot" style=format!("background:{bg}")></span>
                                        <span class="wb-swatch-dot" style=format!("background:{surface}")></span>
                                        <span class="wb-swatch-dot" style=format!("background:{accent}")></span>
                                    </span>
                                    <span>{name}</span>
                                </button>
                            }
                        })
                        .collect_view()}
                </div>
                <select
                    id="appearance-theme"
                    class="sr-only"
                    on:change=move |ev| {
                        let value = event_target_value(&ev);
                        put_appearance(ctx, errors, "appearance.theme", json!({ "theme": value }));
                    }
                >
                    {themes
                        .map(|name| view! { <option value=name selected=move || current().theme == name>{name}</option> })
                        .collect_view()}
                </select>
                {field_error(errors, "appearance.theme".to_owned())}
            </div>
            <div class="settings-field">
                <label for="appearance-locale">"Language"</label>
                <select
                    id="appearance-locale"
                    on:change=move |ev| {
                        let value = event_target_value(&ev);
                        put_appearance(ctx, errors, "appearance.locale", json!({ "locale": value }));
                    }
                >
                    {LOCALE_TAGS
                        .into_iter()
                        .map(|tag| view! { <option value=tag selected=move || current().locale == tag>{tag}</option> })
                        .collect_view()}
                </select>
                {field_error(errors, "appearance.locale".to_owned())}
            </div>
            <div class="settings-field">
                <label for="appearance-corner_radius">"Corner radius (px, 0 to 16)"</label>
                <input
                    id="appearance-corner_radius"
                    type="number"
                    min="0"
                    max="16"
                    prop:value=move || current().corner_radius.to_string()
                    on:change=move |ev| number(ev, "appearance.corner_radius", "corner_radius")
                />
                {field_error(errors, "appearance.corner_radius".to_owned())}
            </div>
            <div class="settings-field">
                <label for="appearance-chat_width_em">"Chat width (em, 40 to 100)"</label>
                <input
                    id="appearance-chat_width_em"
                    type="number"
                    min="40"
                    max="100"
                    prop:value=move || current().chat_width_em.to_string()
                    on:change=move |ev| number(ev, "appearance.chat_width_em", "chat_width_em")
                />
                {field_error(errors, "appearance.chat_width_em".to_owned())}
            </div>
            <div class="settings-field">
                <label for="appearance-text_percent">"Text size (percent, 85 to 130)"</label>
                <input
                    id="appearance-text_percent"
                    type="number"
                    min="85"
                    max="130"
                    prop:value=move || current().text_percent.to_string()
                    on:change=move |ev| number(ev, "appearance.text_percent", "text_percent")
                />
                {field_error(errors, "appearance.text_percent".to_owned())}
            </div>
            <div class="settings-field">
                <label>
                    <input
                        type="checkbox"
                        prop:checked=move || current().reduced_motion
                        on:change=move |ev| {
                            let checked = event_target_checked(&ev);
                            put_appearance(ctx, errors, "appearance.reduced_motion", json!({ "reduced_motion": checked }));
                        }
                    />
                    " Reduce motion"
                </label>
                {field_error(errors, "appearance.reduced_motion".to_owned())}
            </div>
            <CustomCssField ctx=ctx errors=errors />
            <WallpaperField ctx=ctx errors=errors />
        </section>
    }
}
