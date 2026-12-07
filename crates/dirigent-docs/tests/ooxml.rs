//! OOXML acceptance tests. Fixtures are generated in code with the zip crate; nothing is read from disk.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::io::{Cursor, Write};

use dirigent_docs::{DocsError, Tools, preview};
use dirigent_types::platform::DocKind;
use zip::write::SimpleFileOptions;

/// Builds a ZIP archive holding `entries`, each deflated.
fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        writer.start_file(*name, options).expect("start entry");
        writer.write_all(data).expect("write entry");
    }
    writer.finish().expect("finish archive").into_inner()
}

/// A minimal DOCX: one paragraph with the text `hello dirigent`.
fn docx_one_paragraph() -> Vec<u8> {
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
<w:body><w:p><w:r><w:t>hello dirigent</w:t></w:r></w:p></w:body></w:document>"#;
    zip_of(&[("[Content_Types].xml", b"<Types/>".to_vec()), ("word/document.xml", document.to_vec())])
}

#[test]
fn ooxml_docx_text_and_no_macros() {
    let got = preview(&docx_one_paragraph(), "docx", &Tools::none()).expect("docx preview");
    assert_eq!(got.kind, DocKind::Word);
    assert_eq!(got.text.as_deref(), Some("hello dirigent"));
    assert!(!got.macros_present);
}

#[test]
fn ooxml_macro_part_is_reported_not_read() {
    let bytes = zip_of(&[
        (
            "word/document.xml",
            b"<w:document xmlns:w=\"x\"><w:body><w:p><w:r><w:t>a</w:t></w:r></w:p></w:body></w:document>"
                .to_vec(),
        ),
        ("word/vbaProject.bin", vec![0xFF; 16]),
    ]);
    let got = preview(&bytes, "docx", &Tools::none()).expect("docx with macros");
    assert!(got.macros_present);
    assert_eq!(got.text.as_deref(), Some("a"));
}

#[test]
fn ooxml_traversal_entry_is_refused() {
    let bytes = zip_of(&[("../evil", b"x".to_vec()), ("word/document.xml", b"<w/>".to_vec())]);
    assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::UnsafeEntry));
}

#[test]
fn ooxml_absolute_and_backslash_names_are_refused() {
    for name in ["/etc/passwd", "word\\document.xml", "C:evil"] {
        let bytes = zip_of(&[(name, b"x".to_vec())]);
        assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::UnsafeEntry), "name {name}");
    }
}

#[test]
fn ooxml_symlink_entry_is_refused() {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    writer.add_symlink("word/document.xml", "/etc/passwd", options).expect("add link");
    let bytes = writer.finish().expect("finish").into_inner();
    assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::UnsafeEntry));
}

#[test]
fn ooxml_zip_bomb_is_refused() {
    let zeros = vec![0u8; 8 * 1024 * 1024];
    let bytes = zip_of(&[("word/document.xml", zeros)]);
    assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::ZipBomb));
}

#[test]
fn ooxml_entry_count_is_capped() {
    let entries: Vec<(String, Vec<u8>)> = (0..1001).map(|i| (format!("f{i}.txt"), Vec::new())).collect();
    let refs: Vec<(&str, Vec<u8>)> = entries.iter().map(|(n, d)| (n.as_str(), d.clone())).collect();
    let bytes = zip_of(&refs);
    assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::TooManyEntries));
}

#[test]
fn ooxml_dtd_entity_payload_is_refused() {
    let document = br#"<?xml version="1.0"?>
<!DOCTYPE w [<!ENTITY boom "AAAAAAAAAA">]>
<w:document xmlns:w="x"><w:body><w:p><w:r><w:t>&boom;&boom;</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = zip_of(&[("word/document.xml", document.to_vec())]);
    assert_eq!(preview(&bytes, "docx", &Tools::none()), Err(DocsError::DtdRefused));
}

#[test]
fn ooxml_truncated_archive_is_typed_error() {
    let full = docx_one_paragraph();
    for cut in [0, 4, full.len() / 2, full.len() - 3] {
        let got = preview(&full[..cut], "docx", &Tools::none());
        assert!(got.is_err(), "cut at {cut} must not preview");
    }
}

#[test]
fn ooxml_sixty_megabyte_input_is_too_large_before_parsing() {
    let big = vec![0u8; 60 * 1024 * 1024];
    assert_eq!(preview(&big, "docx", &Tools::none()), Err(DocsError::TooLarge));
}

#[test]
fn ooxml_spreadsheet_and_slides_text() {
    let sheet = zip_of(&[
        ("xl/workbook.xml", b"<workbook/>".to_vec()),
        ("xl/sharedStrings.xml", b"<sst><si><t>cell one</t></si><si><t>cell two</t></si></sst>".to_vec()),
    ]);
    let got = preview(&sheet, "xlsx", &Tools::none()).expect("xlsx");
    assert_eq!(got.kind, DocKind::Spreadsheet);
    assert_eq!(got.text.as_deref(), Some("cell one\ncell two"));

    let deck = zip_of(&[
        ("ppt/presentation.xml", b"<p/>".to_vec()),
        ("ppt/slides/slide10.xml", b"<p><a><t>ten</t></a></p>".to_vec()),
        ("ppt/slides/slide2.xml", b"<p><a><t>two</t></a></p>".to_vec()),
    ]);
    let got = preview(&deck, "pptx", &Tools::none()).expect("pptx");
    assert_eq!(got.kind, DocKind::Presentation);
    assert_eq!(got.text.as_deref(), Some("two\nten"));
}
