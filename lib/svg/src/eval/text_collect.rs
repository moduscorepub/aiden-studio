//! Collects the SVG text subtree and resolves its paints around the shared
//! layout.

use std::{mem, ops::Range, sync::Arc};

use aiden_color::Rgba;
use aiden_css::{Keyword as K, Property as P, Value};
use aiden_math::{Affine2, Rect};
use aiden_path::{DecorationStyle, FillRule, PathBuilder, Seg};

use super::{
	self as eval, Attr, DecorationLines, Draw, Element, ElementRef, Evaluator, GroupKind, Host,
	ResolvedFill, ResolvedStroke, Sink, Style, StyleColor, TextSource, TextStep,
	walk::{Environment, TransformInput, style_units, viewport_reference},
};
use crate::{
	text::{
		self, CharPosition, DecorationPaint, Shaper, TextDecoration, TextInput, TextLength, TextPath,
		TextPathInput, TextPathOffset, TextSpanInput, TextWritingMode,
	},
	units::{Axis, UnitsContext, parse_length, parse_length_list, parse_number, parse_number_list},
};

/// The `white-space` presentation hint of an SVG `xml:space` attribute.
/// Apply this below the element's authored CSS declarations.
pub fn xml_space(value: &str) -> Option<&'static str> {
	match value {
		"default" => Some("normal"),
		"preserve" => Some("pre"),
		_ => None,
	}
}

