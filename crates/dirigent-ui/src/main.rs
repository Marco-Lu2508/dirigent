//! The Dirigent browser UI: a Leptos application compiled to WebAssembly.
//!
//! Pure logic (Markdown, diffs, state reducer, reconnect backoff) compiles and tests natively. Browser glue lives in
//! the modules that call `web_sys`, `gloo_net` and the DOM.

mod act_attach;
mod act_fork;
mod act_projects;
mod act_queue;
mod act_sessions;
mod act_settings;
mod actions;
mod admin;
mod agent_note;
mod agents;
mod api;
mod app;
mod ask_state;
mod attach;
mod backoff;
mod bootstrap_logic;
mod browser;
mod canvas;
mod capabilities;
mod chat;
mod checkpoints;
mod code_block;
mod compaction;
mod composer;
mod composer_drafts_logic;
mod composer_input;
mod context;
mod controls;
mod delegation;
mod desktop;
mod docs_viewer;
mod editor;
mod files;
mod forge;
mod fork_banner;
mod git;
mod halt_banner;
mod history;
mod i18n;
mod items;
mod layout;
mod logs;
mod markdown;
mod message_actions;
mod orch_events;
mod orch_ui;
mod palette;
mod panel_activity;
mod panel_projects;
mod panel_settings;
mod panels;
mod personal;
mod question;
mod queue_view;
mod roster;
mod run_view;
mod schedules;
mod search;
mod session_controls;
mod session_extras;
mod session_extras_logic;
mod settings;
mod shortcut_recorder;
mod sidebar;
mod sidebar_sessions;
mod socket;
mod state;
mod tasks;
mod terminal;
mod theme;
mod transcript;
mod usage;
mod user_message;
mod voice;
mod wb_chrome;
mod wb_icons;
mod wb_inspector;
mod wb_search;
mod wb_sidebar;
mod wb_state;
mod wb_welcome;
mod windowing;

fn main() {
    // A panic in the browser ends as a bare `RuntimeError: unreachable` with no message. The hook writes the message and
    // the source location to the console first, so a user's bug report says where it broke.
    std::panic::set_hook(Box::new(|info| {
        web_sys::console::error_1(&format!("dirigent-ui panic: {info}").into());
    }));
    leptos::mount::mount_to_body(app::App);
}
