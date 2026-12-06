//! Office preview: the converted text or HTML from `FILES_OFFICE`, or a note and a download link when there is none.

use dirigent_protocol::api::OfficePreview;

/// What the Office pane shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeView {
    /// Converted text, shown as text nodes. Empty when there is no converted content.
    pub body: String,
    /// Note shown above the download link. Empty when the conversion succeeded.
    pub note: String,
    /// `true` when the download link must be offered. Always `true` without converted content.
    pub download: bool,
}

/// Maps the server's Office answer to the pane. An empty `html_or_text` shows the server's `note` (or a default
/// text when the note is empty too) and always offers the download link.
#[must_use]
pub fn office_view(answer: &OfficePreview) -> OfficeView {
    if answer.html_or_text.trim().is_empty() {
        let note = if answer.note.trim().is_empty() {
            "No preview is available for this document.".to_owned()
        } else {
            answer.note.clone()
        };
        return OfficeView { body: String::new(), note, download: true };
    }
    OfficeView { body: answer.html_or_text.clone(), note: answer.note.clone(), download: true }
}

#[cfg(test)]
mod tests {
    use dirigent_types::FileKind;

    use super::*;

    /// Acceptance test 5: an Office answer with empty output shows its note and a download link.
    #[test]
    fn empty_output_shows_the_note_and_the_download_link() {
        let answer = OfficePreview {
            kind: FileKind::Office,
            html_or_text: String::new(),
            note: "no converter is configured".to_owned(),
        };
        let view = office_view(&answer);
        assert_eq!(view.note, "no converter is configured");
        assert_eq!(view.body, "");
        assert!(view.download);
    }

    #[test]
    fn empty_output_without_note_still_says_something() {
        let answer =
            OfficePreview { kind: FileKind::Office, html_or_text: "  ".to_owned(), note: String::new() };
        assert_ne!(office_view(&answer).note, "");
    }

    #[test]
    fn converted_text_is_kept_and_download_is_offered() {
        let answer =
            OfficePreview { kind: FileKind::Office, html_or_text: "Slide 1".to_owned(), note: String::new() };
        let view = office_view(&answer);
        assert_eq!(view.body, "Slide 1");
        assert_eq!(view.note, "");
        assert!(view.download);
    }
}
