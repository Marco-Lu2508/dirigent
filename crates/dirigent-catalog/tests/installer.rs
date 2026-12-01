//! CAT-11 acceptance tests: installer, resolver, versions, updates and jobs against fakes and a local fixture
//! server. No network, nothing installed outside temp directories.
//! Tests unwrap and expect freely: a failed unwrap is the test failure report.
#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(unix)]

#[path = "installer/jobs_updates.rs"]
mod jobs_updates;
#[path = "installer/lifecycle.rs"]
mod lifecycle;
#[path = "installer/resolving.rs"]
mod resolving;
#[path = "installer/support.rs"]
mod support;
