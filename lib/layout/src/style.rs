//! The style a box is laid out by: used values of the CSS properties the
//! algorithms read, resolved by the host except for lengths that depend on
//! the containing block (percentages and `calc()`).

use crate::geometry::{Line, Point, Rect, Size};

/// A `calc()` expression that did not fold to a single unit: an opaque
/// handle the host resolves against the percentage basis
/// ([`crate::LayoutTree::calc`]). 32 bits, so every length in a [`Style`]
/// takes 8 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Calc(pub u32);

/// `<length-percentage>`: padding, border widths and gaps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
	/// CSS px.
	Px(f32),
	/// A fraction of the percentage basis (`0.5` is `50%`).
	Percent(f32),
	/// An expression of the basis.
	Calc(Calc),
}

impl Length {
	/// `0px`.
	pub const ZERO: Self = Self::Px(0.0);

	/// Whether the value depends on the percentage basis.
	#[must_use]
	#[inline]
	pub const fn uses_percentage(self) -> bool {
		matches!(self, Self::Percent(_) | Self::Calc(_))
	}
}

impl Default for Length {
	#[inline]
	fn default() -> Self {
		Self::ZERO
	}
}

/// `<length-percentage> | auto`: margins, insets and min/max sizes (where
/// `auto` stands for a max size's `none`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LengthAuto {
	/// CSS px.
	Px(f32),
	/// A fraction of the percentage basis.
	Percent(f32),
	/// An expression of the basis.
	Calc(Calc),
	/// `auto` (or `none`).
	#[default]
	Auto,
}

impl LengthAuto {
	/// `0px`.
	pub const ZERO: Self = Self::Px(0.0);

	/// Whether the value is `auto`.
	#[must_use]
	#[inline]
	pub const fn is_auto(self) -> bool {
		matches!(self, Self::Auto)
	}

	/// Whether the value depends on the percentage basis.
	#[must_use]
	#[inline]
	pub const fn uses_percentage(self) -> bool {
		matches!(self, Self::Percent(_) | Self::Calc(_))
	}

	/// The value against a definite basis; `None` for `auto`.
	#[inline]
	pub fn resolve_to_option(self, basis: f32, calc: impl Fn(Calc, f32) -> f32) -> Option<f32> {
		match self {
			Self::Px(v) => Some(v),
			Self::Percent(p) => Some(basis * p),
			Self::Calc(c) => Some(calc(c, basis)),
			Self::Auto => None,
		}
	}
}

/// A preferred size: `width`, `height` and `flex-basis`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Dimension {
	/// CSS px.
	Px(f32),
	/// A fraction of the percentage basis.
	Percent(f32),
	/// An expression of the basis.
	Calc(Calc),
	/// `auto`.
	#[default]
	Auto,
	/// `min-content`.
	MinContent,
	/// `max-content`.
	MaxContent,
	/// `content` (`flex-basis` only; `auto` elsewhere).
	Content,
}

impl Dimension {
	/// Whether the value is `auto`.
	#[must_use]
	#[inline]
	pub const fn is_auto(self) -> bool {
		matches!(self, Self::Auto)
	}

	/// Whether the value is `content`.
	#[must_use]
	#[inline]
	pub const fn is_content(self) -> bool {
		matches!(self, Self::Content)
	}

	/// Whether the value is an intrinsic sizing keyword (`min-content`,
	/// `max-content`), which the algorithms resolve by measuring the box.
	#[must_use]
	#[inline]
	pub const fn is_sizing_keyword(self) -> bool {
		matches!(self, Self::MinContent | Self::MaxContent)
	}

	/// Whether the value depends on the percentage basis.
	#[must_use]
	#[inline]
	pub const fn uses_percentage(self) -> bool {
		matches!(self, Self::Percent(_) | Self::Calc(_))
	}

	/// The constraint an intrinsic sizing keyword measures the box under:
	/// its size is its border-box size laid out under that constraint.
	/// `None` for other values.
	#[must_use]
	#[inline]
	pub const fn sizing_keyword(self) -> Option<AvailableSpace> {
		match self {
			Self::MinContent => Some(AvailableSpace::MinContent),
			Self::MaxContent => Some(AvailableSpace::MaxContent),
			_ => None,
		}
	}
}

