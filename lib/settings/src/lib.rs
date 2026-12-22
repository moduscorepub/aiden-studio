//! Settings structs declared once per setting.
//!
//! [`settings`] reads each field of a settings struct (its doc comment, its
//! `= default` and its `#[side(…)]`) and writes the struct's `Default` and its
//! [`Schema`]: the documentation and the [`Side`] of the setting at a dotted
//! path, without a parallel per-key list to keep in step.
//!
//! ```ignore
//! #![feature(default_field_values)]
//!
//! use aiden_settings::{Schema, settings};
//!
//! #[settings]
//! #[derive(Clone, Debug, Serialize, Deserialize)]
//! #[serde(default)]
//! pub struct Settings {
//! 	/// The window's font size (px).
//! 	pub font_size: u16 = 14,
//! 	/// The shell this machine's panes run.
//! 	#[side(host)]
//! 	pub shell:     String = String::from("/bin/zsh"),
//! 	/// The text cursor.
//! 	#[section]
//! 	pub cursor:    CursorSettings,
//! }
//!
//! assert_eq!(Settings::default().font_size, 14);
//! assert_eq!(Settings::doc(&["font_size"]), Some("The window's font size (px)."));
//! assert_eq!(Settings::side(&["shell"]), Some(Side::HOST));
//! ```

use std::ops::BitOr;

pub use aiden_macros::settings;

/// Which machine a setting applies on when a window shows the panes of a
/// remote host: the window's, the host's, or each machine its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Side {
	host:   bool,
	viewer: bool,
}

impl Side {
	/// Each machine, its own value.
	pub const BOTH: Self = Self { host: true, viewer: true };
	/// The machine running the programs.
	pub const HOST: Self = Self { host: true, viewer: false };
	/// The window's machine.
	pub const VIEWER: Self = Self { host: false, viewer: true };

	/// Whether a host applies its own value.
	pub const fn host(self) -> bool {
		self.host
	}

	/// Whether the window's value applies.
	pub const fn viewer(self) -> bool {
		self.viewer
	}
}

impl BitOr for Side {
	type Output = Self;

	fn bitor(self, other: Self) -> Self {
		Self { host: self.host || other.host, viewer: self.viewer || other.viewer }
	}
}

/// What a [`settings`] struct says about the setting at `path`: a field's
/// name, then the keys inside it.
pub trait Schema {
	/// The doc comment of the field at `path`; `None` for a name the struct
	/// lacks.
	fn doc(path: &[&str]) -> Option<&'static str>;

	/// The [`Side`] of the setting at `path`. A section (`path` naming a
	/// `#[section]` field, or empty for the struct itself) answers the side
	/// all its settings share; `None` when they differ, or for a name the
	/// struct lacks.
	fn side(path: &[&str]) -> Option<Side>;
}
