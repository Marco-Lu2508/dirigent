//! The editor view: a keyed, windowed list of rows and a hidden textarea for input and IME.
//!
//! The logic lives in `viewport` (visible range, row keys, line text) and `input` (textarea diff, IME reducer,
//! read-only gate); both are tested natively. `view` is the Leptos component that calls them. The component is not
//! mounted by the app yet (the panel comes in ED21), so the items have no caller in the native build.

// No caller until the panel mounts `EditorView` (ED21); the native tests still exercise every item.
#![allow(dead_code)]

pub mod cursors;
pub mod find_bar;
pub mod gutter;
pub mod input;
pub mod keys;
#[cfg(any(test, feature = "perf"))]
pub mod perf;
pub mod selection;
mod view;
pub mod viewport;

// The panel (ED21) is the first caller; the DOM test file re-exports it through `#[path]` as well.
#[allow(unused_imports)]
pub use view::EditorView;
