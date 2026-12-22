//! Computed style → [`aiden_layout::Style`].

use aiden_layout::{
	self as engine, AlignContent, AlignItems, BoxKind, BoxSizing, Clear, Dimension, Display,
	FlexDirection, FlexWrap, Float, GridAutoFlow, GridPlacement, LengthAuto, Line, MaxTrack,
	MinTrack, Overflow, OverflowAlignment, Point, Position, Rect, Size, Style,
};

use crate::{
	ComputedStyle,
	css::{
		Calc, GridLine as CssGridLine, Keyword as K, Length, LengthContext, Property as P, TrackSize,
		Value,
	},
	gfx,
};

/// Style-independent facts about the box being converted.
#[derive(Clone, Copy, Debug)]
pub(super) struct BoxFlags {
	/// The formatting context it establishes.
	pub display:  Display,
	/// `position: absolute` / `fixed`.
	pub absolute: bool,
	/// Replaced content (`img`, `svg`), a form control (`input`,
	/// `textarea`) or a table wrapper.
	pub kind:     BoxKind,
}

/// Resolves `calc` against `basis` (CSS px).
pub(super) fn resolve_calc(calc: &Calc, basis: f32, viewport: gfx::Size) -> f32 {
	calc.resolve(&context(basis, viewport))
}

/// The `calc()` expressions of converted styles, behind the
/// [`engine::Calc`] handles in them. Each node owns its handles
/// ([`super::tree::BoxData::calcs`]): a restyle reuses them in order (so an
/// unchanged style converts to an equal one) and a freed node releases them
/// ([`super::LayoutState::freed`]).
#[derive(Default)]
pub(super) struct Calcs {
	/// Expressions by handle; `None` in free slots.
	slots: Vec<Option<Calc>>,
	/// Free slots.
	free:  Vec<u32>,
}

impl Calcs {
	/// The expression behind live `handle`.
	pub(super) fn get(&self, handle: engine::Calc) -> &Calc {
		self.slots[handle.0 as usize]
			.as_ref()
			.expect("a live calc() handle")
	}

	/// Stores `calc` behind a free handle.
	fn insert(&mut self, calc: Calc) -> engine::Calc {
		if let Some(slot) = self.free.pop() {
			self.slots[slot as usize] = Some(calc);
			return engine::Calc(slot);
		}
		let slot = u32::try_from(self.slots.len()).expect("fewer than 2³² calc() expressions");
		self.slots.push(Some(calc));
		engine::Calc(slot)
	}

	/// Frees `handles`.
	pub(super) fn release(&mut self, handles: &[engine::Calc]) {
		for &handle in handles {
			self.slots[handle.0 as usize] = None;
			self.free.push(handle.0);
		}
	}
}

/// A length context for used values (`em` is already px in computed values).
const fn context(basis: f32, viewport: gfx::Size) -> LengthContext {
	LengthContext {
		em:                16.0,
		percent_base:      basis,
		viewport_width:    viewport.w,
		viewport_height:   viewport.h,
		rem:               16.0,
		line_height:       None,
		root_line_height:  None,
		viewport_vertical: false,
	}
}

/// Converts one node's computed style, keeping the `calc()` expressions
/// that depend on the containing block for layout to resolve
/// ([`engine::LayoutTree::calc`]).
struct Converter<'a> {
	/// Resolves viewport units.
	viewport: gfx::Size,
	/// Where the expressions go.
	table:    &'a mut Calcs,
	/// The node's handles from its last conversion, reused in order.
	old:      &'a [engine::Calc],
	/// The handles of this conversion, in order.
	handles:  Vec<engine::Calc>,
}

