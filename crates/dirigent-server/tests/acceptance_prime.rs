//! Acceptance tests of P1-PRT7: the server and store wiring of the Prime agent, against the fake Prime daemon
//! (`dirigent-fake-prime`). Each server runs on its own runtime so a restart ends every task of the old one; the
//! fake keeps running across restarts. No real Prime install is touched.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::doc_markdown)]

mod support;

#[path = "acceptance_prime/exports_roster.rs"]
mod exports_roster;
#[path = "acceptance_prime/rig.rs"]
mod rig;
#[path = "acceptance_prime/sessions.rs"]
mod sessions;