/// The space available to a box in one axis
/// (<https://www.w3.org/TR/css-sizing-3/#available>).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AvailableSpace {
	/// This many CSS px.
	Definite(f32),
	/// Indefinite: lay out under a min-content constraint.
	MinContent,
	/// Indefinite: lay out under a max-content constraint.
	MaxContent,
}

impl AvailableSpace {
	/// Whether the space is definite.
	#[must_use]
	#[inline]
	pub const fn is_definite(self) -> bool {
		matches!(self, Self::Definite(_))
	}

	/// The definite space, `None` for a constraint.
	#[must_use]
	#[inline]
	pub const fn into_option(self) -> Option<f32> {
		match self {
			Self::Definite(value) => Some(value),
			_ => None,
		}
	}

	/// The definite space or `default`.
	#[must_use]
	#[inline]
	pub fn unwrap_or(self, default: f32) -> f32 {
		self.into_option().unwrap_or(default)
	}

	/// The definite space.
	///
	/// # Panics
	///
	/// When the space is a constraint.
	#[must_use]
	#[track_caller]
	#[inline]
	pub const fn unwrap(self) -> f32 {
		self.into_option().expect("definite available space")
	}

	/// `self` when definite, else `default`.
	#[must_use]
	#[inline]
	pub const fn or(self, default: Self) -> Self {
		match self {
			Self::Definite(_) => self,
			_ => default,
		}
	}

	/// `self` when definite, else the result of `default`.
	#[must_use]
	#[inline]
	pub fn or_else(self, default: impl FnOnce() -> Self) -> Self {
		match self {
			Self::Definite(_) => self,
			_ => default(),
		}
	}

	/// The definite space or the result of `default`.
	#[must_use]
	#[inline]
	pub fn unwrap_or_else(self, default: impl FnOnce() -> f32) -> f32 {
		self.into_option().unwrap_or_else(default)
	}

	/// `Definite(value)` when `value` is set, else `self`.
	#[must_use]
	#[inline]
	pub const fn maybe_set(self, value: Option<f32>) -> Self {
		match value {
			Some(value) => Self::Definite(value),
			None => self,
		}
	}

	/// Maps a definite space, leaving constraints as they are.
	#[must_use]
	#[inline]
	pub fn map_definite_value(self, f: impl FnOnce(f32) -> f32) -> Self {
		match self {
			Self::Definite(value) => Self::Definite(f(value)),
			_ => self,
		}
	}

	/// The space left after `used`: infinite under max-content, none under
	/// min-content.
	#[must_use]
	#[inline]
	pub fn compute_free_space(self, used: f32) -> f32 {
		match self {
			Self::MaxContent => f32::INFINITY,
			Self::MinContent => 0.0,
			Self::Definite(available) => available - used,
		}
	}

	/// Equality with definite values within `f32::EPSILON` of each other
	/// counting as equal.
	#[must_use]
	#[inline]
	pub fn is_roughly_equal(self, other: Self) -> bool {
		match (self, other) {
			(Self::Definite(a), Self::Definite(b)) => (a - b).abs() < f32::EPSILON,
			(Self::MinContent, Self::MinContent) | (Self::MaxContent, Self::MaxContent) => true,
			_ => false,
		}
	}
}

impl From<f32> for AvailableSpace {
	#[inline]
	fn from(value: f32) -> Self {
		Self::Definite(value)
	}
}

impl From<Option<f32>> for AvailableSpace {
	#[inline]
	fn from(value: Option<f32>) -> Self {
		value.map_or(Self::MaxContent, Self::Definite)
	}
}

impl Size<AvailableSpace> {
	/// Max-content in both axes.
	pub const MAX_CONTENT: Self =
		Self { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent };

	/// The definite spaces, `None` for constraints.
	#[must_use]
	#[inline]
	pub const fn into_options(self) -> Size<Option<f32>> {
		Size { width: self.width.into_option(), height: self.height.into_option() }
	}

	/// [`AvailableSpace::maybe_set`] per axis.
	#[must_use]
	#[inline]
	pub const fn maybe_set(self, value: Size<Option<f32>>) -> Self {
		Self {
			width:  self.width.maybe_set(value.width),
			height: self.height.maybe_set(value.height),
		}
	}
}