impl<'doc, H: Host> Evaluator<'doc, H> {
	pub(super) fn text<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		out: &mut S::Content,
		node: H::Node,
		style: H::Computed<'doc>,
		env: Environment<'_, S::Paint>,
		input: Option<TransformInput>,
	) {
		let Some(shaping) = draw.shaping.as_deref_mut() else {
			return;
		};
		self.host.begin_text(node);
		let mut transform = input
			.filter(|input| input.reference == eval::TransformReference::Viewport)
			.map_or(Affine2::IDENTITY, |input| {
				self.transform_in(node, &style, input, viewport_reference(env.units.viewport))
			});
		let mut env = env.transformed(transform);
		let vertical = eval::writing_mode(&style) != eval::WritingMode::HorizontalTb;
		let mut content = TextContent::new(vertical);
		let mut decoration = Decoration::default();
		if let Some(parent) = self.host.parent(node) {
			let style = self.definition_style_with(parent, env.units, |units, style| {
				decoration.apply(style, 0);
				style_units(units, style)
			});
			decoration.apply(&style, 0);
		}
		decoration.apply(&style, 0);
		content.styles.push(RunStyle {
			node,
			units: env.units.without_font_style(),
			path: TextPath::Linear,
			opacity: 1.0,
			baseline_shift: baseline_shift(&style, shaping),
			decoration,
			style,
		});
		self.text_children(node, 0, env.depth, env.instance, &mut content, shaping);
		let TextContent { text, mut runs, positions, styles, lengths, .. } = content;
		let root = &styles[0].style;
		let transform_input = input;
		let mut input = TextInput::<S::Paint> {
			rendering_mode: eval::text_rendering(root),
			writing_mode: if vertical {
				TextWritingMode::Vertical
			} else {
				TextWritingMode::Horizontal
			},
			direction: eval::direction(root),
			full_text: text,
			positions,
			lengths,
			spans: runs
				.iter_mut()
				.map(|(range, index)| styles[*index].span(mem::take(range)))
				.collect(),
			id: String::new(),
		};
		let track_clusters = draw.sink.text_clusters();
		let geometry_box =
			transform_input.filter(|input| input.reference != eval::TransformReference::Viewport);
		let Some(mut layout) = text::position_text(
			&input,
			shaping,
			env.absolute,
			track_clusters || geometry_box.is_some(),
		) else {
			return;
		};
		if let Some(input_box) = geometry_box {
			let reference = if input_box.reference == eval::TransformReference::Stroke {
				layout.stroke_reference_bounds(|index| {
					eval::reference_stroke(&styles[runs[index].1].style).map_or(0.0, |pen| pen.width)
				})
			} else {
				layout.bounding_box()
			};
			transform = self.transform_in(node, root, input_box, reference);
			env = env.transformed(transform);
			if transform != Affine2::IDENTITY {
				if input
					.spans
					.iter()
					.any(|span| matches!(span.text_path, TextPath::Path(_)))
				{
					// Curve measurement on textPath depends on the output scale.
					let Some(placed) =
						text::position_text(&input, shaping, env.absolute, track_clusters)
					else {
						return;
					};
					layout = placed;
				} else {
					layout.set_absolute(env.absolute);
				}
			}
		}
		let bbox = layout.bounding_box();
		let sources: Vec<_> = input
			.spans
			.iter_mut()
			.zip(runs)
			.map(|(span, (_, index))| {
				let data = &styles[index];
				let view = Environment { units: data.units(), ..env };
				self.text_paint(draw, span, &data.style, bbox, view);
				if !env.clip_only {
					span.ink = data.style.text_ink();
					for (paint, source) in span
						.decoration
						.paints
						.iter_mut()
						.zip(data.decoration.sources)
					{
						let Some(source) = source else { continue };
						if source.owner == index && source.color.is_none() {
							continue;
						}
						let owner = &styles[source.owner];
						let owner_env = Environment { units: owner.units(), ..env };
						let rule = eval::fill_rule(&owner.style, P::FillRule);
						let fill = if let Some(color) = source.color {
							Some(ResolvedFill {
								paint: draw.sink.solid(color),
								opacity: color.alpha(),
								rule,
							})
						} else {
							self.resolve_fill(draw, &owner.style, bbox, rule, owner_env)
						};
						let stroke = self.text_stroke(draw, &owner.style, bbox, owner_env);
						*paint = Some(DecorationPaint { fill, stroke });
					}
				}
				TextSource {
					node:           data.node,
					pointer_events: eval::pointer_events(&data.style),
				}
			})
			.collect();
		let mut body = S::Content::default();
		let step = TextStep {
			placement: env.placement(Affine2::IDENTITY),
			rendering: input.rendering_mode,
			clip_only: env.clip_only,
			input:     &input,
			layout:    &layout,
			sources:   &sources,
		};
		draw.sink.text(
			self.host,
			&mut body,
			node,
			&step,
			draw.shaping.as_deref_mut().expect("a shaping backend"),
		);
		if draw.sink.has_content(&body) {
			self.finish_group(
				draw,
				out,
				node,
				root,
				GroupKind::Leaf,
				Environment { units: styles[0].units(), ..env },
				transform,
				body,
				Some(bbox),
				None,
			);
		}
	}

	fn text_children(
		&self,
		node: H::Node,
		index: usize,
		depth: usize,
		instance: bool,
		content: &mut TextContent<'_, H::Node, H::Computed<'doc>>,
		shaping: &mut (impl Shaper + ?Sized),
	) {
		let run = &content.styles[index];
		let units = run.units;
		let on_path = !matches!(run.path, TextPath::Linear);
		let preserve = eval::preserves_spaces(&run.style);
		let element = self.element(node);
		let kind = self.host.kind(node);
		let positions = PositionList::new(element, run.units(), kind == Element::TextPath);
		let has_positions = !positions.is_empty();
		if has_positions {
			let start = content.positions.len() + usize::from(content.pending.is_some());
			content.lists.push((start, positions));
		}
		let start = content.text.len() + usize::from(content.pending.is_some());
		if kind == Element::Tref {
			if let Some(target) = self.href(node) {
				self.referenced_characters(target, index, preserve, on_path, depth + 1, content);
			}
			if has_positions {
				content.lists.pop();
			}
			return;
		}
		for child in self.host.children(node) {
			if self.exhausted.get() {
				break;
			}
			let kind = self.host.kind(child);
			if kind == Element::Characters {
				if let Some(value) = self.host.characters(child) {
					content.push(value, index, preserve, on_path);
				}
				continue;
			}
			if !matches!(kind, Element::Tspan | Element::A | Element::TextPath | Element::Tref)
				|| (kind == Element::TextPath && self.host.kind(node) != Element::Text)
				|| !self.conditions(child)
				|| !self.visit(depth + 1)
			{
				continue;
			}
			let parent = &content.styles[index];
			let style = self.style(child, &parent.style, &parent.units(), instance);
			if !eval::display(&style) {
				continue;
			}
			let child_units = style_units(units, &style);
			let path = if kind == Element::TextPath {
				self
					.text_path(child, &child_units)
					.map_or(TextPath::Invalid, |path| TextPath::Path(Arc::new(path)))
			} else {
				parent.path.clone()
			};
			let child_index = content.styles.len();
			let mut decoration = parent.decoration;
			decoration.apply(&style, child_index);
			let run = RunStyle {
				node: child,
				units,
				path,
				opacity: parent.opacity * eval::opacity(&style, P::Opacity),
				baseline_shift: parent.baseline_shift + baseline_shift(&style, shaping),
				decoration,
				style,
			};
			content.styles.push(run);
			self.text_children(child, child_index, depth + 1, instance, content, shaping);
		}
		if has_positions {
			content.lists.pop();
		}
		if start < content.text.len()
			&& let Some(length) = element.attr(Attr::TextLength)
			&& let Some(length) = parse_length(
				&length,
				if content.vertical { Axis::Y } else { Axis::X },
				&content.styles[index].units(),
			)
			&& length >= 0.0
			&& length.is_finite()
		{
			content.lengths.push(TextLength {
				range: start..content.text.len(),
				length,
				scale_ink: element.attr(Attr::LengthAdjust).as_deref().map(str::trim)
					== Some("spacingAndGlyphs"),
			});
		}
	}

	// Copy the referenced SVG subtree's literal character data. Do not
	// evaluate any elements there, including its own `tref` references.
	fn referenced_characters(
		&self,
		node: H::Node,
		run: usize,
		preserve: bool,
		on_path: bool,
		depth: usize,
		content: &mut TextContent<'_, H::Node, H::Computed<'doc>>,
	) {
		if !self.visit(depth) {
			return;
		}
		match self.host.kind(node) {
			Element::Characters => {
				if let Some(value) = self.host.characters(node) {
					content.push(value, run, preserve, on_path);
				}
			},
			Element::Title
			| Element::Desc
			| Element::Metadata
			| Element::NonElement
			| Element::Tref
			| Element::Foreign
			| Element::Other
			| Element::UnknownFilterPrimitive => {},
			_ => {
				for child in self.host.children(node) {
					if self.exhausted.get() {
						break;
					}
					self.referenced_characters(child, run, preserve, on_path, depth + 1, content);
				}
			},
		}
	}

	fn text_path(&self, node: H::Node, units: &UnitsContext) -> Option<TextPathInput> {
		let element = self.element(node);
		let inline_path = element.attr(Attr::Path).and_then(|data| {
			let mut path = PathBuilder::default();
			path.parse(&data);
			path.finish()
		});
		let (path, path_length) = if let Some(path) = inline_path {
			(path, None)
		} else {
			let target = self.href(node)?;
			let style = self.definition_style_with(target, *units, style_units);
			let path = self.outline(target, &style, *units)?;
			let transform = self
				.transform_input(target, &style)
				.map_or(Affine2::IDENTITY, |input| {
					let bounds = if input.reference == eval::TransformReference::Viewport {
						Rect::ZERO
					} else {
						self.host.tight_bounds(target, &path)
					};
					self.shape_transform(target, &style, input, units.viewport, &path, bounds)
				});
			let length = self
				.element(target)
				.attr(Attr::PathLength)
				.and_then(|length| parse_number(&length))
				.filter(|length| length.is_finite() && *length > 0.0);
			(path.transformed(&transform)?, length)
		};
		let mut from = Default::default();
		if !path.segs().iter().any(|&segment| match segment {
			Seg::Move(point) => {
				from = point;
				false
			},
			Seg::Line(point) => point != from,
			Seg::Quad(control, point) => control != from || point != from,
			Seg::Cubic(first, second, point) => first != from || second != from || point != from,
			Seg::Close => false,
		}) {
			return None;
		}
		let start_offset = element
			.attr(Attr::StartOffset)
			.and_then(|offset| {
				let offset = offset.trim();
				if let Some(percent) = offset.strip_suffix('%') {
					parse_number(percent).map(TextPathOffset::Percent)
				} else {
					parse_length(offset, Axis::Other, units).map(TextPathOffset::Length)
				}
			})
			.unwrap_or(TextPathOffset::Length(0.0));
		Some(TextPathInput {
			path,
			start_offset,
			path_length,
			reverse: element.attr(Attr::Side).as_deref().map(str::trim) == Some("right"),
			stretch: element.attr(Attr::Method).as_deref().map(str::trim) == Some("stretch"),
		})
	}

	fn text_paint<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		span: &mut TextSpanInput<S::Paint>,
		style: &impl Style,
		bbox: Rect,
		env: Environment<'_, S::Paint>,
	) {
		if env.clip_only {
			span.fill = Some(ResolvedFill {
				paint:   draw.sink.solid(StyleColor::Concrete(Rgba::BLACK)),
				opacity: 1.0,
				// Glyph outlines are wound for the non-zero rule; `clip-rule` must
				// not punch holes where glyphs or spans overlap.
				rule:    FillRule::NonZero,
			});
			return;
		}
		span.fill = self.resolve_fill(draw, style, bbox, eval::fill_rule(style, P::FillRule), env);
		span.stroke = self.text_stroke(draw, style, bbox, env);
	}

	fn text_stroke<S: Sink<H>>(
		&self,
		draw: &mut Draw<'_, '_, '_, H, S>,
		style: &impl Style,
		bbox: Rect,
		env: Environment<'_, S::Paint>,
	) -> Option<ResolvedStroke<S::Paint>> {
		if env.geometry_only && draw.sink.reference_strokes() {
			return Some(ResolvedStroke {
				paint:          draw.sink.solid(StyleColor::Concrete(Rgba::BLACK)),
				opacity:        1.0,
				viewport_space: false,
				style:          eval::reference_stroke(style)?,
			});
		}
		let width = eval::stroke_width(style);
		if width <= 0.0 {
			return None;
		}
		self
			.resolve_paint(draw, eval::paint(style, P::Stroke), bbox, env)
			.map(|(paint, alpha)| ResolvedStroke {
				paint,
				opacity: eval::opacity(style, P::StrokeOpacity) * alpha,
				viewport_space: eval::non_scaling_stroke(style),
				style: eval::stroke_pen(style, width, || 1.0),
			})
	}
}