impl Converter<'_> {
	/// A handle to `calc`: the node's next old one, else a new one.
	fn calc(&mut self, calc: &Calc) -> engine::Calc {
		let handle = match self.old.get(self.handles.len()) {
			Some(&handle) => {
				self.table.slots[handle.0 as usize] = Some(calc.clone());
				handle
			},
			None => self.table.insert(calc.clone()),
		};
		self.handles.push(handle);
		handle
	}

	/// A `<length-percentage>`.
	fn lp(&mut self, l: &Length) -> engine::Length {
		match l {
			Length::Px(v) => engine::Length::Px(*v),
			Length::Percent(p) => engine::Length::Percent(p / 100.0),
			Length::Calc(c) => engine::Length::Calc(self.calc(c)),
			other => engine::Length::Px(other.resolve(&context(0.0, self.viewport))),
		}
	}

	/// A `<length-percentage> | auto`.
	fn lpa(&mut self, v: &Value) -> LengthAuto {
		match v {
			Value::Length(l) => match self.lp(l) {
				engine::Length::Px(v) => LengthAuto::Px(v),
				engine::Length::Percent(p) => LengthAuto::Percent(p),
				engine::Length::Calc(c) => LengthAuto::Calc(c),
			},
			Value::Number(n) => LengthAuto::Px(*n),
			_ => LengthAuto::Auto,
		}
	}

	/// A `<length-percentage>` with keywords as zero.
	fn lp_or_zero(&mut self, v: &Value) -> engine::Length {
		match v {
			Value::Length(l) => self.lp(l),
			Value::Number(n) => engine::Length::Px(*n),
			_ => engine::Length::ZERO,
		}
	}

	/// A size (`width`, `height`, `flex-basis`).
	fn dimension(&mut self, v: &Value) -> Dimension {
		match v {
			Value::Length(l) => match self.lp(l) {
				engine::Length::Px(v) => Dimension::Px(v),
				engine::Length::Percent(p) => Dimension::Percent(p),
				engine::Length::Calc(c) => Dimension::Calc(c),
			},
			Value::Number(n) => Dimension::Px(*n),
			Value::Keyword(K::MinContent) => Dimension::MinContent,
			Value::Keyword(K::MaxContent) => Dimension::MaxContent,
			Value::Keyword(K::Content) => Dimension::Content,
			_ => Dimension::Auto,
		}
	}

	/// A grid track's minimum sizing function.
	fn min_track(&mut self, t: &TrackSize) -> MinTrack {
		match t {
			TrackSize::Length(l) => match self.lp(l) {
				engine::Length::Px(v) => MinTrack::Px(v),
				engine::Length::Percent(p) => MinTrack::Percent(p),
				engine::Length::Calc(c) => MinTrack::Calc(c),
			},
			TrackSize::Fr(_) | TrackSize::Auto | TrackSize::FitContent(_) => MinTrack::Auto,
			TrackSize::MinContent => MinTrack::MinContent,
			TrackSize::MaxContent => MinTrack::MaxContent,
			TrackSize::MinMax(min, _) => self.min_track(min),
		}
	}

	/// A grid track's maximum sizing function.
	fn max_track(&mut self, t: &TrackSize) -> MaxTrack {
		match t {
			TrackSize::Length(l) => match self.lp(l) {
				engine::Length::Px(v) => MaxTrack::Px(v),
				engine::Length::Percent(p) => MaxTrack::Percent(p),
				engine::Length::Calc(c) => MaxTrack::Calc(c),
			},
			TrackSize::Fr(f) => MaxTrack::Fr(*f),
			TrackSize::Auto => MaxTrack::Auto,
			TrackSize::MinContent => MaxTrack::MinContent,
			TrackSize::MaxContent => MaxTrack::MaxContent,
			TrackSize::MinMax(_, max) => self.max_track(max),
			TrackSize::FitContent(l) => MaxTrack::FitContent(self.lp(l)),
		}
	}

	/// A `grid-auto-*` track list.
	fn tracks(&mut self, v: &Value) -> Vec<engine::TrackSize> {
		match v {
			Value::GridTracks(list) => list
				.tracks
				.iter()
				.map(|t| engine::TrackSize { min: self.min_track(t), max: self.max_track(t) })
				.collect(),
			_ => Vec::new(),
		}
	}

	/// A `grid-template-*` track list, with its auto repetition.
	fn track_list(&mut self, v: &Value) -> engine::TrackList {
		engine::TrackList {
			tracks: self.tracks(v),
			repeat: match v {
				Value::GridTracks(list) => list.repeat.map(|r| engine::AutoRepeat {
					fit:   r.fit,
					start: r.start,
					end:   r.end,
				}),
				_ => None,
			},
		}
	}

	/// `[top, right, bottom, left]` longhands as a rect of
	/// `<length-percentage>`s.
	fn lp_rect(&mut self, props: [P; 4], cs: &ComputedStyle) -> Rect<engine::Length> {
		Rect {
			left:   self.lp_or_zero(cs.get(props[3])),
			right:  self.lp_or_zero(cs.get(props[1])),
			top:    self.lp_or_zero(cs.get(props[0])),
			bottom: self.lp_or_zero(cs.get(props[2])),
		}
	}

	/// `[top, right, bottom, left]` longhands as a rect of `<length-percentage>
	/// | auto`s.
	fn lpa_rect(&mut self, props: [P; 4], cs: &ComputedStyle) -> Rect<LengthAuto> {
		Rect {
			left:   self.lpa(cs.get(props[3])),
			right:  self.lpa(cs.get(props[1])),
			top:    self.lpa(cs.get(props[0])),
			bottom: self.lpa(cs.get(props[2])),
		}
	}
}

