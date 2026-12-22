//! A prompt's design in parts the user picks one by one.
//!
//! The parts: the colors ([`Palette`]), whether segments are blocks or
//! colored text ([`Fill`]), the blocks' [`PromptShape`], a [`Frame`] with
//! or without its line ends, the [`Gap`] between the bar's sides, the
//! [`PromptChar`], the [`Separator`]s between text segments, the
//! [`GitFormat`] and [`DirFormat`], icons, a blank line before each prompt,
//! the [`Clock`], the segments ([`Layout`]) and whether past bars collapse.
//!
//! Every preset style is a bundle of parts ([`PromptStyle::parts`]); the
//! user's picks ([`Parts`], each `None` for the preset's) overlay it
//! ([`PromptConfig::resolve`]), and one renderer draws the result. Parts
//! don't apply to [`PromptStyle::Imported`] (zsh drawing the user's own
//! powerlevel10k configuration).
//!
//! Every choice is stored by name ([`Palette::name`], …); a name this
//! version doesn't know reads as `None` (the preset's choice), so a newer
//! peer's settings never fail to load.

mod palettes;

use std::borrow::Cow;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use aiden_color::Rgb8;
use aiden_settings::settings;

pub use self::palettes::{colors, aiden_tinted};
use super::{
	PromptShape, PromptStyle,
	model::{Layout, PromptConfig},
};
use crate::cell::Color;

