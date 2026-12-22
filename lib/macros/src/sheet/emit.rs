//! Emit the parser's own types, with static storage instead of heap buffers.
//! Exhaustive destructuring makes new CSS fields and variants build errors
//! until they have an initializer here.

use std::ops::Deref;

use proc_macro2::TokenStream;
use quote::{ToTokens, format_ident, quote};
use aiden_css as css;

/// The validator keeps ignored properties for type checking. The loader drops
/// them, along with rules that have no remaining declarations.
pub(super) fn stylesheet(mut sheet: css::Stylesheet) -> TokenStream {
	let kept = |decl: &css::Declaration| {
		!matches!(&decl.value, css::DeclValue::Custom { name, .. }
			if css::IGNORED_PROPERTIES.contains(&name.as_str()))
	};
	sheet.rules.to_mut().retain_mut(|rule| {
		rule.declarations.to_mut().retain(kept);
		!rule.declarations.is_empty()
	});
	for frame in sheet.keyframes.iter_mut().flat_map(|k| &mut k.frames) {
		frame.declarations.to_mut().retain(kept);
	}
	sheet.emit()
}

trait Emit {
	fn emit(&self) -> TokenStream;
}

macro_rules! literals {
	($($ty:ty),*) => {$(
		impl Emit for $ty {
			fn emit(&self) -> TokenStream { self.to_token_stream() }
		}
	)*};
}

literals!(bool, u8, u16, u32, usize, i16, i32);

