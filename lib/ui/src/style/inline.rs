//! Inline style (`el.style`): the flat [`InlineStyle`] a node holds and the
//! [`Style`] writer apps set it through.
//!
//! The longhands apps drive per frame (`top`, `width`, `opacity`, …) live in
//! typed slots and `transform` in its own list, so a per-frame write stores a
//! number instead of formatting and re-parsing CSS text; every other
//! declaration stays a [`Declaration`] in `rest`.
//!
//! ```ignore
//! ui.style(row).set(P::Top, y).set(P::Height, h).var("--depth", depth);
//! ```

use std::{
	fmt::{self, Write as _},
	mem,
};

use aiden_color::Rgba;
use aiden_math::FiniteF32;

use crate::{
	Dirty, Document, NodeId,
	css::{self, CssWide, DeclValue, Declaration, Keyword, Length, Property, Transform, Value},
};

/// A value an inline slot holds: what the slotted longhands' grammars produce.
#[derive(Clone, Debug, PartialEq)]
enum SlotValue {
	Length(Length),
	Number(f32),
	Integer(i32),
	Keyword(Keyword),
	Wide(CssWide),
}

impl SlotValue {
	/// The slot form of `value`; `Err` hands back a value no slot holds.
	fn from_value(value: Value) -> Result<Self, Value> {
		Ok(match value {
			Value::Length(l) => Self::Length(l),
			Value::Number(n) => Self::Number(n),
			Value::Integer(i) => Self::Integer(i),
			Value::Keyword(k) => Self::Keyword(k),
			Value::Wide(w) => Self::Wide(w),
			other => return Err(other),
		})
	}

	fn into_value(self) -> Value {
		match self {
			Self::Length(l) => Value::Length(l),
			Self::Number(n) => Value::Number(n),
			Self::Integer(i) => Value::Integer(i),
			Self::Keyword(k) => Value::Keyword(k),
			Self::Wide(w) => Value::Wide(w),
		}
	}
}

/// Declares [`Slots`]: one typed field per `field => Property` row.
macro_rules! slots {
	($($field:ident => $property:ident;)*) => {
		/// Typed values of the slotted longhands.
		#[derive(Clone, Debug, Default, PartialEq)]
		struct Slots {
			$($field: Option<SlotValue>,)*
		}

		impl Slots {
			const PROPERTIES: &'static [Property] = &[$(Property::$property,)*];

			/// The slot of `property`, if it has one.
			const fn slot_mut(&mut self, property: Property) -> Option<&mut Option<SlotValue>> {
				match property {
					$(Property::$property => Some(&mut self.$field),)*
					_ => None,
				}
			}

			const fn get(&self, property: Property) -> Option<&SlotValue> {
				match property {
					$(Property::$property => self.$field.as_ref(),)*
					_ => None,
				}
			}

			/// The longhands with a value, in row order.
			fn slotted(&self) -> impl Iterator<Item = Property> + '_ {
				[$((Property::$property, self.$field.is_some()),)*]
					.into_iter()
					.filter_map(|(p, set)| set.then_some(p))
			}

			const fn is_empty(&self) -> bool {
				true $(&& self.$field.is_none())*
			}

			/// Whether `property` has a slot.
			const fn has(property: Property) -> bool {
				matches!(property, $(Property::$property)|*)
			}

			fn len(&self) -> usize {
				0 $(+ usize::from(self.$field.is_some()))*
			}
		}
	};
}

slots! {
	top => Top;
	right => Right;
	bottom => Bottom;
	left => Left;
	width => Width;
	height => Height;
	min_width => MinWidth;
	min_height => MinHeight;
	max_width => MaxWidth;
	max_height => MaxHeight;
	opacity => Opacity;
	z_index => ZIndex;
	display => Display;
	visibility => Visibility;
	font_size => FontSize;
}