/// The formatting context a box establishes for its children.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Display {
	/// A block container.
	#[default]
	Block,
	/// A block container that establishes a block formatting context
	/// (`display: flow-root`).
	FlowRoot,
	/// A flex container.
	Flex,
	/// A grid container.
	Grid,
	/// No box: the box and its subtree lay out as empty.
	None,
}

/// What sort of box a style lays out, where that changes its sizing or
/// alignment defaults.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BoxKind {
	/// Any other box.
	#[default]
	Plain,
	/// A table wrapper box: `normal` alignment does not stretch it.
	Table,
	/// Replaced content (`img`, `svg`): its auto width is its natural width
	/// and `normal` alignment does not stretch it.
	Replaced,
	/// A form control (`input`, `textarea`): compressible like replaced
	/// content (its auto width is intrinsic), but `normal` alignment
	/// stretches it.
	Control,
}

/// Which box `width` and `height` size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BoxSizing {
	/// The content box.
	#[default]
	ContentBox,
	/// The border box.
	BorderBox,
}

/// How a box treats content overflowing it in one axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Overflow {
	/// Content overflows; it contributes to the box's automatic minimum size.
	#[default]
	Visible,
	/// Clipped without a scroll container; it contributes to the box's
	/// automatic minimum size.
	Clip,
	/// Clipped in a scroll container (no automatic minimum size).
	Hidden,
	/// Scrollable (`auto` and `scroll`; scrollbars overlay the content).
	Scroll,
}

impl Overflow {
	/// Whether the box is a scroll container (`hidden` and `scroll`).
	#[must_use]
	#[inline]
	pub const fn is_scroll_container(self) -> bool {
		matches!(self, Self::Hidden | Self::Scroll)
	}

	/// The automatic minimum size this value gives a flex or grid item:
	/// `Some(0)` for scroll containers, `None` (from content) otherwise.
	#[must_use]
	#[inline]
	pub const fn maybe_into_automatic_min_size(self) -> Option<f32> {
		if self.is_scroll_container() {
			Some(0.0)
		} else {
			None
		}
	}
}

/// How a box is positioned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Position {
	/// In flow, offset by its insets (static and sticky boxes have `auto`
	/// insets). It is the containing block of its absolutely positioned
	/// children.
	#[default]
	Relative,
	/// Out of flow, placed by its insets against its parent, its containing
	/// block.
	Absolute,
}

/// `float` (CSS 2.1 §9.5.1). An absolutely positioned box never floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Float {
	/// In flow.
	#[default]
	None,
	/// Out of flow, as far left and up as the floats before it let it go.
	Left,
	/// Out of flow, as far right and up as the floats before it let it go.
	Right,
}

/// `clear` (CSS 2.1 §9.5.2): the earlier floats a box's top border edge
/// goes below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Clear {
	/// None.
	#[default]
	None,
	/// Left floats.
	Left,
	/// Right floats.
	Right,
	/// Both sides' floats.
	Both,
}

impl Clear {
	/// Whether this clears floats on the left (`left`) or right side.
	#[must_use]
	pub const fn clears(self, left: bool) -> bool {
		match self {
			Self::None => false,
			Self::Left => left,
			Self::Right => !left,
			Self::Both => true,
		}
	}
}

/// Self-alignment of items (`align-items`, `align-self`, `justify-items`,
/// `justify-self`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignItems {
	/// `normal`: stretch, except replaced boxes and tables, which start.
	#[default]
	Normal,
	/// `start`.
	Start,
	/// `end`.
	End,
	/// `flex-start` (`start` outside flex layout).
	FlexStart,
	/// `flex-end` (`end` outside flex layout).
	FlexEnd,
	/// `center`.
	Center,
	/// `baseline`.
	Baseline,
	/// `stretch`.
	Stretch,
}

/// Content distribution (`align-content`, `justify-content`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AlignContent {
	/// `normal`: each algorithm resolves it.
	#[default]
	Normal,
	/// `start`.
	Start,
	/// `end`.
	End,
	/// `flex-start`.
	FlexStart,
	/// `flex-end`.
	FlexEnd,
	/// `center`.
	Center,
	/// `stretch`.
	Stretch,
	/// `space-between`.
	SpaceBetween,
	/// `space-around`.
	SpaceAround,
	/// `space-evenly`.
	SpaceEvenly,
}