fn baseline_shift(style: &impl Style, shaping: &mut (impl Shaper + ?Sized)) -> f32 {
	let direction = match eval::keyword(style, P::BaselineShift) {
		Some(K::Sub) => -1.0,
		Some(K::Super) => 1.0,
		Some(K::Baseline) => return 0.0,
		_ => return eval::length(style, P::BaselineShift, style.font_size()).unwrap_or_default(),
	};
	let mut font = eval::font(style);
	if let Some(fallback) = shaping.default_family()
		&& !font.families.contains(fallback)
	{
		font.families.push(fallback.clone());
	}
	let metrics = shaping.metrics(None, &font, style.font_size());
	direction * f32::midpoint(metrics.ascent, metrics.descent)
}

struct RunStyle<'u, N, C> {
	node:           N,
	style:          C,
	units:          UnitsContext<'u>,
	path:           TextPath,
	opacity:        f32,
	decoration:     Decoration,
	baseline_shift: f32,
}

impl<N, C: Style> RunStyle<'_, N, C> {
	fn units(&self) -> UnitsContext<'_> {
		style_units(self.units, &self.style)
	}

	fn span<Server>(&self, range: Range<usize>) -> TextSpanInput<Server> {
		let style = &self.style;
		let [underline, overline, line_through] =
			self.decoration.sources.map(|source| source.is_some());
		TextSpanInput {
			range,
			font: eval::font(style),
			font_size: style.font_size(),
			letter_spacing: eval::spacing(style, P::LetterSpacing),
			word_spacing: eval::spacing(style, P::WordSpacing),
			visible: eval::visible(style),
			fill: None,
			ink: Default::default(),
			stroke: None,
			paint_order: eval::paint_order(eval::paint_sequence(style)),
			opacity: self.opacity,
			text_anchor: eval::text_anchor(style),
			dominant_baseline: eval::dominant_baseline(style),
			alignment_baseline: eval::alignment_baseline(style),
			baseline_shift: self.baseline_shift,
			decoration: TextDecoration {
				underline,
				overline,
				line_through,
				styles: self
					.decoration
					.sources
					.map(|source| source.map_or_default(|source| source.style)),
				..TextDecoration::default()
			},
			text_path: self.path.clone(),
			small_caps: eval::small_caps(style),
		}
	}
}

