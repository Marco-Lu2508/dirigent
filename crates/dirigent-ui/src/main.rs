//! The Dirigent browser UI: a Leptos application compiled to WebAssembly.
//!
//! Pure logic (Markdown, diffs, state reducer, reconnect backoff) compiles and tests natively. Browser glue lives in
//! the modules that call `web_sys`, `gloo_net` and the DOM.

mod actions;
mod api;
mod app;
mod backoff;
mod code_block;
mod composer;
mod diff;
mod items;
mod markdown;
mod sidebar;
mod socket;
mod state;
mod transcript;
mod windowing;

fn main() {
    leptos::mount::mount_to_body(app::App);
}