/// Declares a part's options: a plain enum with its picker order
/// (`ALL`), stored names and sentence-case titles.
macro_rules! choice {
	(
		$(#[$meta:meta])*
		$name:ident {
			$($(#[$vmeta:meta])* $variant:ident = $stored:literal, $title:literal;)+
		}
	) => {
		$(#[$meta])*
		#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
		pub enum $name {
			$($(#[$vmeta])* $variant,)+
		}

		impl $name {
			/// Every option, in pickers' order.
			pub const ALL: &'static [Self] = &[$(Self::$variant),+];

			/// The name it is stored by.
			#[must_use]
			pub const fn name(self) -> &'static str {
				match self {
					$(Self::$variant => $stored,)+
				}
			}

			/// The option stored as `name` ([`Self::name`]).
			#[must_use]
			pub fn parse(name: &str) -> Option<Self> {
				Self::ALL.iter().copied().find(|option| option.name() == name)
			}

			/// Its label in pickers, in sentence case.
			#[must_use]
			pub fn title(self) -> Cow<'static, str> {
				match self {
					$(Self::$variant => aiden_i18n::tr!($title),)+
				}
			}
		}

		impl Named for $name {
			fn stored(&self) -> Cow<'_, str> {
				Cow::Borrowed(self.name())
			}

			fn from_stored(name: &str) -> Option<Self> {
				Self::parse(name)
			}
		}

		impl Serialize for $name {
			fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
				serializer.serialize_str(self.name())
			}
		}

		impl<'de> Deserialize<'de> for $name {
			/// By [`Self::name`]; an unknown name is an error (a part
			/// [`Parts`] holds reads as `None` instead).
			fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
				let name = String::deserialize(deserializer)?;
				Self::parse(&name)
					.ok_or_else(|| serde::de::Error::unknown_variant(&name, &[$($stored),+]))
			}
		}
	};
}

choice! {
	/// The colors every role ([`Role`]) is drawn in, each with a light and a
	/// dark variant that follows the terminal's background.
	Palette {
		/// The terminal's own ANSI colors: follows the theme.
		Aiden = "aiden", "prompt_picker.aiden";
		/// powerlevel10k's classic: blocks on dark gray.
		Classic = "classic", "prompt_picker.classic";
		/// powerlevel10k's rainbow: a color per segment.
		Rainbow = "rainbow", "prompt_picker.rainbow";
		/// powerlevel10k's lean.
		Lean = "lean", "prompt_picker.lean";
		/// sindresorhus/pure.
		Pure = "pure", "prompt_picker.pure";
		/// Starship's defaults.
		Starship = "starship", "prompt_picker.starship";
		/// oh-my-zsh's agnoster.
		Agnoster = "agnoster", "prompt_picker.agnoster";
		/// Catppuccin: Latte on light, Mocha on dark.
		Catppuccin = "catppuccin", "prompt_picker.catppuccin";
		/// Gruvbox.
		Gruvbox = "gruvbox", "prompt_picker.gruvbox";
		/// Starship's pastel powerline.
		Pastel = "pastel", "prompt_picker.pastel";
		/// Tokyo Night.
		TokyoNight = "tokyonight", "prompt_picker.tokyo_night";
		/// Nord.
		Nord = "nord", "prompt_picker.nord";
		/// Dracula.
		Dracula = "dracula", "prompt_picker.dracula";
		/// Grays only.
		Monochrome = "monochrome", "prompt_picker.monochrome";
	}
}

choice! {
	/// How segments are set off: colored blocks or colored text.
	Fill {
		/// Blocks with backgrounds, drawn in the [`PromptShape`].
		Blocks = "blocks", "prompt_picker.blocks";
		/// Colored text, no backgrounds, with [`Separator`]s between.
		Text = "text", "prompt_picker.text";
	}
}

choice! {
	/// The frame that ties the bar to the prompt's row.
	Frame {
		/// None.
		None = "none", "prompt_picker.none";
		/// `╭─` above, `╰─` before the prompt.
		Rounded = "rounded", "prompt_picker.rounded";
		/// `┌─` above, `└─` before the prompt.
		Square = "square", "prompt_picker.square";
	}
}

choice! {
	/// What fills the space between the bar's left and right sides.
	Gap {
		/// Blanks.
		None = "none", "prompt_picker.none";
		/// A line, `─`.
		Line = "line", "prompt_picker.line";
		/// Dots, `·`.
		Dots = "dots", "prompt_picker.dots";
	}
}

choice! {
	/// What goes between segments drawn as text ([`Fill::Text`]).
	Separator {
		/// A space.
		Space = "space", "prompt_picker.space";
		/// Starship's words: `on` the branch, `via` a version, `took` a
		/// duration, `at` the time.
		Words = "words", "prompt_picker.words";
		/// A dot, `·`.
		Dot = "dot", "prompt_picker.dot";
		/// A bar, `|`.
		Bar = "bar", "prompt_picker.bar";
	}
}

choice! {
	/// How the git segment reads.
	GitFormat {
		/// Counts per kind: `main ⇡2 !2 ?1`.
		Counts = "counts", "prompt_picker.counts";
		/// Starship's symbols: `main [!?⇡]`.
		Symbols = "symbols", "prompt_picker.symbols";
		/// One mark: `main ✗` when dirty, `main ✔` when clean.
		Compact = "compact", "prompt_picker.compact";
		/// The branch alone: `main`.
		Branch = "branch", "prompt_picker.branch_only";
		/// oh-my-zsh's robbyrussell: `git:(main) ✗`.
		Robby = "robby", "prompt_picker.git_main";
	}
}

choice! {
	/// How the directory reads.
	DirFormat {
		/// The whole path: `~/work/aiden/crates/termview`.
		Full = "full", "prompt_picker.full_path";
		/// From the repository's root: `aiden/crates/termview`.
		Repo = "repo", "prompt_picker.from_the_repository";
		/// The last three parts: `…/aiden/crates/termview`.
		Short = "short", "prompt_picker.last_three";
		/// The last part: `termview`.
		Last = "last", "prompt_picker.last_only";
	}
}

choice! {
	/// How the time reads.
	Clock {
		/// `10:42`.
		H24 = "h24", "prompt_picker.24_hour";
		/// `10:42:31`.
		H24Seconds = "h24s", "prompt_picker.24_hour_with_seconds";
		/// `10:42 AM`.
		H12 = "h12", "prompt_picker.12_hour";
	}
}

choice! {
	/// What a segment is, for its colors ([`colors`]).
	Role {
		/// The system's logo.
		Os = "os", "prompt_picker.system";
		/// The user and host.
		Context = "context", "prompt_picker.user_and_host";
		/// The user and host as root.
		ContextRoot = "context_root", "prompt_picker.root";
		/// The directory.
		Dir = "dir", "prompt_picker.directory";
		/// The directory's important parts (the repository's root, the
		/// last part).
		DirAnchor = "dir_anchor", "prompt_picker.directory_anchor";
		/// A clean git work tree.
		VcsClean = "vcs_clean", "prompt_picker.git_clean";
		/// A git work tree with changes.
		VcsDirty = "vcs_dirty", "prompt_picker.git_changed";
		/// A git work tree in conflict.
		VcsConflict = "vcs_conflict", "prompt_picker.git_conflict";
		/// A failed command's status.
		StatusErr = "status_err", "prompt_picker.error";
		/// How long the command took.
		Duration = "duration", "prompt_picker.duration";
		/// Background jobs.
		Jobs = "jobs", "prompt_picker.jobs";
		/// A language's version or environment.
		Lang = "lang", "prompt_picker.language";
		/// A cloud or cluster context.
		Cloud = "cloud", "prompt_picker.cloud";
		/// An environment (direnv, nix, a VPN).
		Env = "env", "prompt_picker.environment";
		/// The machine's state (load, battery, a tool's state).
		System = "system", "prompt_picker.system_state";
		/// The time.
		Time = "time", "prompt_picker.time";
		/// The prompt character after success.
		CharOk = "char_ok", "prompt_picker.prompt";
		/// The prompt character after a failure.
		CharErr = "char_err", "prompt_picker.prompt_after_an_error";
		/// The frame and the gap.
		Frame = "frame", "prompt_picker.frame";
		/// Separators between text segments.
		Separator = "separator", "prompt_picker.separator";
		/// Text on a block when its role has no color of its own.
		TextOnBlock = "text_on_block", "prompt_picker.text_on_blocks";
		/// Secondary text.
		Muted = "muted", "prompt_picker.muted";
	}
}

/// A role's colors in a palette ([`colors`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RoleColors {
	/// The role as colored text on the terminal's background
	/// ([`Fill::Text`]).
	pub text:     Color,
	/// A block's background ([`Fill::Blocks`]).
	pub block:    Color,
	/// Text on that block.
	pub on_block: Color,
}

