//! The Dirigent server library: configuration, authentication, the event hub, sessions and the HTTP API.
//! The binary lives in `main.rs`. Build the router with [`app::build_app`].

pub mod agents_config;
pub mod api;
pub mod app;
pub mod assets;
pub mod auth;
pub mod cli;
pub mod commands;
pub mod config;
pub mod error;
pub mod guard;
pub mod highlight;
pub mod hub;
pub mod security;
pub mod sessions;
pub mod startup;
pub mod ws;
