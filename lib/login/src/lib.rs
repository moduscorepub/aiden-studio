//! What a fresh login gives the programs an app runs, whoever started the
//! app: a Dock launch has only the system's `PATH`, an agent harness or a
//! devshell leaks its own variables.
//!
//! - [`env`]: the environment programs start from: the basics a login sets for
//!   the user's password-database entry, the session variables worth keeping,
//!   and the `PATH` and XDG base directories the user's interactive login shell
//!   builds (asked for once, with timeouts).
//! - [`omp`]: the user's omp, found on that `PATH` or where it installs, and
//!   run in that environment.
//! - [`home`]: a private, empty home the programs of a headless session run in
//!   instead of the user's, startup files and all (Unix).

#[cfg(native)]
pub mod env;
#[cfg(unix)]
pub mod home;
#[cfg(desktop)]
pub mod omp;