/// The terminal's resolved colors, which [`Palette::Aiden`] derives its
/// tinted blocks from (`palettes::aiden_tinted`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TermColors {
	/// The default foreground.
	pub fg:   [u8; 3],
	/// The default background.
	pub bg:   [u8; 3],
	/// The 16 ANSI colors.
	pub ansi: [[u8; 3]; 16],
}

impl TermColors {
	/// The colors `palette` resolves to now.
	pub(crate) fn of(palette: &crate::colors::Palette) -> Self {
		let mut ansi = [[0; 3]; 16];
		for (at, color) in (0u8..).zip(ansi.iter_mut()) {
			*color = palette.palette(at).0;
		}
		Self { fg: palette.default_fg().0, bg: palette.default_bg().0, ansi }
	}

	/// The default foreground.
	#[must_use]
	pub const fn fg(&self) -> Rgb8 {
		Rgb8(self.fg)
	}

	/// The default background.
	#[must_use]
	pub const fn bg(&self) -> Rgb8 {
		Rgb8(self.bg)
	}

	/// ANSI color `index` (0–15; higher wraps).
	#[must_use]
	pub const fn ansi(&self, index: u8) -> Rgb8 {
		Rgb8(self.ansi[(index % 16) as usize])
	}
}

/// The prompt character, before the input.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PromptChar {
	/// `❯`.
	Chevron,
	/// `➜`.
	Arrow,
	/// `λ`.
	Lambda,
	/// `$`.
	Dollar,
	/// `›`.
	Angle,
	/// `▶`.
	Triangle,
	/// `→`.
	RightArrow,
	/// The user's own, one or two columns ([`Self::custom`]).
	Custom(String),
}

impl PromptChar {
	/// The built-in characters, in pickers' order.
	pub const ALL: [Self; 7] = [
		Self::Chevron,
		Self::Arrow,
		Self::Lambda,
		Self::Dollar,
		Self::Angle,
		Self::Triangle,
		Self::RightArrow,
	];

	/// The user's own character: `text` when it takes one or two columns
	/// and has no control characters, else `None`.
	#[must_use]
	pub fn custom(text: &str) -> Option<Self> {
		let columns: usize = text
			.chars()
			.map(|c| usize::from(crate::width::char_width(c)))
			.sum();
		((1..=2).contains(&columns) && !text.chars().any(char::is_control))
			.then(|| Self::Custom(text.to_owned()))
	}

	/// What it draws at the insert prompt.
	#[must_use]
	pub fn glyph(&self) -> &str {
		match self {
			Self::Chevron => "❯",
			Self::Arrow => "➜",
			Self::Lambda => "λ",
			Self::Dollar => "$",
			Self::Angle => "›",
			Self::Triangle => "▶",
			Self::RightArrow => "→",
			Self::Custom(text) => text,
		}
	}

	/// What it draws in vi's command mode: its mirror image where one
	/// exists (`❮` for `❯`), else itself.
	#[must_use]
	pub fn normal_glyph(&self) -> &str {
		match self {
			Self::Chevron => "❮",
			Self::Arrow => "⬅",
			Self::Angle => "‹",
			Self::Triangle => "◀",
			Self::RightArrow => "←",
			Self::Lambda | Self::Dollar | Self::Custom(_) => self.glyph(),
		}
	}

