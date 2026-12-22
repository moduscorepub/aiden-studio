//! The Aiden app harness: what drives an app ([`aiden_window::App`] plus
//! [`Harness`]) without a person at the keyboard.
//!
//! - [`Session`] runs the app offscreen on a virtual clock, driven by
//!   [`scenario`] commands (`shot`, `serve`); between commands `serve` still
//!   applies background results as they arrive, a frame each.
//! - [`cli::run`] is a harness app's command line: the runtime's
//!   ([`aiden_window::cli`]: window, `register`, `unregister`, `bundle`) plus
//!   `shot`, `serve`, `ctl`, `help dev` and the window's `--control` endpoint;
//!   [`#[app]`](aiden_window::app) emits the `main` calling it for an app
//!   with a world (or the `harness` flag).
//! - The live control hub drives real windows by control lines through their
//!   control channels ([`aiden_window::set_channels`]), from the `--control`
//!   endpoint and from the control sources a document adds
//!   ([`control::add_source`]).
//! - [`dump`] writes the layout dump next to every shot, [`audit`] checks
//!   goldens' accessibility, and recordings film the target document.
//!
//! The control protocol (the same on a headless `serve` and a live window,
//! on a Unix-domain socket or a loopback TCP port) takes one command per
//! line: any scenario command (harness input, the app's extensions' and
//! world commands), plus `dump`, `tree`, `pick`, `state`, `stats`,
//! `layers`, `a11y`, `menus`, `system`, `css`, `perf`, `resize` and `quit`
//! ([`control::Control`]). Each line's first word names the
//! command set that runs it ([`commands`]).
//! Each gets one JSON line back: `{"ok":true,…}` or `{"ok":false,"error":…}`.
#![cfg(native)]
// Unix-domain control sockets on Windows.
#![cfg_attr(windows, feature(windows_unix_domain_sockets))]

mod app;
pub mod audit;
mod capture;
pub mod cli;
pub mod commands;
pub mod compare;
pub mod control;
pub mod dump;
mod help;
mod i18n;
mod live;
mod record;
pub mod scenario;
mod session;
pub mod style;
pub mod synth;
pub mod touch;

pub use app::{Awaiting, CommandError, Companion, Harness, Settle, fixture_root};
pub use help::Help;
pub use session::{Session, Viewport};
pub use aiden_checkout::SourceCrate;