#[derive(Clone, Copy)]
struct DecorationSource {
	owner: usize,
	color: Option<StyleColor>,
	style: DecorationStyle,
}

#[derive(Clone, Copy, Default)]
struct Decoration {
	sources: [Option<DecorationSource>; 3],
}

impl Decoration {
	fn apply(&mut self, style: &impl Style, owner: usize) {
		let DecorationLines { underline, overline, line_through } = eval::decoration_lines(style);
		if underline || overline || line_through {
			// An authored color paints the lines. `currentcolor`, the initial
			// value, leaves them to the owner's fill and stroke.
			let color = match style.get(P::TextDecorationColor) {
				Value::Color(color) => Some(StyleColor::Concrete(*color)),
				_ => None,
			};
			let line_style = eval::decoration_style(style)
				.name()
				.parse()
				.unwrap_or_default();
			for (source, enabled) in self
				.sources
				.iter_mut()
				.zip([underline, overline, line_through])
			{
				if enabled {
					*source = Some(DecorationSource { owner, color, style: line_style });
				}
			}
		}
	}
}

struct TextContent<'u, N, C> {
	text:      String,
	positions: Vec<CharPosition>,
	runs:      Vec<(Range<usize>, usize)>,
	styles:    Vec<RunStyle<'u, N, C>>,
	lengths:   Vec<TextLength>,
	lists:     Vec<(usize, PositionList)>,
	pending:   Option<(CharPosition, usize)>,
	vertical:  bool,
}