/// The `<overflow-position>` of `align-content` / `justify-content`
/// (<https://www.w3.org/TR/css-align-3/#overflow-values>).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OverflowAlignment {
	/// Neither keyword: each algorithm's default.
	#[default]
	Default,
	/// `safe`: content that overflows the box aligns as `start`.
	Safe,
	/// `unsafe`: the alignment holds whatever overflows.
	Unsafe,
}

/// `flex-direction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexDirection {
	/// `row`.
	#[default]
	Row,
	/// `column`.
	Column,
	/// `row-reverse`.
	RowReverse,
	/// `column-reverse`.
	ColumnReverse,
}

impl FlexDirection {
	/// Whether the main axis is horizontal.
	#[must_use]
	#[inline]
	pub const fn is_row(self) -> bool {
		matches!(self, Self::Row | Self::RowReverse)
	}

	/// Whether the main axis is vertical.
	#[must_use]
	#[inline]
	pub const fn is_column(self) -> bool {
		matches!(self, Self::Column | Self::ColumnReverse)
	}

	/// Whether items run from the main axis' end.
	#[must_use]
	#[inline]
	pub const fn is_reverse(self) -> bool {
		matches!(self, Self::RowReverse | Self::ColumnReverse)
	}
}

/// `flex-wrap`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum FlexWrap {
	/// `nowrap`.
	#[default]
	NoWrap,
	/// `wrap`.
	Wrap,
	/// `wrap-reverse`.
	WrapReverse,
}

/// The minimum of a grid track's size (`minmax(MIN, _)`, or the track size
/// itself; `fr` sizes have an `auto` minimum).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MinTrack {
	/// CSS px.
	Px(f32),
	/// A fraction of the grid container's content box.
	Percent(f32),
	/// An expression of the content box.
	Calc(Calc),
	/// `auto`.
	#[default]
	Auto,
	/// `min-content`.
	MinContent,
	/// `max-content`.
	MaxContent,
}

/// The maximum of a grid track's size (`minmax(_, MAX)`, or the track size
/// itself).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MaxTrack {
	/// CSS px.
	Px(f32),
	/// A fraction of the grid container's content box.
	Percent(f32),
	/// An expression of the content box.
	Calc(Calc),
	/// `auto`.
	#[default]
	Auto,
	/// `min-content`.
	MinContent,
	/// `max-content`.
	MaxContent,
	/// A share of the free space (`1fr` is `Fr(1.0)`).
	Fr(f32),
	/// `fit-content(limit)`: `max-content` clamped to the limit (a length,
	/// or a fraction of the grid container's content box), never below
	/// `min-content`.
	FitContent(Length),
}

/// One track of `grid-template-rows` / `grid-template-columns` (implicit
/// tracks are `auto`).
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct TrackSize {
	/// The track's minimum sizing function.
	pub min: MinTrack,
	/// The track's maximum sizing function.
	pub max: MaxTrack,
}

/// `grid-template-rows` / `grid-template-columns`: the explicit tracks
/// (integer `repeat()`s expanded, no line names) with at most one
/// `repeat(auto-fill | auto-fit, …)` among them.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackList {
	/// The tracks; an auto repetition's appear once, where it stands.
	pub tracks: Vec<TrackSize>,
	/// The auto repetition among `tracks`.
	pub repeat: Option<AutoRepeat>,
}

impl TrackList {
	/// No explicit tracks (`none`).
	pub const NONE: Self = Self { tracks: Vec::new(), repeat: None };
}

/// `repeat(auto-fill | auto-fit, …)` in a [`TrackList`]: `tracks[start..end]`
/// repeat as many times as fit the grid container
/// (<https://www.w3.org/TR/css-grid-1/#auto-repeat>).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoRepeat {
	/// `auto-fit`: repeated tracks no in-flow item occupies collapse. Else
	/// `auto-fill`, which keeps them.
	pub fit:   bool,
	/// The first repeated track.
	pub start: u16,
	/// The end of the repeated tracks (exclusive).
	pub end:   u16,
}

