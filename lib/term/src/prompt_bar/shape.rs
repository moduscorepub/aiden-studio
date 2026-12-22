//! How shaped prompt bars ([`super::BarLook::Shaped`]) draw their blocks: a
//! named [`PromptShape`] (a design's, [`super::design::Resolved::shape`]), or
//! the [`Edges`] the shell names (zsh drawing a powerlevel10k configuration
//! with its separators), both a [`Form`].

/// How shaped prompt bars draw their blocks: the edges at a side's ends and
/// between two blocks. The right side mirrors the left (its start is at the
/// row's right edge) but for the slants' lean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PromptShape {
	/// Each bar in its style's own shape ([`super::ShapedBar::form`]).
	#[default]
	Auto,
	/// A rounded start, thin chevrons between blocks, a pointed end.
	Rounded,
	/// Rounded at both ends, thin chevrons between blocks.
	Pill,
	/// Powerline arrows: a filled arrow where the background changes, a
	/// thin chevron where it doesn't; a flat start.
	Arrow,
	/// Parallelogram edges: slanted ends and dividers.
	Slanted,
	/// Flat edges, thin vertical lines between blocks of one color.
	Square,
	/// Every block a rounded chip of its own, a column apart.
	Chips,
	/// Tokyo Night's: three stepped `░▒▓` stripes from the background to the
	/// first block's color before it, rounded ends, groups of one color a
	/// column apart.
	Fade,
}

impl PromptShape {
	/// Every shape, in a picker's order.
	pub const ALL: [Self; 8] = [
		Self::Auto,
		Self::Rounded,
		Self::Pill,
		Self::Arrow,
		Self::Slanted,
		Self::Square,
		Self::Chips,
		Self::Fade,
	];

	/// The shape's name, as settings spell it.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Auto => "auto",
			Self::Rounded => "rounded",
			Self::Pill => "pill",
			Self::Arrow => "arrow",
			Self::Slanted => "slanted",
			Self::Square => "square",
			Self::Chips => "chips",
			Self::Fade => "fade",
		}
	}

	/// The shape named `name` ([`PromptShape::name`]).
	#[must_use]
	pub fn parse(name: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|shape| shape.name() == name)
	}

	/// The shape's title, as a picker labels it.
	#[must_use]
	pub fn title(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Auto => aiden_i18n::tr!("prompt_shape.style_s_own"),
			Self::Rounded => aiden_i18n::tr!("prompt_shape.rounded"),
			Self::Pill => aiden_i18n::tr!("prompt_shape.pill"),
			Self::Arrow => aiden_i18n::tr!("prompt_shape.arrow"),
			Self::Slanted => aiden_i18n::tr!("prompt_shape.slanted"),
			Self::Square => aiden_i18n::tr!("prompt_shape.square"),
			Self::Chips => aiden_i18n::tr!("prompt_shape.chips"),
			Self::Fade => aiden_i18n::tr!("prompt_shape.fade"),
		}
	}

	/// The shape a bar is drawn in with this setting: the setting, or for
	/// [`Self::Auto`] the bar's own (`own`, [`Self::Rounded`] when it has
	/// none). Never [`Self::Auto`].
	#[must_use]
	pub const fn resolve(self, own: Option<Self>) -> Self {
		match (self, own) {
			(Self::Auto, Some(own)) if !matches!(own, Self::Auto) => own,
			(Self::Auto, _) => Self::Rounded,
			(shape, _) => shape,
		}
	}

	/// How bars in this shape draw their blocks; [`Self::Auto`]'s is
	/// [`Self::Rounded`]'s, as [`Self::resolve`] has it.
	#[must_use]
	pub const fn form(self) -> Form {
		const fn strip(start: Cap, divider: Divider, end: Cap) -> Form {
			Form::Strip(Edges { start, divider, end })
		}
		match self {
			Self::Auto | Self::Rounded => Form::Strip(ROUNDED),
			Self::Pill => strip(Cap::Round, Divider::Arrow, Cap::Round),
			Self::Arrow => strip(Cap::Flat, Divider::Arrow, Cap::Arrow),
			Self::Slanted => strip(Cap::Slant, Divider::Slant, Cap::Slant),
			Self::Square => strip(Cap::Flat, Divider::Flat, Cap::Flat),
			Self::Fade => strip(Cap::Fade, Divider::Round, Cap::Round),
			Self::Chips => Form::Chips,
		}
	}
}