/// An element's inline declarations (`el.style`): typed slots for the
/// longhands apps drive per frame, every other declaration in `rest`.
///
/// A longhand lives in one place: its slot (or `transform`) while it has a
/// typed normal-priority value, else `rest`. A physical value that could
/// compete with a flow-relative declaration also stays in `rest`, so the
/// cascade sees both in source order before it knows their final axes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineStyle {
	slots:     Slots,
	/// `transform` (`none` is the empty list).
	transform: Option<Transform>,
	/// Other longhands, `var()` text (shorthands included), `!important`
	/// declarations and custom properties, in source order.
	rest:      Box<[Declaration]>,
}

impl InlineStyle {
	/// No declarations; build on it with [`Self::with`].
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Whether nothing is declared.
	#[must_use]
	pub fn is_empty(&self) -> bool {
		self.slots.is_empty() && self.transform.is_none() && self.rest.is_empty()
	}

	/// Number of declarations.
	#[must_use]
	pub fn len(&self) -> usize {
		self.slots.len() + usize::from(self.transform.is_some()) + self.rest.len()
	}

	/// Every declaration: slots in row order, `transform`, then the rest (for
	/// tests and dumps).
	#[must_use]
	pub fn declarations(&self) -> Vec<Declaration> {
		self
			.slotted()
			.filter_map(|property| {
				Some(Declaration {
					property,
					value: DeclValue::Value(self.value(property)?),
					important: false,
				})
			})
			.chain(self.rest.iter().cloned())
			.collect()
	}

	/// The typed value of slotted longhand `property` (or `transform`).
	pub(crate) fn value(&self, property: Property) -> Option<Value> {
		if property == Property::Transform {
			return self.transform.clone().map(Value::Transforms);
		}
		self.slots.get(property).cloned().map(SlotValue::into_value)
	}

	/// Whether an inline declaration could set this longhand before cascade.
	pub(super) fn may_declare(&self, property: Property) -> bool {
		self.slots.get(property).is_some()
			|| (property == Property::Transform && self.transform.is_some())
			|| self.rest.iter().any(|d| {
				d.property == property
					|| d.property == Property::All
					|| d.property.longhands().contains(&property)
			})
	}