/// `grid-auto-flow`: the axis auto-placement fills tracks along, and whether
/// it packs densely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridAutoFlow {
	/// `row`: fills each row in turn.
	#[default]
	Row,
	/// `column`: fills each column in turn.
	Column,
	/// `row dense` (`dense`).
	RowDense,
	/// `column dense`.
	ColumnDense,
}

impl GridAutoFlow {
	/// Whether it fills columns.
	#[must_use]
	pub const fn is_column(self) -> bool {
		matches!(self, Self::Column | Self::ColumnDense)
	}

	/// Whether it packs densely, filling holes earlier items left.
	#[must_use]
	pub const fn is_dense(self) -> bool {
		matches!(self, Self::RowDense | Self::ColumnDense)
	}
}

/// One end of a grid item's placement (`grid-row-start`, …).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum GridPlacement {
	/// `auto`.
	#[default]
	Auto,
	/// A line number: 1-based from the start, negative from the end (never
	/// 0).
	Line(i16),
	/// `span N` (N ≥ 1).
	Span(u16),
}

/// The style a box lays out by. Lengths are used values in CSS px except
/// percentages and `calc()`, which resolve against the containing block
/// during layout.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
	/// The formatting context the box establishes.
	pub display: Display,
	/// How the inline and block axes run across the physical box.
	pub flow: crate::FlowAxes,
	/// Tables, replaced content and form controls size and align
	/// differently.
	pub kind: BoxKind,
	/// Which box `size`, `min_size` and `max_size` apply to.
	pub box_sizing: BoxSizing,
	/// `overflow-x` / `overflow-y`.
	pub overflow: Point<Overflow>,
	/// In flow or absolutely positioned.
	pub position: Position,
	/// `float`: a child of a block container taken out of the flow to one
	/// side ([`crate::float`]); other containers ignore it.
	pub float: Float,
	/// `clear`: which earlier floats of its block formatting context a
	/// block-level box goes below.
	pub clear: Clear,
	/// `left`, `right`, `top`, `bottom`: relative offsets in flow, the
	/// containing-block insets of an absolute box.
	pub inset: Rect<LengthAuto>,
	/// `width` / `height`.
	pub size: Size<Dimension>,
	/// `min-width` / `min-height` (`auto`: automatic minimum size).
	pub min_size: Size<LengthAuto>,
	/// `max-width` / `max-height` (`auto`: `none`).
	pub max_size: Size<LengthAuto>,
	/// Margins (percentages of the containing block's width).
	pub margin: Rect<LengthAuto>,
	/// Padding (percentages of the containing block's width).
	pub padding: Rect<Length>,
	/// Border widths.
	pub border: Rect<Length>,
	/// `align-items` of a flex or grid container.
	pub align_items: AlignItems,
	/// `align-self` (`None`: `auto`).
	pub align_self: Option<AlignItems>,
	/// `justify-items` of a grid container.
	pub justify_items: AlignItems,
	/// `justify-self` (`None`: `auto`).
	pub justify_self: Option<AlignItems>,
	/// `align-content` of a block, flex or grid container.
	pub align_content: AlignContent,
	/// The `<overflow-position>` of `align-content`.
	pub align_content_overflow: OverflowAlignment,
	/// `justify-content` of a flex or grid container.
	pub justify_content: AlignContent,
	/// The `<overflow-position>` of `justify-content`.
	pub justify_content_overflow: OverflowAlignment,
	/// `column-gap` (width) and `row-gap` (height).
	pub gap: Size<Length>,
	/// `flex-direction`.
	pub flex_direction: FlexDirection,
	/// `flex-wrap`.
	pub flex_wrap: FlexWrap,
	/// `flex-basis`.
	pub flex_basis: Dimension,
	/// `flex-grow`.
	pub flex_grow: f32,
	/// `flex-shrink`.
	pub flex_shrink: f32,
	/// `grid-template-rows`.
	pub grid_template_rows: TrackList,
	/// `grid-template-columns`.
	pub grid_template_columns: TrackList,
	/// `grid-auto-rows`: the sizes implicit rows repeat (empty: `auto`).
	pub grid_auto_rows: Vec<TrackSize>,
	/// `grid-auto-columns`: the sizes implicit columns repeat (empty:
	/// `auto`).
	pub grid_auto_columns: Vec<TrackSize>,
	/// `grid-auto-flow`.
	pub grid_auto_flow: GridAutoFlow,
	/// `grid-row-start` / `grid-row-end`.
	pub grid_row: Line<GridPlacement>,
	/// `grid-column-start` / `grid-column-end`.
	pub grid_column: Line<GridPlacement>,
}