impl Emit for css::CssText {
	fn emit(&self) -> TokenStream {
		let text = self.as_str();
		quote!(__css::CssText::Static(#text))
	}
}

impl Emit for f32 {
	fn emit(&self) -> TokenStream {
		// Includes signed zero and `animation-iteration-count: infinite`.
		let bits = self.to_bits();
		quote!(::core::primitive::f32::from_bits(#bits))
	}
}

impl<T: Emit> Emit for Option<T> {
	fn emit(&self) -> TokenStream {
		if let Some(item) = self {
			let item = item.emit();
			quote!(::core::option::Option::Some(#item))
		} else {
			quote!(::core::option::Option::None)
		}
	}
}

impl<A: Emit, B: Emit> Emit for (A, B) {
	fn emit(&self) -> TokenStream {
		let a = self.0.emit();
		let b = self.1.emit();
		quote!((#a, #b))
	}
}

impl Emit for (css::SizeAxis, css::SizeComparison, css::SizeThreshold) {
	fn emit(&self) -> TokenStream {
		let axis = self.0.emit();
		let comparison = self.1.emit();
		let threshold = self.2.emit();
		quote!((#axis, #comparison, #threshold))
	}
}

impl<T: Emit, const N: usize> Emit for [T; N] {
	fn emit(&self) -> TokenStream {
		let items = self.iter().map(Emit::emit);
		quote!([#(#items),*])
	}
}

// Explicit statics also work for drop types containing const calls, such as
// a ClipPath containing PathData, where temporary promotion isn't available.
macro_rules! indirect {
	($($ty:ty => $target:expr),*) => {$(
		impl Emit for css::CssBox<$ty> {
			fn emit(&self) -> TokenStream {
				let item = (**self).emit();
				let ty = $target;
				quote!({
					static NODE: #ty = #item;
					__css::CssBox::Static(&NODE)
				})
			}
		}
	)*};
}

indirect!(
	css::Calc => quote!(__css::Calc),
	css::ClipPath => quote!(__css::ClipPath),
	css::TrackSize => quote!(__css::TrackSize),
	(css::CssText, css::PaintFallback) => quote!((__css::CssText, __css::PaintFallback))
);

impl<T: Emit> Emit for [T] {
	fn emit(&self) -> TokenStream {
		let items = self.iter().map(Emit::emit);
		quote!(&[#(#items),*])
	}
}

impl<T: Emit, O: Deref<Target = [T]>> Emit for css::Storage<[T], O> {
	fn emit(&self) -> TokenStream {
		let items = self[..].emit();
		// Name the variant directly, not through an alias: rustc extends
		// temporary lifetimes through enum construction, not function calls.
		quote!(__css::Storage::Static(#items))
	}
}

impl Emit for css::Stylesheet {
	fn emit(&self) -> TokenStream {
		let Self { rules, keyframes, font_faces, layers } = self;
		// Give each rule its own inference context. One giant initializer
		// makes rustc type-check thousands of unrelated values together.
		let rules = rules.iter().map(|rule| {
			let rule = rule.emit();
			quote!({ const RULE: __css::StyleRule = #rule; RULE })
		});
		let keyframes = keyframes.emit();
		let font_faces = font_faces.emit();
		let layers = layers.emit();
		quote!(__css::Stylesheet {
			rules: __css::Storage::Static(&[#(#rules),*]),
			keyframes: #keyframes,
			font_faces: #font_faces,
			layers: #layers,
		})
	}
}

macro_rules! records {
	($($ty:ident { $($field:ident),+ })*) => {$(
		impl Emit for css::$ty {
			fn emit(&self) -> TokenStream {
				let Self { $($field),+ } = self;
				$(let $field = $field.emit();)+
				quote!(__css::$ty { $($field: #$field),+ })
			}
		}
	)*};
}

macro_rules! enums {
	($($ty:ident {
		$($variant:ident $(($($arg:ident),+))? $({ $($field:ident),+ })?),* $(,)?
		$(; $runtime:pat)?
	})*) => {$(
		impl Emit for css::$ty {
			fn emit(&self) -> TokenStream {
				match self {
					$(Self::$variant $(($($arg),+))? $({ $($field),+ })? => {
						$($(let $arg = $arg.emit();)+)?
						$($(let $field = $field.emit();)+)?
						quote!(__css::$ty::$variant $(($(#$arg),+))? $({ $($field: #$field),+ })?)
					},)*
					$($runtime => unreachable!("runtime-only value in a linked stylesheet"),)?
				}
			}
		}
	)*};
}

records! {
	StyleRule {
		selectors, declarations, media,
		conditions, starting, layer, line, column
	}
	Keyframes { name, frames }
	Keyframe { offsets, declarations }
	FontFace { family, src, weight }
	Layer { parent, name }
	ContainerQuery { name, bounds }
	Selector { parts, pseudo_element, specificity }
	Compound { tag, id, classes, attrs, pseudo }
	AttrSelector { name, op, value, case_insensitive }
	Position { x, y }
	ColorStop { color, position }
	LinearGradient { interpolation, direction, stops, repeating }
	RadialGradient {
		interpolation, shape, size,
		position, stops, repeating
	}
	ConicGradient { interpolation, from, position, stops, repeating }
	BgRepeat { x, y }
	Shadow { inset, x, y, blur, spread, color }
	Glass { frost, formed, tint }
	InsetRect { top, right, bottom, left, radii }
	ClipPath { reference, shape }
	TrackList { tracks, repeat }
}

enums! {
	RuleCondition { Scope { roots, limits }, Container(query) }
	SizeThreshold { Px(px), Deferred(text) }
	PseudoClass {
		Scope, Host, Hover, Active, Focus, FocusVisible, FocusWithin, FirstChild, LastChild, OnlyChild,
		NthChild(n, of), NthLastChild(n, of),
		NthOfType(n), NthLastOfType(n), Root, Empty, Checked, Disabled, BackdropDark,
		BackdropLight, BackdropBusy, Not(list), Is(list),
		Where(list), Has(list)
	}
	PseudoElement {
		Before, After, Placeholder, Selection, Marker, WebkitScrollbar, SpellingError, Highlight(name)
	}
	DeclValue { Value(value), Unresolved(text), Custom { name, value }; Self::Bound(_) }
	Value {
		CaretAnimation(times), Time(seconds), LengthPair(pair),
		NumberPair(pair), TextFit(fit), Wide(wide), Keyword(keyword),
		Length(length), Number(n), Integer(n), Percentage(p), Color(color),
		Url(url), PaintUrl(paint), SvgPath(path),
		Position(position), Radius(x, y), Images(list),
		Positions(list), Sizes(list), Repeats(list),
		Keywords(list), Shadows(list), Transforms(list),
		Filters(list), Timings(list), Times(list),
		TransitionProperties(list), AnimationNames(list),
		IterationCounts(list), Timelines(list), Ranges(list),
		GridTracks(tracks), GridPlacement(start, end), FontFamilies(list),
		FontLigatures(flags), FontVariations(list), FontOblique(angle),
		Content(list), Dashes(list), ClipPath(path),
		Idents(list), Colors(list), Str(text), Remembered(length)
		; Self::Native(_) | Self::Ident(_)
	}
	Length {
		Px(n), Percent(n), Em(n), Rem(n), Ex(n), Ch(n), Cap(n), Ic(n),
		Lh(n), Rlh(n), Vw(n), Vh(n), Vmin(n), Vmax(n), Vi(n), Vb(n),
		Calc(expr)
	}
	Calc {
		Leaf(length), Number(n), Sum(a, b), Difference(a, b),
		Product(a, b), Quotient(a, b), Min(terms), Max(terms)
	}
	RadialSize { ClosestSide, ClosestCorner, FarthestSide, FarthestCorner, Circle(r), Ellipse(x, y) }
	Image {
		None, Url(url), Linear(gradient), Radial(gradient), Conic(gradient)
		; Self::Registered { .. } | Self::Paint { .. }
	}
	BgSize { Cover, Contain, Explicit(width, height) }
	FilterFn {
		Blur(length), Brightness(n), Contrast(n), Grayscale(n), HueRotate(n),
		Invert(n), Opacity(n), Saturate(n), Sepia(n), DropShadow(shadow),
		Url(url), Glass(glass); Self::Registered { .. }
	}
	ShapeRadius { ClosestSide, FarthestSide, Length(length) }
	ClipShape {
		Inset(rect), Circle(radius, position),
		Ellipse(x, y, position), Polygon(rule, points),
		Path(rule, data)
	}
	TrackSize {
		Length(length), Fr(n), Auto, MinContent, MaxContent,
		MinMax(min, max), FitContent(len)
	}
	FontFamily { Named(name), Generic(family) }
	ContentItem { Str(text), Attr(name) }
	Timeline { Auto, None, Named(name), Scroll(scroller, axis) }
	TransformOp {
		Translate(x, y, z), Scale(x, y, z),
		Rotate { x, y, z, angle }, Skew(v), Perspective(depth),
		Matrix(matrix); Self::Interpolated { .. }
	}
}

records! {
	Declaration { property, value, important }
	MediaQuery { max_width, max_height, reduced_motion, reduced_transparency, increased_contrast, color_scheme, never_matches }
	Nth { a, b }
	AutoRepeat { fit, start, end }
	TextFit { mode, target, limit }
	Vec2 { x, y }
}

enums! {
	Scheme { Light, Dark }
	SizeAxis { Width, Height, Inline, Block }
	SizeComparison { Less, AtMost, Equal, AtLeast, Greater }
	Combinator { Descendant, Part, Child, NextSibling, SubsequentSibling }
	AttrOp { Exists, Equals, Includes, DashMatch, Prefix, Suffix, Substring }
	CssWide { Inherit, Initial, Unset }
	LinearDirection { Angle(angle), Corner { right, bottom } }
	GradientInterpolation { Srgb, LinearSrgb }
	RadialShape { Circle, Ellipse }
	RepeatStyle { Repeat, NoRepeat, Space, Round }
	ClipBox { Border, Padding, Content, Margin, Fill, Stroke, View }
	FillRule { NonZero, EvenOdd }
	PathCommand {
		Move(p), Line(p), Horizontal(x), Vertical(y), Cubic(a, b, p), SmoothCubic(b, p), Quad(a, p),
		SmoothQuad(p), Arc { radii, rotate, large, sweep, end }, Close
	}
	GridLine { Auto, Line(n), Span(n) }
	GenericFamily {
		Serif, SansSerif, Monospace, Cursive, Fantasy, SystemUi, UiMonospace, UiSansSerif, UiSerif, UiRounded
	}
	FitMode { Grow, Shrink }
	FitTarget { Consistent, PerLine, PerLineAll }
	TransitionTarget { All, None, Property(property), Unknown(name) }
	Scroller { Nearest, Root, Itself }
	ScrollAxis { Block, Inline, X, Y }
	PaintFallback { None, CurrentColor, Color(color) }
	StepPosition { JumpStart, JumpEnd, JumpNone, JumpBoth }
	TimingFunction { Linear, CubicBezier(a, b, c, d), Steps(n, pos), Spring { duration, bounce } }
}

impl Emit for css::Keyword {
	fn emit(&self) -> TokenStream {
		let name = format_ident!("{}", self.rust_name());
		quote!(__css::Keyword::#name)
	}
}

impl Emit for css::Property {
	fn emit(&self) -> TokenStream {
		let name = format_ident!("{}", self.rust_name());
		quote!(__css::Property::#name)
	}
}

impl Emit for css::HighlightName {
	fn emit(&self) -> TokenStream {
		let name = self.name();
		let text: &str = &name;
		quote!(__css::HighlightName::from_static(#text))
	}
}

impl Emit for css::Ligatures {
	fn emit(&self) -> TokenStream {
		let bits = self.bits();
		quote!(__css::Ligatures::from_bits(#bits))
	}
}

impl Emit for css::Rgba {
	fn emit(&self) -> TokenStream {
		let channels = self.0.emit();
		quote!(__css::Rgba(#channels))
	}
}

impl Emit for css::PathData {
	fn emit(&self) -> TokenStream {
		let commands = self.commands().emit();
		quote!(__css::PathData::from_static(#commands))
	}
}

impl Emit for css::Mat4 {
	fn emit(&self) -> TokenStream {
		let elements = self.to_cols_array().emit();
		quote!(__css::Mat4::from_cols_array(&#elements))
	}
}

impl Emit for css::Transform {
	fn emit(&self) -> TokenStream {
		let ops = self.iter().map(|op| op.emit());
		quote!({
			static OPS: &[__css::TransformOp] = &[#(#ops),*];
			__css::Transform::from_static(&OPS)
		})
	}
}
