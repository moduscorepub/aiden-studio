//! Package manifests and lockfiles of npm and Cargo.
//!
//! [`npm::Manifest`] and [`cargo::Manifest`] read `package.json` and
//! `Cargo.toml` into what a form shows (identity, scripts, features,
//! dependencies by kind). [`lock::Lock`] reads every common lockfile into
//! one package graph that answers what changed between two versions
//! ([`lock::diff`]), why a package is there ([`lock::Lock::why`]) and which
//! are locked at several versions ([`lock::Lock::duplicates`]).
//! [`npm::Spec`] reads a dependency value in every syntax npm, pnpm, Yarn
//! and Bun take. [`workspace::Workspace`] finds the workspace a package is
//! in, its members and npm catalogs; [`lock::Lock::fit`] fits a lockfile
//! to it. [`semver`] matches npm ranges and Cargo requirements;
//! [`registry`] asks npm and crates.io for releases through
//! [`aiden_data::net`]'s cache.

pub mod cargo;
pub mod just;
pub mod lock;
pub mod npm;
pub mod registry;
pub mod semver;
pub mod workspace;
mod yaml;

/// A package ecosystem.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ecosystem {
	/// npm packages (npm, Bun, pnpm, Yarn).
	Npm,
	/// Rust crates.
	Cargo,
}

/// JSON with comments and trailing commas (`package.json` as editors allow
/// it, `bun.lock`) as a value, members in file order.
fn jsonc(text: &str) -> Result<serde_json::Value, Error> {
	let tree = aiden_data::parse(aiden_data::Format::Jsonc, text);
	match tree.errors.first() {
		Some(error) => Err(Error::Syntax(error.message.clone())),
		None => Ok(tree.to_json(aiden_data::NodeId::ROOT)),
	}
}

/// Why a manifest or lockfile cannot be read.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
	/// The text does not parse.
	#[error("{0}")]
	Syntax(String),
	/// A file name this crate does not read.
	#[error("not a lockfile this reads: {0}")]
	Unknown(String),
}
