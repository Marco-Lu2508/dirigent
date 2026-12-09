//! Compact inline SVG icon primitives shared across the workbench chrome and rails.

use leptos::prelude::*;

/// Renders a crisp 16×16 (or `size`×`size`) stroke icon from an SVG path list.
#[must_use]
pub fn icon(paths: &'static str, size: u8) -> impl IntoView {
    let px = size.to_string();
    view! {
        <svg
            class="wb-ico"
            width=px.clone()
            height=px
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
            inner_html=paths
        ></svg>
    }
}

pub const BRAND: &str =
    r#"<path d="M4 18L20 6"/><circle cx="19" cy="7" r="2"/><path d="M5 9h5"/><path d="M13 17h6"/>"#;
pub const SIDEBAR: &str = r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/>"#;
pub const PANEL_RIGHT: &str = r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/>"#;
pub const SEARCH: &str = r#"<circle cx="11" cy="11" r="8"/><path d="m21 21-4.3-4.3"/>"#;
pub const PLUS: &str = r#"<path d="M12 5v14"/><path d="M5 12h14"/>"#;
pub const EDIT_NEW: &str = r#"<path d="M12 20h9"/><path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L7 19l-4 1 1-4Z"/>"#;
pub const TERMINAL: &str = r#"<polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/>"#;
pub const SETTINGS: &str = r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33h.09a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82v.09a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1Z"/>"#;
pub const ZAP: &str = r#"<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>"#;
pub const CHECK_SQ: &str = r#"<rect x="3" y="3" width="18" height="18" rx="3"/><path d="m9 12 2 2 4-4"/>"#;
pub const GIT_BRANCH: &str = r#"<line x1="6" x2="6" y1="3" y2="15"/><circle cx="18" cy="6" r="3"/><circle cx="6" cy="18" r="3"/><path d="M18 9a9 9 0 0 1-9 9"/>"#;
pub const CANVAS: &str = r#"<rect x="3" y="3" width="8" height="8" rx="1.5"/><rect x="13" y="13" width="8" height="8" rx="1.5"/><path d="M11 7h4a2 2 0 0 1 2 2v4"/>"#;
pub const FORGE: &str = r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v4"/><path d="M12 18v4"/><path d="m4.9 4.9 2.8 2.8"/><path d="m16.3 16.3 2.8 2.8"/><path d="M2 12h4"/><path d="M18 12h4"/><path d="m4.9 19.1 2.8-2.8"/><path d="m16.3 7.7 2.8-2.8"/>"#;
pub const BOT: &str = r#"<rect x="3" y="11" width="18" height="10" rx="2"/><circle cx="12" cy="5" r="2"/><path d="M12 7v4"/><path d="M8 16h.01"/><path d="M16 16h.01"/>"#;
pub const FOLDER: &str =
    r#"<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z"/>"#;
pub const DETAILS: &str = r#"<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z"/><path d="M14 2v6h6"/><path d="M16 13H8"/><path d="M16 17H8"/>"#;
pub const FILES: &str =
    r#"<path d="M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7Z"/><path d="M14 2v5h5"/>"#;
pub const LOGS: &str = r#"<path d="M4 6h16"/><path d="M4 12h16"/><path d="M4 18h10"/>"#;
pub const CHART: &str = r#"<path d="M3 3v18h18"/><path d="m19 9-5 5-4-4-3 3"/>"#;
pub const LAYOUT: &str =
    r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18"/><path d="M12 9v12"/>"#;
pub const CHEVRON_R: &str = r#"<path d="m9 18 6-6-6-6"/>"#;
pub const CLOSE: &str = r#"<path d="M18 6 6 18"/><path d="m6 6 12 12"/>"#;
pub const SEND: &str = r#"<path d="m22 2-7 20-4-9-9-4Z"/><path d="M22 2 11 13"/>"#;
pub const EYE: &str =
    r#"<path d="M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z"/><circle cx="12" cy="12" r="3"/>"#;
pub const COPY: &str = r#"<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>"#;
pub const CHECK: &str = r#"<path d="M20 6 9 17l-5-5"/>"#;
pub const LOCATE: &str = r#"<circle cx="12" cy="12" r="3"/><path d="M12 2v4"/><path d="M12 18v4"/><path d="M2 12h4"/><path d="M18 12h4"/>"#;
pub const COLLAPSE_ALL: &str = r#"<path d="m7 20 5-5 5 5"/><path d="m7 4 5 5 5-5"/>"#;
pub const EXPAND_ALL: &str = r#"<path d="m7 15 5 5 5-5"/><path d="m7 9 5-5 5 5"/>"#;
pub const SPARK: &str = r#"<path d="M12 3v3"/><path d="M12 18v3"/><path d="m4.9 4.9 2.1 2.1"/><path d="m17 17 2.1 2.1"/><path d="M3 12h3"/><path d="M18 12h3"/><path d="m4.9 19.1 2.1-2.1"/><path d="m17 7 2.1-2.1"/>"#;
pub const HISTORY: &str =
    r#"<path d="M3 12a9 9 0 1 0 3-6.7L3 8"/><path d="M3 3v5h5"/><path d="M12 7v5l3 2"/>"#;
pub const BELL: &str =
    r#"<path d="M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9"/><path d="M10.3 21a1.94 1.94 0 0 0 3.4 0"/>"#;
pub const LIGHTBULB: &str = r#"<path d="M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5"/><path d="M9 18h6"/><path d="M10 22h4"/>"#;
