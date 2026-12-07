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
mod browser;
mod canvas;
mod capabilities;
mod chat;
mod code_block;
mod compaction;
mod composer;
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
mod windowing;

fn main() {
    leptos::mount::mount_to_body(app::App);
}
