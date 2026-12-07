//! Pure view-model of the appearance pane (P5 look, PFL8c): the sanitiser feedback, the save gate, the upload pre-check
//! message and the server 400 mapping. Native tests cover all of it; the component in `appearance.rs` only calls these.

use dirigent_types::custom_css::{SanitiseError, sanitise};

use crate::act_settings::SettingError;
use crate::theme::wallpaper::{FormError, check_form};

/// The locale tags the pane offers, the ten of ADR 0005.
pub const LOCALE_TAGS: [&str; 10] = ["en", "de", "es", "fr", "pt", "ja", "ko", "zh-Hans", "zh-Hant", "ar"];

/// The live state of the custom CSS text.
#[derive(Debug, Clone, PartialEq)]
pub enum CssStatus {
    /// Nothing typed: there is nothing to save.
    Empty,
    /// The shared sanitiser accepts the text.
    Accepted,
    /// The shared sanitiser refuses the text, with the first refusal kind.
    Refused(SanitiseError),
}

/// Runs the shared sanitiser on the text as the user types it. Blank text is `Empty`, never a refusal.
#[must_use]
pub fn css_status(text: &str) -> CssStatus {
    if text.trim().is_empty() {
        return CssStatus::Empty;
    }
    match sanitise(text) {
        Ok(_) => CssStatus::Accepted,
        Err(err) => CssStatus::Refused(err),
    }
}

/// The plain-words message for one refusal kind. It names the construct and never repeats the CSS.
#[must_use]
pub fn css_feedback(err: SanitiseError) -> &'static str {
    match err {
        SanitiseError::TooLarge => "The stylesheet is too large or has too many rules.",
        SanitiseError::NonAscii => "The stylesheet contains a character outside printable ASCII.",
        SanitiseError::Import => "@import is not allowed. Paste the rules themselves.",
        SanitiseError::Url => "url() is not allowed. Use the wallpaper setting for images.",
        SanitiseError::Expression => "expression() is not allowed.",
        SanitiseError::Behavior => "The behavior property is not allowed.",
        SanitiseError::Binding => "The -moz-binding property is not allowed.",
        SanitiseError::StyleClose => "The text closes a style element, which is not allowed.",
        SanitiseError::Escape => "Backslash escapes are not allowed.",
        SanitiseError::Comment => "Comments are not allowed.",
        SanitiseError::AtRule => "At-rules such as @media are not allowed.",
        SanitiseError::Brace => "Braces do not pair up, or a block is nested.",
        SanitiseError::Selector => "A selector is outside the allowed list.",
        SanitiseError::Property => "A property is outside the allowed list.",
        SanitiseError::Value => "A value is outside the allowed grammar.",
        SanitiseError::Declaration => "A declaration has no colon or no name.",
    }
}

/// Save is enabled when the CSS is accepted and no request is running.
#[must_use]
pub fn save_enabled(status: &CssStatus, busy: bool) -> bool {
    !busy && *status == CssStatus::Accepted
}

/// The message for a wallpaper file the client-side check refuses, `None` when the file may be uploaded.
#[must_use]
pub fn upload_message(check: Result<(), FormError>) -> Option<&'static str> {
    match check {
        Ok(()) => None,
        Err(FormError::TooLarge) => Some("The file is larger than 8 MB."),
        Err(FormError::UnsupportedType) => Some("Choose a PNG, JPEG or WebP image."),
    }
}

/// Runs the client-side pre-check on a file name and size; the server re-checks the bytes.
#[must_use]
pub fn precheck(name: &str, size: u64) -> Option<&'static str> {
    upload_message(check_form(name, size))
}

/// The `Content-Type` sent with a wallpaper upload, from the file name. `None` for anything the form refuses.
#[must_use]
pub fn mime_for(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// The server's 400 for an appearance patch, as a per-field error. The server names the field in the message
/// (`appearance.<field>: ...`); the field is the key the control was sent for. `None` for any other body.
#[must_use]
pub fn refusal(body: &str) -> Option<SettingError> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    let message = value.get("message")?.as_str()?;
    let (field, _) = message.split_once(':')?;
    field
        .starts_with("appearance.")
        .then(|| SettingError { path: field.to_owned(), message: message.to_owned() })
}