/// How a shaped bar ([`super::ShapedBar::form`]) draws its blocks: a
/// [`PromptShape`]'s ([`PromptShape::form`]) or the edges its payload names.
/// The default is [`PromptShape::Rounded`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Form {
	/// Each side one strip of blocks between two caps, with these edges.
	Strip(Edges),
	/// Every block a rounded chip of its own, a column apart, without caps
	/// ([`PromptShape::Chips`]).
	Chips,
}

impl Default for Form {
	fn default() -> Self {
		Self::Strip(ROUNDED)
	}
}

/// The edges of a side of a shaped bar; the right side mirrors the left.
///
/// A side runs from its start, at the row's edge (the left side's left end,
/// the right side's right end), to its end, facing the other side. They are
/// powerlevel10k's `LEFT_PROMPT_FIRST_SEGMENT_START_SYMBOL`,
/// `LEFT_SEGMENT_SEPARATOR` and `LEFT_PROMPT_LAST_SEGMENT_END_SYMBOL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Edges {
	/// Before the first block.
	pub start:   Cap,
	/// Between two blocks, unless the second is joined to the first.
	pub divider: Divider,
	/// After the last block.
	pub end:     Cap,
}

impl Default for Edges {
	fn default() -> Self {
		ROUNDED
	}
}

/// [`PromptShape::Rounded`]'s edges: a bar's that names none.
const ROUNDED: Edges = Edges { start: Cap::Round, divider: Divider::Arrow, end: Cap::Arrow };

/// An end of a side ([`Edges::start`], [`Edges::end`]), in its first or
/// last block's color, pointing out of the side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cap {
	/// Square: the block's background to the column's far edge.
	Flat,
	/// A half ellipse: ◖ at the start, ◗ at the end.
	Round,
	/// An arrow's point: ◀ at the start, ▶ at the end.
	Arrow,
	/// A slant leaning as `/` does on both sides.
	Slant,
	/// Three stripes stepping from the background into the block's color:
	/// `░▒▓` at the start, `▓▒░` at the end.
	Fade,
}

impl Cap {
	/// The cap named `name` in a payload: `flat`, `round`, `arrow`, `slant`
	/// or `fade`.
	#[must_use]
	pub fn parse(name: &str) -> Option<Self> {
		Some(match name {
			"flat" => Self::Flat,
			"round" => Self::Round,
			"arrow" => Self::Arrow,
			"slant" => Self::Slant,
			"fade" => Self::Fade,
			_ => return None,
		})
	}
}

/// The edge between two blocks ([`Edges::divider`]).
///
/// Filled in the earlier block's color where their backgrounds differ, a
/// thin line of its shape where they are the same (powerlevel10k's segment
/// and subsegment separators).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Divider {
	/// A vertical cut: the backgrounds meet mid-column.
	Flat,
	/// ▶.
	Arrow,
	/// ◗.
	Round,
	/// `/`.
	Slant,
}

impl Divider {
	/// The divider named `name` in a payload: `flat`, `arrow`, `round` or
	/// `slant`.
	#[must_use]
	pub fn parse(name: &str) -> Option<Self> {
		Some(match name {
			"flat" => Self::Flat,
			"arrow" => Self::Arrow,
			"round" => Self::Round,
			"slant" => Self::Slant,
			_ => return None,
		})
	}
}

impl serde::Serialize for PromptShape {
	fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		serializer.serialize_str(self.name())
	}
}

impl<'de> serde::Deserialize<'de> for PromptShape {
	/// A shape by [`PromptShape::name`]; an unknown name is [`Self::Auto`].
	fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		let name = String::deserialize(deserializer)?;
		Ok(Self::parse(&name).unwrap_or_default())
	}
}