impl Style {
	/// The style of an anonymous block or of a box with initial values.
	pub const DEFAULT: Self = Self {
		display: Display::Block,
		flow: crate::FlowAxes::DEFAULT,
		kind: BoxKind::Plain,
		box_sizing: BoxSizing::ContentBox,
		overflow: Point { x: Overflow::Visible, y: Overflow::Visible },
		position: Position::Relative,
		float: Float::None,
		clear: Clear::None,
		inset: Rect {
			left:   LengthAuto::Auto,
			right:  LengthAuto::Auto,
			top:    LengthAuto::Auto,
			bottom: LengthAuto::Auto,
		},
		size: Size { width: Dimension::Auto, height: Dimension::Auto },
		min_size: Size { width: LengthAuto::Auto, height: LengthAuto::Auto },
		max_size: Size { width: LengthAuto::Auto, height: LengthAuto::Auto },
		margin: Rect {
			left:   LengthAuto::ZERO,
			right:  LengthAuto::ZERO,
			top:    LengthAuto::ZERO,
			bottom: LengthAuto::ZERO,
		},
		padding: Rect {
			left:   Length::ZERO,
			right:  Length::ZERO,
			top:    Length::ZERO,
			bottom: Length::ZERO,
		},
		border: Rect {
			left:   Length::ZERO,
			right:  Length::ZERO,
			top:    Length::ZERO,
			bottom: Length::ZERO,
		},
		align_items: AlignItems::Normal,
		align_self: None,
		justify_items: AlignItems::Normal,
		justify_self: None,
		align_content: AlignContent::Normal,
		align_content_overflow: OverflowAlignment::Default,
		justify_content: AlignContent::Normal,
		justify_content_overflow: OverflowAlignment::Default,
		gap: Size { width: Length::ZERO, height: Length::ZERO },
		flex_direction: FlexDirection::Row,
		flex_wrap: FlexWrap::NoWrap,
		flex_basis: Dimension::Auto,
		flex_grow: 0.0,
		flex_shrink: 1.0,
		grid_template_rows: TrackList::NONE,
		grid_template_columns: TrackList::NONE,
		grid_auto_rows: Vec::new(),
		grid_auto_columns: Vec::new(),
		grid_auto_flow: GridAutoFlow::Row,
		grid_row: Line { start: GridPlacement::Auto, end: GridPlacement::Auto },
		grid_column: Line { start: GridPlacement::Auto, end: GridPlacement::Auto },
	};
}

impl Default for Style {
	#[inline]
	fn default() -> Self {
		Self::DEFAULT
	}
}

impl Style {
	/// Whether the box is a block container laid out in flow by block layout
	/// (`display: block`; `flow-root` establishes its own formatting context).
	#[must_use]
	#[inline]
	pub fn is_block(&self) -> bool {
		self.display == Display::Block
	}

	/// Whether the box is replaced content.
	#[must_use]
	#[inline]
	pub fn is_replaced(&self) -> bool {
		self.kind == BoxKind::Replaced
	}

	/// Whether the box is compressible: replaced content or a form control,
	/// whose auto width is intrinsic rather than stretched
	/// (<https://drafts.csswg.org/css-sizing-3/#compressible>).
	#[must_use]
	#[inline]
	pub const fn is_compressible_replaced(&self) -> bool {
		matches!(self.kind, BoxKind::Replaced | BoxKind::Control)
	}

	/// Whether the box is a table wrapper box.
	#[must_use]
	#[inline]
	pub fn is_table(&self) -> bool {
		self.kind == BoxKind::Table
	}

	/// Whether the box is a scroll container in either axis.
	#[must_use]
	#[inline]
	pub const fn is_scroll_container(&self) -> bool {
		self.overflow.x.is_scroll_container() || self.overflow.y.is_scroll_container()
	}
}