	/// The longhands held typed: slots, then `transform`.
	pub(crate) fn slotted(&self) -> impl Iterator<Item = Property> + '_ {
		self
			.slots
			.slotted()
			.chain(self.transform.is_some().then_some(Property::Transform))
	}

	/// Declarations not held typed, in source order.
	pub(crate) fn rest(&self) -> &[Declaration] {
		&self.rest
	}

	/// `property` set to a typed value; see [`Style::set`].
	#[must_use]
	pub fn with(mut self, property: Property, value: impl Into<Value>) -> Self {
		self.set(property, value.into());
		self
	}

	/// A longhand that follows the element's theme; see [`Style::bind`].
	#[must_use]
	pub fn with_binding(mut self, property: Property, binding: impl css::Binding) -> Self {
		self.assign(Declaration::bound(property, binding));
		self
	}

	/// Custom property `name` set; see [`Style::var`].
	#[must_use]
	pub fn with_var<'v>(mut self, name: &str, value: impl Into<VarValue<'v>>) -> Self {
		self.set_var(name, &value.into());
		self
	}

	/// `property` set from CSS text; see [`Style::text`].
	#[must_use]
	pub fn with_text(mut self, property: Property, css: &str) -> Self {
		self.set_text(property, css);
		self
	}

	/// Adds one declaration as the latest; whether anything changed.
	fn assign(&mut self, d: Declaration) -> bool {
		let property = d.property;
		if let Some(name) = custom_name(&d).map(str::to_owned) {
			return self.replace_rest(d, |e| custom_name(e) == Some(&name));
		}
		let ordered = property == Property::All || declares_logical(property);
		if ordered {
			self.order_competing_slots(property);
		}
		if ordered
			|| self
				.rest
				.iter()
				.any(|e| competes_with_ordered(e.property, property))
		{
			return self.append_ordered(d);
		}
		if d.important || matches!(d.value, DeclValue::Unresolved(_) | DeclValue::Bound(_)) {
			return self.assign_deferred(d);
		}
		let DeclValue::Value(value) = d.value else {
			unreachable!("custom and unresolved declarations returned above")
		};
		let value = match value {
			Value::Transforms(list) if property == Property::Transform => {
				let removed = self.remove_rest(|e| e.property == property && !e.important);
				let changed = self.transform.as_ref() != Some(&list);
				self.transform = Some(list);
				return changed || removed;
			},
			value if Slots::has(property) => match SlotValue::from_value(value) {
				Ok(value) => {
					let removed = self.remove_rest(|e| e.property == property && !e.important);
					let slot = self.slots.slot_mut(property).expect("slotted longhand");
					let changed = slot.as_ref() != Some(&value);
					*slot = Some(value);
					return changed || removed;
				},
				Err(value) => value,
			},
			value => value,
		};
		let cleared = self.clear_typed(&[property]);
		let d = Declaration { property, value: DeclValue::Value(value), important: false };
		self.replace_rest(d, |e| e.property == property && !e.important) || cleared
	}

	/// Move the earlier physical slots an alias can address before it in
	/// declaration order. The other typed slots stay fast.
	fn order_competing_slots(&mut self, ordered: Property) {
		let mut rest = None;
		let mut move_to_rest = |property, value| {
			rest
				.get_or_insert_with(|| mem::take(&mut self.rest).into_vec())
				.push(Declaration { property, value: DeclValue::Value(value), important: false });
		};
		for &physical in Slots::PROPERTIES {
			if competes_with_ordered(ordered, physical)
				&& let Some(value) = self.slots.slot_mut(physical).and_then(Option::take)
			{
				move_to_rest(physical, value.into_value());
			}
		}
		if ordered == Property::All
			&& let Some(transform) = self.transform.take()
		{
			move_to_rest(Property::Transform, Value::Transforms(transform));
		}
		if let Some(rest) = rest {
			self.rest = rest.into_boxed_slice();
		}
	}

	/// Inserts a declaration at its actual position relative to competing
	/// aliases, without changing its priority or dropping shorthand parts.
	fn append_ordered(&mut self, d: Declaration) -> bool {
		let old = self
			.rest
			.iter()
			.position(|old| old.property == d.property && old.important == d.important);
		if let Some(old) = old {
			let rest = &mut self.rest[old..];
			if rest.len() == 1 && rest[0] == d {
				return false;
			}
			rest[0] = d;
			rest.rotate_left(1);
		} else {
			self.push_rest(d);
		}
		true
	}

	/// Adds an important or deferred declaration, replacing the longhands
	/// it covers at the same priority.
	fn assign_deferred(&mut self, d: Declaration) -> bool {
		let property = d.property;
		let covered = covered(&property);
		let cleared = !d.important && self.clear_typed(covered);
		let replaced = |e: &Declaration| {
			e.important == d.important && (e.property == property || covered.contains(&e.property))
		};
		if self.rest.contains(&d) && !self.rest.iter().any(|e| e != &d && replaced(e)) {
			return cleared;
		}
		self.remove_rest(replaced);
		self.push_rest(d);
		true
	}

	/// Sets typed longhand `property`; whether anything changed.
	fn set(&mut self, property: Property, value: Value) -> bool {
		typed_declaration(property, value).is_some_and(|decl| self.assign(decl))
	}

	/// Removes `property` (a shorthand: its longhands too).
	fn clear(&mut self, property: Property) -> bool {
		let covered = covered(&property);
		let changed = self.clear_typed(covered);
		self.remove_rest(|e| e.property == property || covered.contains(&e.property)) || changed
	}

	/// Sets `property` from CSS text (shorthands expand; `var()` resolves in
	/// the cascade); blank text removes it.
	fn set_text(&mut self, property: Property, css: &str) -> bool {
		debug_assert!(property != Property::Custom, "custom properties go through `var`");
		if css.trim().is_empty() {
			return self.clear(property);
		}
		let declarations = match css::parse_inline_value(property, css) {
			Ok(declarations) => declarations,
			Err(error) => {
				debug_assert!(false, "invalid {}: {css:?}: {error:?}", property.name());
				return false;
			},
		};
		declarations
			.into_iter()
			.fold(false, |changed, d| self.assign(d) | changed)
	}

	/// Sets custom property `name`, rewriting its text in place.
	fn set_var(&mut self, name: &str, value: &VarValue<'_>) -> bool {
		debug_assert!(name.starts_with("--"), "custom property {name:?} lacks `--`");
		let admitted = match value {
			VarValue::Number(n) => FiniteF32::new(*n).is_some(),
			VarValue::Milliseconds(ms) => ms.is_finite(),
			VarValue::Length(l) => finite_length(l),
			VarValue::Color(_) | VarValue::Quoted(_) | VarValue::Text(_) => true,
		};
		if !admitted {
			return false;
		}
		let existing = self.rest.iter_mut().find_map(|e| match &mut e.value {
			DeclValue::Custom { name: n, value } if n.as_str() == name => Some(value),
			_ => None,
		});
		if let Some(text) = existing {
			let mut matcher = TextMatch { rest: text, same: true };
			let _ = write!(matcher, "{value}");
			if matcher.same && matcher.rest.is_empty() {
				return false;
			}
			if let css::CssText::Owned(buffer) = text {
				buffer.clear();
				let _ = write!(buffer, "{value}");
			} else {
				*text = value.to_string().into();
			}
			return true;
		}
		self.push_rest(Declaration {
			property:  Property::Custom,
			value:     DeclValue::Custom { name: name.into(), value: value.to_string().into() },
			important: false,
		});
		true
	}

	/// Removes custom property `name`.
	fn clear_var(&mut self, name: &str) -> bool {
		self.remove_rest(|e| custom_name(e) == Some(name))
	}

	/// Clears the typed values of `longhands`.
	fn clear_typed(&mut self, longhands: &[Property]) -> bool {
		let mut changed = false;
		for &p in longhands {
			if p == Property::Transform {
				changed |= self.transform.take().is_some();
			} else if let Some(slot) = self.slots.slot_mut(p) {
				changed |= slot.take().is_some();
			}
		}
		changed
	}

	/// Replaces the first `rest` entry `same` picks with `d` (else appends it).
	fn replace_rest(&mut self, d: Declaration, same: impl Fn(&Declaration) -> bool) -> bool {
		match self.rest.iter_mut().find(|e| same(e)) {
			Some(e) if *e == d => false,
			Some(e) => {
				*e = d;
				true
			},
			None => {
				self.push_rest(d);
				true
			},
		}
	}

	fn push_rest(&mut self, d: Declaration) {
		let mut rest = mem::take(&mut self.rest).into_vec();
		rest.push(d);
		self.rest = rest.into_boxed_slice();
	}

	/// Removes the `rest` entries `drop` picks; whether there were any.
	fn remove_rest(&mut self, drop: impl Fn(&Declaration) -> bool) -> bool {
		if !self.rest.iter().any(&drop) {
			return false;
		}
		let mut rest = mem::take(&mut self.rest).into_vec();
		rest.retain(|e| !drop(e));
		self.rest = rest.into_boxed_slice();
		true
	}
}

