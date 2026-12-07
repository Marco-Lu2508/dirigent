//! Computer use for Dirigent (P5 PFM1): the sandbox gate, the Xvfb supervisor and the JPEG frame capture of the
//! virtual desktop. Nothing here starts without the gate: [`Supervisor::start`] refuses with
//! [`DesktopError::NotSandboxed`] or [`DesktopError::Disabled`] before it spawns a process or touches a directory.
//!
//! Capture uses the pure-Rust `x11rb` connection with plain `GetImage`; the shared-memory path needs unsafe code,
//! which the workspace forbids. See `docs/features/computer-use.md`.

pub mod capture;
pub mod error;
pub mod input;
pub mod jpeg;
pub mod sandbox;
pub mod supervisor;
pub mod xtest;
pub mod xvfb;

pub use capture::{FrameSource, RawFrame, SourceFactory, X11Source};
pub use error::DesktopError;
pub use sandbox::{Gate, is_sandboxed};
pub use supervisor::{FrameSink, Status, Supervisor, SupervisorConfig};
pub use xtest::{InputFactory, SinkCache, X11XTestSink};
