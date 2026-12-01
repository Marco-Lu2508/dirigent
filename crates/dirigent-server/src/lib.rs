//! The Dirigent server library: configuration, authentication, the event hub, sessions and the HTTP API.
//! The binary lives in `main.rs`. Build the router with [`app::build_app`].

pub mod activity;
pub mod admin;
pub mod agent_events;
pub mod agents_config;
pub mod api;
pub mod app;
pub mod assets;
pub mod attachments;
pub mod auth;
pub mod cli;
pub mod commands;
pub mod config;
pub mod error;
pub mod export_routes;
pub mod exports;
pub mod fork;
pub mod guard;
pub mod highlight;
pub mod history;
pub mod hooks;
pub mod hub;
pub mod lifecycle;
pub mod passthrough;
pub mod projects;
pub mod prompt;
pub mod queue;
pub mod resume;
pub mod scripts;
pub mod security;
pub mod sessions;
pub mod settings;
pub mod startup;
pub mod titles;
pub mod usage;
pub mod ws;