	/// The name it is stored by: `custom:<text>` for the user's own.
	#[must_use]
	pub fn name(&self) -> Cow<'_, str> {
		Cow::Borrowed(match self {
			Self::Chevron => "chevron",
			Self::Arrow => "arrow",
			Self::Lambda => "lambda",
			Self::Dollar => "dollar",
			Self::Angle => "angle",
			Self::Triangle => "triangle",
			Self::RightArrow => "right_arrow",
			Self::Custom(text) => return Cow::Owned(format!("custom:{text}")),
		})
	}

	/// The character stored as `name` ([`Self::name`]).
	#[must_use]
	pub fn parse(name: &str) -> Option<Self> {
		if let Some(text) = name.strip_prefix("custom:") {
			return Self::custom(text);
		}
		Self::ALL.into_iter().find(|c| c.name() == name)
	}

	/// Its label in pickers: the character itself.
	#[must_use]
	pub fn title(&self) -> &str {
		self.glyph()
	}
}

impl Named for PromptChar {
	fn stored(&self) -> Cow<'_, str> {
		self.name()
	}

	fn from_stored(name: &str) -> Option<Self> {
		Self::parse(name)
	}
}

impl Serialize for PromptChar {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(&self.name())
	}
}

impl<'de> Deserialize<'de> for PromptChar {
	/// By [`Self::name`]; an unknown name is an error.
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let name = String::deserialize(deserializer)?;
		Self::parse(&name).ok_or_else(|| serde::de::Error::custom(format!("prompt char {name:?}")))
	}
}

/// A part stored by name.
trait Named: Sized {
	/// The name it is stored by.
	fn stored(&self) -> Cow<'_, str>;
	/// The part stored as `name`.
	fn from_stored(name: &str) -> Option<Self>;
}

/// Reads a part leniently: an unknown name, or a value of another type, is
/// `None` (the preset's choice).
fn lenient<'de, D: Deserializer<'de>, T: Named>(deserializer: D) -> Result<Option<T>, D::Error> {
	/// Anything a peer could have stored.
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum Loose {
		/// A name.
		Name(String),
		/// Anything else.
		Other(serde::de::IgnoredAny),
	}
	Ok(match Option::<Loose>::deserialize(deserializer)? {
		Some(Loose::Name(name)) => T::from_stored(&name),
		Some(Loose::Other(_)) | None => None,
	})
}

/// Writes a lenient part ([`lenient`]) by name.
#[expect(clippy::ref_option, reason = "serde's serialize_with signature")]
fn by_name<S: Serializer, T: Named>(part: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
	match part {
		Some(part) => serializer.serialize_some(&*part.stored()),
		None => serializer.serialize_none(),
	}
}

/// Reads a boolean part leniently: anything but a boolean is `None`.
fn lenient_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<bool>, D::Error> {
	/// Anything a peer could have stored.
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum Loose {
		/// A boolean.
		Bool(bool),
		/// Anything else.
		Other(serde::de::IgnoredAny),
	}
	Ok(match Option::<Loose>::deserialize(deserializer)? {
		Some(Loose::Bool(on)) => Some(on),
		Some(Loose::Other(_)) | None => None,
	})
}

/// Reads the user's layout leniently: anything but a layout is `None`.
fn lenient_layout<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Layout>, D::Error> {
	/// Anything a peer could have stored.
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum Loose {
		/// A layout.
		Layout(Layout),
		/// Anything else.
		Other(serde::de::IgnoredAny),
	}
	Ok(match Option::<Loose>::deserialize(deserializer)? {
		Some(Loose::Layout(layout)) => Some(layout),
		Some(Loose::Other(_)) | None => None,
	})
}

