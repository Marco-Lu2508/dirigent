//! Pure logic of the forge pane (P4 PI13): the account draft, list filter and pager, the virtual window, the merge dialog
//! and the to-task body. No DOM here; `tests/forge_ui.rs` runs it natively.

use dirigent_protocol::api::{ForgeMergeRequest, ForgeToTaskRequest};
use dirigent_types::{
    ForgeConfig, ForgeId, ForgeItemKind, ForgeKind, ForgeRef, ItemState, MergeMethod, ProjectId,
};
use serde::Serialize;

/// Lists with more rows than this are virtualised.
pub const VIRTUAL_THRESHOLD: usize = 200;
/// Rows shown per page of a list.
pub const PAGE_SIZE: usize = 50;
/// Rows rendered above and below the viewport.
pub const OVERSCAN: usize = 5;
/// Page cap given to a new forge account.
pub const DEFAULT_MAX_PAGES: u32 = 10;

/// Which items a list shows. `Closed` includes merged pull requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StateFilter {
    /// Open items only.
    #[default]
    Open,
    /// Closed or merged items.
    Closed,
    /// Every item.
    All,
}

impl StateFilter {
    /// Whether an item in `state` passes the filter.
    #[must_use]
    pub fn matches(self, state: ItemState) -> bool {
        match self {
            Self::Open => state == ItemState::Open,
            Self::Closed => state != ItemState::Open,
            Self::All => true,
        }
    }
}

/// Client-side pager over a list: the page shown, clamped into range by every query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pager {
    page: usize,
}

impl Pager {
    /// Number of pages of `total` rows; an empty list has one page.
    #[must_use]
    pub fn page_count(total: usize) -> usize {
        total.div_ceil(PAGE_SIZE).max(1)
    }

    /// The page shown (zero based).
    #[must_use]
    pub fn page(self) -> usize {
        self.page
    }

    /// Bounds `start..end` of the shown page within `total` rows.
    #[must_use]
    pub fn bounds(self, total: usize) -> (usize, usize) {
        let page = self.page.min(Self::page_count(total) - 1);
        let start = (page * PAGE_SIZE).min(total);
        (start, (start + PAGE_SIZE).min(total))
    }

    /// Moves to the next page when there is one.
    pub fn next(&mut self, total: usize) {
        if self.page + 1 < Self::page_count(total) {
            self.page += 1;
        }
    }

    /// Moves to the previous page when there is one.
    pub fn prev(&mut self) {
        self.page = self.page.saturating_sub(1);
    }

    /// Goes back to the first page (after a filter or repository change).
    pub fn reset(&mut self) {
        self.page = 0;
    }
}

/// Rows `first..end` to render for a scrolled list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// First rendered row.
    pub first: usize,
    /// One past the last rendered row.
    pub end: usize,
}

/// Whether a list of `total` rows is virtualised.
#[must_use]
pub fn is_virtual(total: usize) -> bool {
    total > VIRTUAL_THRESHOLD
}

/// Rows of a list of `total` rows to render for a viewport `viewport_px` high, scrolled `scroll_px` down, with rows of
/// `row_px`. The viewport's rows plus `OVERSCAN` on each side are rendered. A zero row height renders nothing.
#[must_use]
pub fn window(total: usize, scroll_px: usize, row_px: usize, viewport_px: usize) -> Window {
    if total == 0 || row_px == 0 {
        return Window { first: 0, end: 0 };
    }
    let top = scroll_px / row_px;
    let visible = viewport_px.div_ceil(row_px);
    Window { first: top.saturating_sub(OVERSCAN).min(total), end: (top + visible + OVERSCAN).min(total) }
}

/// The add form of a forge account. The token is not part of it: it has its own write-only field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountDraft {
    /// Kind of forge.
    pub kind: ForgeKind,
    /// Identifier of the forge (checked by `ForgeId`).
    pub id: String,
    /// Base URL, `http://` or `https://`.
    pub base_url: String,
    /// Comma-separated host names allowed to resolve to private addresses.
    pub allow_private_hosts: String,
    /// Allows `http://` to loopback addresses.
    pub allow_insecure_loopback: bool,
}

impl Default for AccountDraft {
    fn default() -> Self {
        Self {
            kind: ForgeKind::GitHub,
            id: String::new(),
            base_url: String::new(),
            allow_private_hosts: String::new(),
            allow_insecure_loopback: false,
        }
    }
}