/// The longhands `property` declares: a shorthand's, else itself.
const fn covered(property: &Property) -> &[Property] {
	if property.is_shorthand() {
		property.longhands()
	} else {
		std::slice::from_ref(property)
	}
}

/// Whether `property` sets any flow-relative longhand.
fn declares_logical(property: Property) -> bool {
	covered(&property).iter().any(|p| p.is_logical())
}

/// Whether an alias can set any of `other`'s longhands under the same axes.
/// `all` also competes with physical declarations and the writing mode.
fn competes_with_ordered(ordered: Property, other: Property) -> bool {
	use Keyword as K;
	if ordered == Property::All {
		return !matches!(other, Property::Direction | Property::UnicodeBidi);
	}
	covered(&ordered).iter().copied().any(|p| {
		p.is_logical()
			&& covered(&other).iter().copied().any(|q| {
				[K::HorizontalTb, K::VerticalRl, K::VerticalLr]
					.into_iter()
					.any(|mode| {
						[K::Ltr, K::Rtl]
							.into_iter()
							.any(|direction| p.physical(mode, direction) == q.physical(mode, direction))
					})
			})
	})
}

/// The name of a custom property declaration.
fn custom_name(d: &Declaration) -> Option<&str> {
	match &d.value {
		DeclValue::Custom { name, .. } => Some(name),
		_ => None,
	}
}