/// An `overflow-*` value.
const fn overflow(k: Option<K>) -> Overflow {
	match k {
		Some(K::Hidden) => Overflow::Hidden,
		Some(K::Clip) => Overflow::Clip,
		Some(K::Scroll | K::Auto) => Overflow::Scroll,
		_ => Overflow::Visible,
	}
}

/// `align-items` / `align-self` / `justify-items` / `justify-self`; `None`
/// for `normal`, `auto` and `legacy`.
const fn align_items(k: Option<K>) -> Option<AlignItems> {
	Some(match k {
		Some(K::Start | K::SelfStart | K::Left) => AlignItems::Start,
		Some(K::End | K::SelfEnd | K::Right) => AlignItems::End,
		Some(K::FlexStart) => AlignItems::FlexStart,
		Some(K::FlexEnd) => AlignItems::FlexEnd,
		Some(K::Center) => AlignItems::Center,
		Some(K::Baseline) => AlignItems::Baseline,
		Some(K::Stretch) => AlignItems::Stretch,
		_ => return None,
	})
}

/// `align-content` / `justify-content`; `None` for `normal`.
const fn align_content(k: Option<K>) -> Option<AlignContent> {
	Some(match k {
		Some(K::Start | K::Left) => AlignContent::Start,
		Some(K::End | K::Right) => AlignContent::End,
		Some(K::FlexStart) => AlignContent::FlexStart,
		Some(K::FlexEnd) => AlignContent::FlexEnd,
		Some(K::Center) => AlignContent::Center,
		Some(K::Stretch) => AlignContent::Stretch,
		Some(K::SpaceBetween) => AlignContent::SpaceBetween,
		Some(K::SpaceAround) => AlignContent::SpaceAround,
		Some(K::SpaceEvenly) => AlignContent::SpaceEvenly,
		_ => return None,
	})
}

/// A computed `align-content` / `justify-content`: its keyword (`normal`
/// as [`AlignContent::Normal`]) and `<overflow-position>`.
fn content_alignment(v: &Value) -> (AlignContent, OverflowAlignment) {
	let (overflow, position) = match v {
		Value::Keyword(k) => (OverflowAlignment::Default, *k),
		Value::Keywords(list) => match **list {
			[K::Safe, position] => (OverflowAlignment::Safe, position),
			[K::Unsafe, position] => (OverflowAlignment::Unsafe, position),
			_ => return (AlignContent::Normal, OverflowAlignment::Default),
		},
		_ => return (AlignContent::Normal, OverflowAlignment::Default),
	};
	(align_content(Some(position)).unwrap_or(AlignContent::Normal), overflow)
}

