// Derived from Codeg (Apache-2.0), https://github.com/spacering-net/codeg -- translated to Rust and modified.
//! The conversation's root state blob (`ConversationStateStructure`): the turn list, the turn clocks, the repository
//! and the workspace. Ported from Codeg's `decode_state` and `workspace_path` (cursor.rs 773-851), reduced to the
//! fields Dirigent's summary and transcript use.

use crate::proto::{all_bytes, first_bytes, first_str, first_varint};

/// The fields of the root state that the summary and the turn walk read.
#[derive(Debug, Default)]
pub(super) struct State {
    /// Turn blob ids in order (field 8), as raw bytes.
    pub(super) turns: Vec<Vec<u8>>,
    /// When the conversation started, in milliseconds (field 26).
    pub(super) started_ms: Option<i64>,
    /// Git branch of the tracked repository (field 21, sub-field 2).
    pub(super) git_branch: Option<String>,
    /// Path of the tracked repository (field 21, sub-field 1).
    pub(super) repo_path: Option<String>,
    /// Previous workspace URIs (field 9), in order.
    pub(super) workspace_uris: Vec<String>,
}

impl State {
    /// The workspace path: the tracked repository, else the last workspace URI without its `file://` prefix.
    pub(super) fn workspace_path(&self) -> Option<String> {
        self.repo_path.clone().or_else(|| {
            self.workspace_uris
                .last()
                .map(|uri| uri.strip_prefix("file://").unwrap_or(uri).to_owned())
                .filter(|path| !path.trim().is_empty())
        })
    }
}

/// Decodes a root state blob. Unknown and malformed fields are ignored.
pub(super) fn decode(buf: &[u8]) -> State {
    let (repo_path, git_branch) = first_bytes(buf, 21)
        .map_or((None, None), |tracked| (nonblank(first_str(tracked, 1)), nonblank(first_str(tracked, 2))));
    State {
        turns: all_bytes(buf, 8).map(<[u8]>::to_vec).collect(),
        started_ms: first_varint(buf, 26).and_then(millis),
        git_branch,
        repo_path,
        workspace_uris: all_bytes(buf, 9)
            .filter_map(|bytes| std::str::from_utf8(bytes).ok().map(str::to_owned))
            .collect(),
    }
}

/// A protobuf integer as milliseconds; values past `i64::MAX` are dropped.
pub(super) fn millis(value: u64) -> Option<i64> {
    i64::try_from(value).ok()
}

/// A string that is not blank, unchanged.
fn nonblank(text: Option<&str>) -> Option<String> {
    text.filter(|text| !text.trim().is_empty()).map(str::to_owned)
}