/// What the user picked; each `None` takes the preset's choice
/// ([`PromptConfig::resolve`]). Unknown fields and names read as the
/// preset's.
#[settings]
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
	/// The colors.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub palette:   Option<Palette>,
	/// Blocks or text.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub fill:      Option<Fill>,
	/// The blocks' shape; [`PromptShape::Auto`] takes the preset's.
	pub shape:     PromptShape = PromptShape::Auto,
	/// The frame.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub frame:     Option<Frame>,
	/// The frame's right ends (`─╮`, `─╯`); nothing without a frame.
	#[serde(deserialize_with = "lenient_bool")]
	pub line_end:  Option<bool>,
	/// The filler between the bar's sides.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub gap:       Option<Gap>,
	/// The prompt character.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub char:      Option<PromptChar>,
	/// Between text segments.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub separator: Option<Separator>,
	/// How git reads.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub git:       Option<GitFormat>,
	/// How the directory reads.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub dir:       Option<DirFormat>,
	/// Segments show their icons.
	#[serde(deserialize_with = "lenient_bool")]
	pub icons:     Option<bool>,
	/// A blank line before each prompt.
	#[serde(deserialize_with = "lenient_bool")]
	pub spaced:    Option<bool>,
	/// How the time reads.
	#[serde(deserialize_with = "lenient", serialize_with = "by_name")]
	pub clock:     Option<Clock>,
	/// The segments.
	#[serde(deserialize_with = "lenient_layout")]
	pub layout:    Option<Layout>,
	/// An earlier prompt's bar collapses to its prompt character rather
	/// than staying as a past bar. On by default.
	pub collapse:  bool = true,
}

impl Parts {
	/// Whether the user picked nothing but [`Self::collapse`]: the preset as
	/// it comes.
	#[must_use]
	pub fn is_preset(&self) -> bool {
		*self == Self { collapse: self.collapse, ..Self::default() }
	}
}

/// A design with every part decided: a preset's bundle
/// ([`PromptStyle::parts`]) with the user's picks over it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Resolved {
	/// The colors.
	pub palette:   Palette,
	/// Blocks or text.
	pub fill:      Fill,
	/// The blocks' shape; never [`PromptShape::Auto`].
	pub shape:     PromptShape,
	/// The frame.
	pub frame:     Frame,
	/// The frame's right ends.
	pub line_end:  bool,
	/// The filler between the bar's sides.
	pub gap:       Gap,
	/// The prompt character.
	pub char:      PromptChar,
	/// Between text segments.
	pub separator: Separator,
	/// How git reads.
	pub git:       GitFormat,
	/// How the directory reads.
	pub dir:       DirFormat,
	/// Segments show their icons.
	pub icons:     bool,
	/// A blank line before each prompt.
	pub spaced:    bool,
	/// How the time reads.
	pub clock:     Clock,
	/// The segments.
	pub layout:    Layout,
	/// Earlier bars collapse.
	pub collapse:  bool,
}

impl Resolved {
	/// The columns the prompt takes on the input row: the frame's start, the
	/// prompt character and a space.
	#[must_use]
	pub fn prompt_columns(&self) -> u16 {
		let frame = if self.frame == Frame::None { 0 } else { 2 };
		let char: usize = self
			.char
			.glyph()
			.chars()
			.map(|c| usize::from(crate::width::char_width(c)))
			.sum();
		u16::try_from(frame + char + 1).unwrap_or(u16::MAX)
	}
}

impl PromptConfig {
	/// The design its bars are drawn in: the preset's bundle with the user's
	/// picks over it. For [`PromptStyle::Imported`], which parts don't
	/// apply to, `aiden`'s.
	#[must_use]
	pub fn resolve(&self) -> Resolved {
		let preset = self.style.parts();
		let p = &self.parts;
		Resolved {
			palette:   p.palette.unwrap_or(preset.palette),
			fill:      p.fill.unwrap_or(preset.fill),
			shape:     p.shape.resolve(Some(preset.shape)),
			frame:     p.frame.unwrap_or(preset.frame),
			line_end:  p.line_end.unwrap_or(preset.line_end),
			gap:       p.gap.unwrap_or(preset.gap),
			char:      p.char.clone().unwrap_or(preset.char),
			separator: p.separator.unwrap_or(preset.separator),
			git:       p.git.unwrap_or(preset.git),
			dir:       p.dir.unwrap_or(preset.dir),
			icons:     p.icons.unwrap_or(preset.icons),
			spaced:    p.spaced.unwrap_or(preset.spaced),
			clock:     p.clock.unwrap_or(preset.clock),
			layout:    p.layout.clone().unwrap_or(preset.layout),
			collapse:  p.collapse,
		}
	}

	/// The blank columns the shell prints for the prompt
	/// ([`Resolved::prompt_columns`]); 0 for [`PromptStyle::Imported`],
	/// whose prompt the shell draws.
	#[must_use]
	pub fn prompt_columns(&self) -> u16 {
		if self.style == PromptStyle::Imported {
			return 0;
		}
		self.resolve().prompt_columns()
	}
}