/// Why an account draft cannot be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormError {
    /// The identifier is not 1 to 32 characters of `a-z`, `0-9` and `-`.
    Id,
    /// The base URL does not start with `http://` or `https://`.
    BaseUrl,
}

impl AccountDraft {
    /// Builds the configuration to send. The server validates the rest; this only rejects what the form can check.
    ///
    /// # Errors
    ///
    /// Returns [`FormError`] for an invalid identifier or base URL.
    pub fn build(&self) -> Result<ForgeConfig, FormError> {
        let id = ForgeId::parse(self.id.trim()).map_err(|_| FormError::Id)?;
        let base_url = self.base_url.trim();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) || base_url.len() < 10 {
            return Err(FormError::BaseUrl);
        }
        let allow_private_hosts = self
            .allow_private_hosts
            .split(',')
            .map(str::trim)
            .filter(|host| !host.is_empty())
            .map(str::to_owned)
            .collect();
        Ok(ForgeConfig {
            id,
            kind: self.kind,
            base_url: base_url.to_owned(),
            allow_private_hosts,
            allow_insecure_loopback: self.allow_insecure_loopback,
            max_pages: DEFAULT_MAX_PAGES,
            has_token: false,
        })
    }
}

/// The wire value of a forge kind, as the form's select uses it.
#[must_use]
pub fn kind_value(kind: ForgeKind) -> &'static str {
    match kind {
        ForgeKind::GitHub => "git_hub",
        ForgeKind::GitLab => "git_lab",
        ForgeKind::Gitea => "gitea",
        ForgeKind::Forgejo => "forgejo",
    }
}

/// Parses the select's value back into a forge kind; `None` for an unknown value.
#[must_use]
pub fn kind_from_value(value: &str) -> Option<ForgeKind> {
    [ForgeKind::GitHub, ForgeKind::GitLab, ForgeKind::Gitea, ForgeKind::Forgejo]
        .into_iter()
        .find(|kind| kind_value(*kind) == value)
}

/// Takes the token out of its field for a submit. The field is always cleared; `None` when it held nothing.
pub fn submit_token(field: &mut String) -> Option<String> {
    let token = std::mem::take(field);
    (!token.is_empty()).then_some(token)
}

/// Body of the merge route: the protocol request plus the explicit `confirm` flag the server's guard requires.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MergeBody {
    /// The pull request and the merge method.
    #[serde(flatten)]
    pub request: ForgeMergeRequest,
    /// Always true: the body is only built after the confirm box is set.
    pub confirm: bool,
}

/// The merge dialog. A merge is built only when the confirm box is set; one click on Merge never sends a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeDialog {
    /// The pull request, when the dialog is open.
    pub item: Option<ForgeRef>,
    /// Title of the pull request, shown in the dialog as text.
    pub title: String,
    /// Chosen merge method.
    pub method: MergeMethod,
    /// True when the user ticked the confirm box.
    pub confirmed: bool,
}

impl Default for MergeDialog {
    fn default() -> Self {
        Self { item: None, title: String::new(), method: MergeMethod::Merge, confirmed: false }
    }
}

impl MergeDialog {
    /// Opens the dialog for a pull request, with the default method and the confirm box cleared.
    pub fn open(&mut self, item: ForgeRef, title: String) {
        *self = Self { item: Some(item), title, ..Self::default() };
    }

    /// Closes the dialog and forgets its choices.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// The body to send, or `None` when there is no pull request or the confirm box is not set.
    #[must_use]
    pub fn body(&self) -> Option<MergeBody> {
        let item = self.item.clone()?;
        if !self.confirmed || item.kind != ForgeItemKind::Pull {
            return None;
        }
        Some(MergeBody { request: ForgeMergeRequest { item, method: self.method }, confirm: true })
    }
}

/// The body of the make-a-task route.
#[must_use]
pub fn to_task_body(item: ForgeRef, project_id: ProjectId) -> ForgeToTaskRequest {
    ForgeToTaskRequest { item, project_id }
}

/// Text of an item's source chip: `owner/repo#number`. Built from fields the server sent, shown as text only.
#[must_use]
pub fn item_chip(item: &ForgeRef) -> String {
    format!("{}/{}#{}", item.owner, item.repo, item.number)
}
