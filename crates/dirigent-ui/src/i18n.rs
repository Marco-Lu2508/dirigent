//! Interface locale in Leptos context, and the `lang` and `dir` attributes of `<html>` (P5 look, PFL3).
//!
//! The locale is not kept in the browser: it comes from `AppearanceSettings.locale` on the server (PFL0), and the
//! root component mirrors it into the page. The pure functions here run natively; `apply_html` touches the DOM.

use dirigent_i18n::{Locale, t};
use leptos::prelude::*;

/// Maps a stored locale tag to a `Locale`. A tag that is not one of the ten supported tags falls back to English.
#[must_use]
pub fn locale_from_tag(tag: &str) -> Locale {
    Locale::parse(tag).unwrap_or(Locale::En)
}

/// The `lang` and `dir` attribute values for `locale`. The direction comes from the locale, never from a constant.
#[must_use]
pub fn html_attrs(locale: Locale) -> (&'static str, &'static str) {
    (locale.tag(), locale.direction().attr())
}

/// Writes `lang` and `dir` to `<html>`.
pub fn apply_html(locale: Locale) {
    if let Some(html) = document().document_element() {
        let (lang, dir) = html_attrs(locale);
        // A failed write only happens on a node that is not an element, and `<html>` always is one.
        let _ = html.set_attribute("lang", lang);
        let _ = html.set_attribute("dir", dir);
    }
}

/// The message of `key` in `locale`. The caller supplies the locale, so this is pure.
#[must_use]
pub fn tr_for(locale: Locale, key: &'static str) -> &'static str {
    t(locale, key)
}

/// The message of `key` in the locale the root component provides in context. Reads the locale untracked.
#[allow(dead_code)] // No component calls `tr` yet: this task adds no user-facing text.
pub fn tr(key: &'static str) -> &'static str {
    let locale = use_context::<RwSignal<Locale>>().map_or(Locale::En, |signal| signal.get_untracked());
    tr_for(locale, key)
}