/// The id a `PUT custom-css` or `POST wallpapers` answer carries, `{"id": "..."}`.
#[must_use]
pub fn stored_id(body: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    value.get("id")?.as_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use dirigent_types::custom_css::SanitiseError;

    use super::{CssStatus, css_feedback, css_status, mime_for, precheck, refusal, save_enabled, stored_id};
    use crate::theme::wallpaper::FormError;

    const ALL_KINDS: [SanitiseError; 16] = [
        SanitiseError::TooLarge,
        SanitiseError::NonAscii,
        SanitiseError::Import,
        SanitiseError::Url,
        SanitiseError::Expression,
        SanitiseError::Behavior,
        SanitiseError::Binding,
        SanitiseError::StyleClose,
        SanitiseError::Escape,
        SanitiseError::Comment,
        SanitiseError::AtRule,
        SanitiseError::Brace,
        SanitiseError::Selector,
        SanitiseError::Property,
        SanitiseError::Value,
        SanitiseError::Declaration,
    ];

    /// Acceptance: every refusal kind has its own non-empty message.
    #[test]
    fn every_sanitise_error_has_feedback_text() {
        let texts: Vec<&str> = ALL_KINDS.iter().copied().map(css_feedback).collect();
        assert!(texts.iter().all(|text| !text.is_empty()));
        for (index, text) in texts.iter().enumerate() {
            assert!(!texts[index + 1..].contains(text), "duplicate message for {:?}", ALL_KINDS[index]);
        }
    }

    #[test]
    fn import_feedback_names_the_construct() {
        assert!(css_feedback(SanitiseError::Import).contains("@import"));
    }

    #[test]
    fn live_status_reports_the_first_refusal() {
        assert_eq!(css_status("body { color: red }"), CssStatus::Accepted);
        assert_eq!(css_status("   "), CssStatus::Empty);
        assert_eq!(
            css_status("@import url(https://evil.example/x.css);"),
            CssStatus::Refused(SanitiseError::Import)
        );
    }

    /// Acceptance: Save is disabled while the CSS fails, while empty and while a request runs.
    #[test]
    fn save_is_enabled_only_for_accepted_css_when_idle() {
        assert!(save_enabled(&CssStatus::Accepted, false));
        assert!(!save_enabled(&CssStatus::Accepted, true));
        assert!(!save_enabled(&CssStatus::Empty, false));
        assert!(!save_enabled(&CssStatus::Refused(SanitiseError::Url), false));
    }

    #[test]
    fn upload_precheck_accepts_png_and_refuses_svg_and_big_files() {
        assert_eq!(precheck("photo.PNG", 1024), None);
        assert_eq!(precheck("drawing.svg", 1024), Some("Choose a PNG, JPEG or WebP image."));
        assert_eq!(precheck("big.png", 9 * 1024 * 1024), Some("The file is larger than 8 MB."));
        assert!(matches!(crate::theme::wallpaper::check_form("x.gif", 1), Err(FormError::UnsupportedType)));
    }

    #[test]
    fn mime_follows_the_extension_only() {
        assert_eq!(mime_for("a.jpeg"), Some("image/jpeg"));
        assert_eq!(mime_for("a.webp"), Some("image/webp"));
        assert_eq!(mime_for("a.svg"), None);
        assert_eq!(mime_for("noext"), None);
    }

    /// Acceptance: a server 400 names the field and does not echo the value.
    #[test]
    fn server_400_maps_to_the_named_field() {
        let body = r#"{"code":"bad_request","message":"appearance.text_percent: not an accepted value"}"#;
        let error = refusal(body).expect("mapped");
        assert_eq!(error.path, "appearance.text_percent");
        assert!(!error.message.contains("200"));
    }

    #[test]
    fn other_bodies_map_to_no_field() {
        assert!(refusal(r#"{"code":"bad_request","message":"custom CSS refused: Import"}"#).is_none());
        assert!(refusal("not json").is_none());
    }

    #[test]
    fn stored_id_reads_the_id_field() {
        assert_eq!(stored_id(r#"{"id":"abc"}"#).as_deref(), Some("abc"));
        assert_eq!(stored_id("{}"), None);
    }
}