impl<N, C> TextContent<'_, N, C> {
	const fn new(vertical: bool) -> Self {
		Self {
			text: String::new(),
			positions: Vec::new(),
			runs: Vec::new(),
			styles: Vec::new(),
			lengths: Vec::new(),
			lists: Vec::new(),
			pending: None,
			vertical,
		}
	}

	fn position(&self, on_path: bool) -> CharPosition {
		let index = self.positions.len();
		let mut pos = CharPosition::default();
		for (start, list) in &self.lists {
			let Some(i) = index.checked_sub(*start) else {
				continue;
			};
			pos.x = list.x.get(i).copied().or(pos.x);
			pos.y = list.y.get(i).copied().or(pos.y);
			pos.dx = list.dx.get(i).copied().unwrap_or(pos.dx);
			pos.dy = list.dy.get(i).copied().unwrap_or(pos.dy);
			pos.rotate = list
				.rotate
				.get(i)
				.or_else(|| list.rotate.last())
				.copied()
				.or(pos.rotate);
		}
		if on_path {
			// The inline absolute coordinate seeks along the path; ignore the
			// other one.
			if self.vertical {
				pos.x = None;
			} else {
				pos.y = None;
			}
		}
		pos
	}

	fn push(&mut self, value: &str, run: usize, preserve: bool, on_path: bool) {
		for ch in value.chars() {
			let ch = match ch {
				'\t' | '\r' | '\n' => ' ',
				ch => ch,
			};
			if ch == ' ' && !preserve {
				if !self.text.is_empty() && !self.text.ends_with(' ') {
					let leaves_vertical_path = self.vertical
						&& !on_path
						&& self.pending.is_some_and(|(_, owner)| {
							matches!(self.styles[owner].path, TextPath::Path(_))
						});
					// When both sides of a vertical path exit supply whitespace,
					// the collapsed space starts the straight column rather than
					// becoming the last cluster (and endpoint) on the curve.
					if self.pending.is_none() || leaves_vertical_path {
						self.pending = Some((self.position(on_path), run));
					}
				}
				continue;
			}
			if let Some((pos, owner)) = self.pending.take() {
				self.push_char(' ', pos, owner);
			}
			self.push_char(ch, self.position(on_path), run);
		}
	}

	fn push_char(&mut self, ch: char, position: CharPosition, run: usize) {
		let start = self.text.len();
		self.text.push(ch);
		self.positions.push(position);
		if let Some((range, previous)) = self.runs.last_mut()
			&& *previous == run
		{
			range.end = self.text.len();
		} else {
			self.runs.push((start..self.text.len(), run));
		}
	}
}

struct PositionList {
	x:      Vec<f32>,
	y:      Vec<f32>,
	dx:     Vec<f32>,
	dy:     Vec<f32>,
	rotate: Vec<f32>,
}

impl PositionList {
	fn new<H: Host>(node: ElementRef<'_, H>, units: UnitsContext, text_path: bool) -> Self {
		let lengths = |name, axis| {
			node
				.attr(name)
				.map_or_else(Vec::new, |value| parse_length_list(&value, axis, &units))
		};
		Self {
			x:      if text_path {
				Vec::new()
			} else {
				lengths(Attr::X, Axis::X)
			},
			y:      if text_path {
				Vec::new()
			} else {
				lengths(Attr::Y, Axis::Y)
			},
			dx:     if text_path {
				Vec::new()
			} else {
				lengths(Attr::Dx, Axis::X)
			},
			dy:     if text_path {
				Vec::new()
			} else {
				lengths(Attr::Dy, Axis::Y)
			},
			rotate: if text_path {
				Vec::new()
			} else {
				node
					.attr(Attr::Rotate)
					.map_or_else(Vec::new, |value| parse_number_list(&value))
			},
		}
	}

	const fn is_empty(&self) -> bool {
		self.x.is_empty()
			&& self.y.is_empty()
			&& self.dx.is_empty()
			&& self.dy.is_empty()
			&& self.rotate.is_empty()
	}
}
