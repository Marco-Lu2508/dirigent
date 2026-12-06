//! JSON mapping of Forgejo responses. Forgejo is a Gitea fork with the same v1 API, and the fixtures in
//! `tests/fixtures/forgejo` show the same state values, commit-status states and merge answers as Gitea. So there is
//! no divergence to override yet: this module re-exports the Gitea mapper. When a Forgejo fixture differs, the override
//! goes here and stays local to the Forgejo adapter (D6).

pub use crate::gitea::map::{check_state, checks, head_sha, issue, issues, merge, merge_method, pull, pulls};
