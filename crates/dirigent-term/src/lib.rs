//! Server-side terminal sessions for Dirigent: PTY spawn, VT emulation, screen-diff frames,
//! environment scrubbing and the working-directory guard.
//!
//! This crate is server-only. It spawns processes and holds PTY file descriptors, so it never
//! compiles into the WebAssembly UI.
//!
//! # Verified `alacritty_terminal` 0.26.0 API (`TERM0b`, read from the crate source)
//!
//! - `Term::new<D: Dimensions>(config: Config, dimensions: &D, event_proxy: T) -> Term<T>`
//! - `Term::resize<S: Dimensions>(&mut self, size: S)`
//! - `Term::damage(&mut self) -> TermDamage<'_>` and `Term::reset_damage(&mut self)`
//! - `Term::grid(&self) -> &Grid<Cell>`, `Term::grid_mut(&mut self) -> &mut Grid<Cell>`
//! - `Term::mode(&self) -> &TermMode`, `Term::cursor_style(&self) -> CursorStyle`
//! - `trait Dimensions { fn total_lines(&self) -> usize; fn screen_lines(&self) -> usize; fn columns(&self) -> usize; }`
//! - `trait EventListener { fn send_event(&self, _event: Event) {} }`
//! - `enum TermDamage<'a> { Full, Partial(TermDamageIterator<'a>) }`
//! - `struct LineDamageBounds { pub line: usize, pub left: usize, pub right: usize }`
//! - `struct Config { pub scrolling_history: usize, pub default_cursor_style: CursorStyle, .. }`
//! - Parser (vte 0.15.0, locked): `alacritty_terminal::vte::ansi::Processor<T: Timeout = StdSyncHandler>`,
//!   `Processor::new() -> Self`, `Processor::advance<H: Handler>(&mut self, handler: &mut H, bytes: &[u8])`.
//!   `impl<T: EventListener> Handler for Term<T>` (vte `ansi::Handler`), so `advance(&mut term, bytes)` drives the grid.
//!
//! Server-only crates: `dirigent-term` (PTY, process signals, `alacritty_terminal`).
//! `dirigent-redact` has no dependencies and is safe for any target.

#![deny(missing_docs)]

pub mod cwd;
pub mod emulator;
pub mod env;
pub mod error;
pub mod frame;
pub mod limits;
pub mod manager;
pub mod scrub;
pub mod session;
pub mod spawn;

pub use error::TermError;
