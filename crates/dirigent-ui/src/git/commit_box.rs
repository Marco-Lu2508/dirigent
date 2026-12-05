//! The commit box of the Changes tab: message, amend and sign-off, generate and commit. The pure rules are in `vm`;
//! the component is in `view`.

mod view;
mod vm;

pub(crate) use view::CommitBox;