/// Compares formatted text against `rest` without allocating.
struct TextMatch<'a> {
	/// Text not matched yet.
	rest: &'a str,
	/// Every written piece matched.
	same: bool,
}

impl fmt::Write for TextMatch<'_> {
	fn write_str(&mut self, s: &str) -> fmt::Result {
		match self.rest.strip_prefix(s) {
			Some(rest) if self.same => self.rest = rest,
			_ => self.same = false,
		}
		Ok(())
	}
}

impl From<&str> for InlineStyle {
	fn from(src: &str) -> Self {
		let mut errors = Vec::new();
		let declarations = css::parse_inline(src, Some(&mut errors));
		debug_assert!(errors.is_empty(), "invalid inline style {src:?}: {errors:?}");
		Self::from(declarations)
	}
}
impl From<String> for InlineStyle {
	fn from(src: String) -> Self {
		Self::from(src.as_str())
	}
}
impl From<&String> for InlineStyle {
	fn from(src: &String) -> Self {
		Self::from(src.as_str())
	}
}
/// Typed longhands have identical coercion rules in inline styles and
/// keyframes.
pub(crate) fn typed_declaration(property: Property, value: Value) -> Option<Declaration> {
	let longhand = !property.is_shorthand() && property != Property::Custom;
	debug_assert!(longhand, "typed values set longhands; `text` takes shorthands");
	if !longhand || !finite(&value) {
		return None;
	}
	let value = property.coerce(value);
	debug_assert!(value.is_some(), "{} takes no bare number", property.name());
	Some(Declaration { property, value: DeclValue::Value(value?), important: false })
}

/// Whether a typed value's bare number or length is finite: the inline
/// style's numeric ingress rejects NaN and infinities ([`FiniteF32`]) as the
/// CSS parser drops them, leaving the style unchanged.
fn finite(value: &Value) -> bool {
	match value {
		Value::Number(n) => FiniteF32::new(*n).is_some(),
		Value::Length(l) => finite_length(l),
		_ => true,
	}
}

fn finite_length(length: &Length) -> bool {
	length
		.split()
		.is_none_or(|(_, v)| FiniteF32::new(v).is_some())
}

impl From<Vec<Declaration>> for InlineStyle {
	fn from(declarations: Vec<Declaration>) -> Self {
		let mut style = Self::default();
		for d in declarations {
			style.assign(d);
		}
		style
	}
}

/// A custom property's value, formatted once into its declaration text when
/// set.
#[derive(Clone, Debug, PartialEq)]
pub enum VarValue<'a> {
	/// A number (`3`, `0.25`).
	Number(f32),
	/// A signed time such as a negative animation delay.
	Milliseconds(f64),
	/// A length (`224px`, `50%`).
	Length(Length),
	/// A color, as `#rrggbbaa`.
	Color(Rgba),
	/// One quoted CSS string, e.g. a user-selected font family.
	Quoted(&'a str),
	/// CSS text, trimmed.
	Text(&'a str),
}

impl fmt::Display for VarValue<'_> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Number(n) => write!(f, "{n}"),
			Self::Milliseconds(ms) => write!(f, "{ms}ms"),
			Self::Length(l) => write!(f, "{l}"),
			Self::Color(c) => write!(f, "{}", c.to_rgba8()),
			Self::Quoted(s) => css::Quoted(s).fmt(f),
			Self::Text(t) => f.write_str(t.trim()),
		}
	}
}

