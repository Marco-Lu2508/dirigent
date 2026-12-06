//! The browser service of Dirigent (P4): Chromium over the `DevTools` protocol, the tab registry, screencast frames,
//! download and host policy, annotations, page shares, takeover and the test kit. PB0 declares the modules empty; the
//! feature tasks fill them in.

mod actions;
pub mod annotate;
pub mod cdp;
pub mod control;
pub mod downloads;
pub mod error;
pub mod launch;
pub mod profile;
pub mod screencast;
pub mod service;
pub mod share;
pub mod ssrf;
pub mod tabs;

pub use error::BrowserError;
pub use launch::{BrowserConfig, Launched};
pub use service::BrowserService;
#[cfg(feature = "testkit")]
pub mod testkit;
