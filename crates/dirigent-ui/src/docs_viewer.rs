//! Mounted by the file viewer when a document is opened; until then nothing in the UI constructs it.
#![allow(dead_code)]
#![allow(clippy::needless_pass_by_value)]

//! Document preview pane (P5 PFP1 viewer): shows the text of a document, its rendered page images and a notice when
//! it contains macros. Macros are never run. The view-model is pure and tested natively; the component compiles only.

use dirigent_types::platform::{DocKind, DocPreview};
use leptos::prelude::*;

/// Notice shown when the file contains macros.
pub const MACRO_NOTICE: &str = "This document contains macros. They are not run in the preview.";

/// What the viewer shows for one preview.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerModel {
    /// Heading naming the kind of document.
    pub heading: &'static str,
    /// Rendered page image URLs, in reading order. Empty when the preview is text only.
    pub pages: Vec<String>,
    /// Extracted text, when there is one.
    pub text: Option<String>,
    /// The macro notice, present only when the document has macros.
    pub macro_notice: Option<&'static str>,
}

/// The viewer model of a preview.
#[must_use]
pub fn viewer_model(doc: &DocPreview) -> ViewerModel {
    ViewerModel {
        heading: heading_for(doc.kind),
        pages: doc.pages.clone(),
        text: doc.text.clone(),
        macro_notice: doc.macros_present.then_some(MACRO_NOTICE),
    }
}

/// The heading of a document kind.
#[must_use]
pub fn heading_for(kind: DocKind) -> &'static str {
    match kind {
        DocKind::Pdf => "PDF document",
        DocKind::Word => "Word document",
        DocKind::Spreadsheet => "Spreadsheet",
        DocKind::Presentation => "Presentation",
    }
}

/// The preview pane. Text goes through the text node, never `inner_html`, so an untrusted document cannot inject markup.
#[component]
pub fn DocsViewer(doc: DocPreview) -> impl IntoView {
    let model = viewer_model(&doc);
    view! {
        <article class="docs-viewer" aria-label=model.heading>
            <h3>{model.heading}</h3>
            {model.macro_notice.map(|text| view! { <p role="alert" class="docs-macro-notice">{text}</p> })}
            {model
                .pages
                .into_iter()
                .enumerate()
                .map(|(index, url)| {
                    view! { <img class="docs-page" src=url alt=format!("Page {}", index + 1) /> }
                })
                .collect_view()}
            {model.text.map(|text| view! { <pre class="docs-text">{text}</pre> })}
        </article>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(kind: DocKind, macros: bool, text: Option<&str>) -> DocPreview {
        DocPreview {
            kind,
            pages: vec!["/p/1.png".to_owned()],
            text: text.map(str::to_owned),
            macros_present: macros,
        }
    }

    #[test]
    fn macro_notice_is_shown_only_when_macros_are_present() {
        assert_eq!(viewer_model(&preview(DocKind::Word, true, None)).macro_notice, Some(MACRO_NOTICE));
        assert!(viewer_model(&preview(DocKind::Word, false, None)).macro_notice.is_none());
    }

    #[test]
    fn viewer_keeps_pages_and_text_in_order() {
        let model = viewer_model(&preview(DocKind::Pdf, false, Some("hello")));
        assert_eq!(model.heading, "PDF document");
        assert_eq!(model.pages, vec!["/p/1.png".to_owned()]);
        assert_eq!(model.text.as_deref(), Some("hello"));
    }
}