/// One axis of a `grid-column` / `grid-row`: the start and end `<grid-line>`.
const fn grid_placement(v: &Value) -> Line<GridPlacement> {
	let (start, end) = match v {
		Value::GridPlacement(start, end) => (grid_line(*start), grid_line(*end)),
		_ => (GridPlacement::Auto, GridPlacement::Auto),
	};
	Line { start, end }
}

/// One `<grid-line>`.
const fn grid_line(line: CssGridLine) -> GridPlacement {
	match line {
		CssGridLine::Auto => GridPlacement::Auto,
		CssGridLine::Line(n) => GridPlacement::Line(n),
		CssGridLine::Span(n) => GridPlacement::Span(n),
	}
}

/// Converts `cs` for a box with `flags`: its style and the handles of the
/// `calc()` expressions it stored in `table`, reusing the box's `old`
/// handles and releasing those left over.
pub(super) fn style(
	cs: &ComputedStyle,
	flags: BoxFlags,
	viewport: gfx::Size,
	table: &mut Calcs,
	old: &[engine::Calc],
) -> (Style, Vec<engine::Calc>) {
	let mut c = Converter { viewport, table, old, handles: Vec::new() };
	// Sticky insets apply at paint time (`paint::geometry::sticky_offset`),
	// not as relative offsets.
	let positioned = !matches!(cs.keyword(P::Position), None | Some(K::Static | K::Sticky));
	let inset = if positioned {
		Rect {
			left:   c.lpa(cs.get(P::Left)),
			right:  c.lpa(cs.get(P::Right)),
			top:    c.lpa(cs.get(P::Top)),
			bottom: c.lpa(cs.get(P::Bottom)),
		}
	} else {
		Style::DEFAULT.inset
	};
	let (align_content, align_content_overflow) = content_alignment(cs.get(P::AlignContent));
	let (justify_content, justify_content_overflow) = content_alignment(cs.get(P::JustifyContent));
	let (mode, direction) = cs.writing_axes();
	let style = Style {
		display: flags.display,
		flow: engine::FlowAxes {
			writing_mode: match mode {
				K::VerticalRl | K::Tb | K::TbRl => engine::WritingMode::VerticalRl,
				K::VerticalLr => engine::WritingMode::VerticalLr,
				_ => engine::WritingMode::HorizontalTb,
			},
			rtl:          direction == K::Rtl,
		},
		kind: flags.kind,
		box_sizing: if cs.is(P::BoxSizing, K::BorderBox) {
			BoxSizing::BorderBox
		} else {
			BoxSizing::ContentBox
		},
		overflow: Point {
			x: overflow(cs.keyword(P::OverflowX)),
			y: overflow(cs.keyword(P::OverflowY)),
		},
		// Every in-flow box is `Relative` whatever its CSS `position`: the
		// engine makes each box the containing block of the absolute
		// children it is given, and a box gets those only when it is their
		// containing block (positioned or transformed); the others are
		// placed after the flow (`Tree::place_absolute`).
		position: if flags.absolute {
			Position::Absolute
		} else {
			Position::Relative
		},
		// The cascade computes an absolutely positioned box's `float` to
		// `none`; only block layout reads it.
		float: match cs.keyword(P::Float) {
			Some(K::Left) if !flags.absolute => Float::Left,
			Some(K::Right) if !flags.absolute => Float::Right,
			_ => Float::None,
		},
		clear: match cs.keyword(P::Clear) {
			Some(K::Left) => Clear::Left,
			Some(K::Right) => Clear::Right,
			Some(K::Both) => Clear::Both,
			_ => Clear::None,
		},
		inset,
		size: Size { width: c.dimension(cs.get(P::Width)), height: c.dimension(cs.get(P::Height)) },
		min_size: Size { width: c.lpa(cs.get(P::MinWidth)), height: c.lpa(cs.get(P::MinHeight)) },
		max_size: Size { width: c.lpa(cs.get(P::MaxWidth)), height: c.lpa(cs.get(P::MaxHeight)) },
		margin: c.lpa_rect(MARGIN, cs),
		padding: c.lp_rect(PADDING, cs),
		border: c.lp_rect(BORDER, cs),
		align_items: align_items(cs.keyword(P::AlignItems)).unwrap_or(AlignItems::Normal),
		align_self: align_items(cs.keyword(P::AlignSelf)),
		justify_items: align_items(cs.keyword(P::JustifyItems)).unwrap_or(AlignItems::Normal),
		justify_self: align_items(cs.keyword(P::JustifySelf)),
		align_content,
		align_content_overflow,
		justify_content,
		justify_content_overflow,
		gap: Size {
			width:  c.lp_or_zero(cs.get(P::ColumnGap)),
			height: c.lp_or_zero(cs.get(P::RowGap)),
		},
		flex_direction: match cs.keyword(P::FlexDirection) {
			Some(K::Column) => FlexDirection::Column,
			Some(K::RowReverse) => FlexDirection::RowReverse,
			Some(K::ColumnReverse) => FlexDirection::ColumnReverse,
			_ => FlexDirection::Row,
		},
		flex_wrap: match cs.keyword(P::FlexWrap) {
			Some(K::Wrap) => FlexWrap::Wrap,
			Some(K::WrapReverse) => FlexWrap::WrapReverse,
			_ => FlexWrap::NoWrap,
		},
		flex_basis: c.dimension(cs.get(P::FlexBasis)),
		flex_grow: cs.number(P::FlexGrow).unwrap_or(0.0),
		flex_shrink: cs.number(P::FlexShrink).unwrap_or(1.0),
		grid_template_rows: c.track_list(cs.get(P::GridTemplateRows)),
		grid_template_columns: c.track_list(cs.get(P::GridTemplateColumns)),
		grid_auto_rows: c.tracks(cs.get(P::GridAutoRows)),
		grid_auto_columns: c.tracks(cs.get(P::GridAutoColumns)),
		grid_auto_flow: match cs.get(P::GridAutoFlow) {
			Value::Keyword(K::Column) => GridAutoFlow::Column,
			Value::Keyword(K::Dense) => GridAutoFlow::RowDense,
			Value::Keywords(_) => GridAutoFlow::ColumnDense,
			_ => GridAutoFlow::Row,
		},
		grid_row: grid_placement(cs.get(P::GridRow)),
		grid_column: grid_placement(cs.get(P::GridColumn)),
	};
	let Converter { table, handles, .. } = c;
	table.release(&old[handles.len().min(old.len())..]);
	(style, handles)
}

/// Resolved top/right/bottom/left of four longhands against `basis`.
pub(super) fn edges(cs: &ComputedStyle, props: [P; 4], basis: f32) -> gfx::Insets {
	let [t, r, b, l] = props.map(|p| cs.px(p, basis));
	gfx::Insets::new(t, r, b, l)
}

/// Border longhands in `[top, right, bottom, left]` order.
pub(super) const BORDER: [P; 4] =
	[P::BorderTopWidth, P::BorderRightWidth, P::BorderBottomWidth, P::BorderLeftWidth];
/// Padding longhands.
pub(super) const PADDING: [P; 4] =
	[P::PaddingTop, P::PaddingRight, P::PaddingBottom, P::PaddingLeft];
/// Margin longhands.
pub(super) const MARGIN: [P; 4] = [P::MarginTop, P::MarginRight, P::MarginBottom, P::MarginLeft];
