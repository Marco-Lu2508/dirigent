//! Acceptance tests of P1-PRT6, the Prime driver, against the fake Prime daemon (`dirigent-fake-prime`). No real
//! Prime install and no `~/.prime` data are touched: the fake listens on a socket in its own temporary directory.

#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "prime_driver/basics.rs"]
mod basics;
#[path = "prime_driver/extras.rs"]
mod extras;
#[path = "prime_driver/load.rs"]
mod load;
#[path = "prime_driver/recovery.rs"]
mod recovery;
#[path = "prime_driver/support.rs"]
mod support;