impl From<f32> for VarValue<'_> {
	fn from(n: f32) -> Self {
		Self::Number(n)
	}
}
impl From<f64> for VarValue<'_> {
	fn from(n: f64) -> Self {
		Self::Number(n as f32)
	}
}
impl From<i32> for VarValue<'_> {
	fn from(n: i32) -> Self {
		Self::Number(n as f32)
	}
}
impl From<u8> for VarValue<'_> {
	fn from(n: u8) -> Self {
		Self::Number(f32::from(n))
	}
}
impl From<u16> for VarValue<'_> {
	fn from(n: u16) -> Self {
		Self::Number(f32::from(n))
	}
}
impl From<u32> for VarValue<'_> {
	fn from(n: u32) -> Self {
		Self::Number(n as f32)
	}
}
impl From<u64> for VarValue<'_> {
	fn from(n: u64) -> Self {
		Self::Number(n as f32)
	}
}
impl From<usize> for VarValue<'_> {
	fn from(n: usize) -> Self {
		Self::Number(n as f32)
	}
}
impl From<Length> for VarValue<'_> {
	fn from(l: Length) -> Self {
		Self::Length(l)
	}
}
impl From<Rgba> for VarValue<'_> {
	fn from(c: Rgba) -> Self {
		Self::Color(c)
	}
}
impl<'a> From<&'a str> for VarValue<'a> {
	fn from(t: &'a str) -> Self {
		Self::Text(t)
	}
}
impl<'a> From<&'a String> for VarValue<'a> {
	fn from(t: &'a String) -> Self {
		Self::Text(t)
	}
}

/// One `ui!` style binding. The key is a built-in longhand or a custom
/// property name; neither requires constructing a declaration string.
pub trait PatchStyle<K> {
	/// Updates only the bound property, leaving sibling declarations intact.
	fn patch(self, style: &mut Style<'_>, key: K);
}

/// A live expression in `ui!`, e.g. `style:color={Bound(ink)}`.
pub struct Bound<T: css::Binding>(pub T);

impl<T: css::Binding> PatchStyle<Property> for Bound<T> {
	fn patch(self, style: &mut Style<'_>, property: Property) {
		style.bind(property, self.0);
	}
}

macro_rules! style_inputs {
	($key:ty, $set:ident, $clear:ident; $($ty:ty),+ $(,)?) => {
		$(impl PatchStyle<$key> for $ty {
			fn patch(self, style: &mut Style<'_>, key: $key) {
				style.$set(key, self);
			}
		})+
		impl<T: PatchStyle<$key>> PatchStyle<$key> for Option<T> {
			fn patch(self, style: &mut Style<'_>, key: $key) {
				if let Some(value) = self {
					value.patch(style, key);
				} else {
					style.$clear(key);
				}
			}
		}
	};
}

style_inputs!(Property, set, clear;
	f32, f64, i32, u8, u16, u32, usize, Value, Length, Keyword, CssWide, Rgba,
	Transform, std::time::Duration, css::FilterFn, css::InsetRect,
);
style_inputs!(&'static str, var, clear_var;
	f32, f64, i32, u8, u16, u32, u64, usize, Length, Rgba, &str, &String, VarValue<'_>,
);

impl PatchStyle<Property> for &str {
	fn patch(self, style: &mut Style<'_>, property: Property) {
		style.text(property, self);
	}
}

impl PatchStyle<Property> for &String {
	fn patch(self, style: &mut Style<'_>, property: Property) {
		style.text(property, self);
	}
}

/// Writes one element's inline style (`el.style`); every call applies at once
/// and marks the element for restyle when it changed.
pub struct Style<'a> {
	doc: &'a mut Document,
	id:  NodeId,
}

impl Document {
	/// Applies a `style:width={…}` or `style:--gap={…}` markup binding.
	#[doc(hidden)]
	pub fn patch_property<K>(&mut self, node: NodeId, key: K, value: impl PatchStyle<K>) {
		if self.contains(node) {
			value.patch(&mut self.style(node), key);
		}
	}

	/// The element's inline style for writing.
	pub const fn style(&mut self, id: NodeId) -> Style<'_> {
		Style { doc: self, id }
	}
}

