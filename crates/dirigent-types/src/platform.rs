//! Platform contracts of P5 (plan `docs/plans/P5-platform.md`, tasks PFP0): document previews, backup and restore,
//! boot and update status, and project scaffolding. These are wire types only; the services that fill them live in
//! the server crates. Every type is serde-serialisable and is listed in `docs/adr/0004-document-preview.md` or in the
//! P5 design file.

use serde::{Deserialize, Serialize};

/// The kind of a document that can be previewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocKind {
    /// A PDF file, shown page by page.
    Pdf,
    /// A word-processing document (docx, odt).
    Word,
    /// A spreadsheet (xlsx, ods).
    Spreadsheet,
    /// A presentation (pptx, odp).
    Presentation,
}

/// The result of previewing one document. `pages` holds URLs of rendered pages, `text` the extracted text when there
/// is one, and `macros_present` tells the UI that the file contains macros, which are never run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocPreview {
    /// What kind of document this is.
    pub kind: DocKind,
    /// URLs of the rendered pages, in reading order. Empty when the document is shown as text only.
    pub pages: Vec<String>,
    /// Extracted plain text, when the converter produced it.
    pub text: Option<String>,
    /// `true` when the document contains macros. The preview never executes them.
    pub macros_present: bool,
}

/// A part of the data directory that a backup can include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupScope {
    /// The settings document.
    Settings,
    /// The project list and project-level state.
    Projects,
    /// Tasks and their run history.
    Tasks,
}

/// The outcome of writing a backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupReport {
    /// Path of the written backup file on the server.
    pub path: String,
    /// Size of the backup file in bytes.
    pub bytes: u64,
    /// Lowercase hex SHA-256 of the backup file.
    pub sha256: String,
}

/// A restore that has been planned but not applied. The user reviews the plan, then applies it by `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePlan {
    /// Identifier the apply step refers to.
    pub id: String,
    /// The scopes the backup holds and the plan would restore.
    pub scopes: Vec<BackupScope>,
    /// Size of the backup file in bytes.
    pub bytes: u64,
}

/// How this Dirigent instance was installed. Decides which update path is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallType {
    /// Running from the official container image.
    Container,
    /// Running from a release binary.
    Binary,
    /// Installed through a package manager.
    Package,
    /// Built from source in a checkout.
    Source,
    /// The install type cannot be determined.
    Unknown,
}

/// The update state shown in the settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStatus {
    /// The running version.
    pub current: String,
    /// The newest version on the configured channel, or `None` when no check has run yet.
    pub latest: Option<String>,
    /// The version the user pinned, if any. An update never moves past a pin.
    pub pinned: Option<String>,
    /// `true` when the release carries a verified signature.
    pub signed: bool,
}

/// A project template that scaffolding can create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaffoldTemplate {
    /// Stable identifier sent back in a scaffold request.
    pub id: String,
    /// Name shown in the template picker.
    pub name: String,
    /// One-line description shown under the name.
    pub description: String,
}