impl Style<'_> {
	/// Sets longhand `property` to a typed value. A bare number takes the unit
	/// the property reads ([`Property::coerce`]): px for `top`/`width`/…, a
	/// number for `opacity`/`line-height`, an integer for `z-index`.
	pub fn set(&mut self, property: Property, value: impl Into<Value>) -> &mut Self {
		// Replacing an absolute value of a composite longhand may skip the
		// cascade ([`super::cascade::patch_inline`]).
		let patch = super::cascade::PATCHABLE
			.iter()
			.position(|&p| p == property)
			.filter(|_| {
				self.doc.nodes[self.id]
					.inline
					.as_deref()
					.and_then(|i| i.value(property))
					.is_some_and(|v| super::cascade::absolute(&v))
			})
			.map(|i| 1 << i);
		self.write(patch, |i| i.set(property, value.into()))
	}

	/// Binds a longhand to the element's variables and color scheme. The
	/// expression is evaluated by the cascade, not when it is installed.
	pub fn bind(&mut self, property: Property, binding: impl css::Binding) -> &mut Self {
		self.edit(|i| i.assign(Declaration::bound(property, binding)))
	}

	/// Sets all four corner radii to the same CSS pixel length.
	pub fn radius(&mut self, px: f32) -> &mut Self {
		for &corner in Property::BorderRadius.longhands() {
			self.set(corner, px);
		}
		self
	}

	/// Removes `property` (a shorthand: its longhands too).
	pub fn clear(&mut self, property: Property) -> &mut Self {
		if self.doc.nodes[self.id].inline.is_none() {
			return self;
		}
		self.edit(|i| i.clear(property))
	}

	/// Sets `property` from CSS text (DOM `el.style.setProperty`): for values
	/// with no typed form (`var()`, gradients, shorthands). Blank text removes
	/// it.
	pub fn text(&mut self, property: Property, css: &str) -> &mut Self {
		self.edit(|i| i.set_text(property, css))
	}

	/// Sets custom property `name` (`--…`).
	pub fn var<'v>(&mut self, name: &str, value: impl Into<VarValue<'v>>) -> &mut Self {
		let value = value.into();
		self.edit(|i| i.set_var(name, &value))
	}

	/// Removes custom property `name`.
	pub fn clear_var(&mut self, name: &str) -> &mut Self {
		if self.doc.nodes[self.id].inline.is_none() {
			return self;
		}
		self.edit(|i| i.clear_var(name))
	}

	/// Applies `f` to the inline style; marks the element when it changed and
	/// drops an emptied style.
	fn edit(&mut self, f: impl FnOnce(&mut InlineStyle) -> bool) -> &mut Self {
		self.write(None, f)
	}

	/// [`Self::edit`] by a typed write of the [`super::cascade::PATCHABLE`]
	/// longhand at bit `patch`, which replaced an absolute value.
	fn write(&mut self, patch: Option<u8>, f: impl FnOnce(&mut InlineStyle) -> bool) -> &mut Self {
		let node = &mut self.doc.nodes[self.id];
		let inline = node.inline.get_or_insert_default();
		let changed = f(inline);
		if changed {
			self.doc.styles.declare_inline(inline);
		}
		if inline.is_empty() {
			node.inline = None;
		}
		if changed {
			let node = &self.doc.nodes[self.id];
			let pending = node
				.dirty
				.contains(Dirty::CASCADE)
				.then_some(node.style.cache.inline_patch);
			self.doc.mark_cascade(self.id);
			// Patches accumulate only while every mark since the cascade
			// last ran was one.
			self.doc.nodes[self.id].style.cache.inline_patch = match pending {
				None => patch,
				Some(before) => before.zip(patch).map(|(a, b)| a | b),
			};
		}
		self
	}
}

#[cfg(test)]
mod tests {
	use super::{InlineStyle, SlotValue};

	/// The inline style budget: a slot is 16 bytes, the whole struct boxed on
	/// the nodes that have one.
	#[test]
	fn layout() {
		assert_eq!(size_of::<Option<SlotValue>>(), 16);
		assert_eq!(size_of::<InlineStyle>(), 272);
	}
}
