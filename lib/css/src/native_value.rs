//! Typed values registrants define ([`Value::Native`](crate::Value)): the
//! payload of a [`Syntax::Native`](crate::Syntax) property or a registered
//! function's argument, kept as the registrant's own type with its own
//! serialization, interpolation and computed-value rules.

use std::{
	any::Any,
	fmt::{self, Debug, Display, Formatter},
	sync::Arc,
};

use crate::{Image, Length};

/// A registrant's typed CSS value. `Display` prints it exactly as its
/// grammar reads it back.
pub trait Native: Any + Clone + Debug + Display + PartialEq + Send + Sync {
	/// The value at progress `t` from `self` to `other`; `None` (the
	/// default) animates discretely.
	fn interpolate(&self, _other: &Self, _t: f32) -> Option<Self> {
		None
	}

	/// Converts relative units to px in place, as the cascade computes a
	/// value ([`Absolutize`]).
	fn absolutize(&mut self, _cx: &mut dyn Absolutize) {}
}

/// The cascade's unit conversion, handed to [`Native::absolutize`].
pub trait Absolutize {
	/// Converts `em`, `ch`, `vw` and `vh` (also inside `calc()`) to px and
	/// applies `zoom`; percentages stay.
	fn length(&mut self, length: &mut Length);

	/// [`Self::length`] throughout an image's geometry.
	fn image(&mut self, image: &mut Image);

	/// The element's effective `zoom`, for px-valued numbers.
	fn zoom(&self) -> f32;
}

/// [`Native`] with its type erased.
trait Erased: Any + Debug + Display + Send + Sync {
	/// `self` as `Any`, for downcasts.
	fn any(&self) -> &dyn Any;
	/// Whether `other` is an equal value of the same type.
	fn equals(&self, other: &dyn Erased) -> bool;
	/// [`Native::interpolate`] with a value of the same type.
	fn lerp(&self, other: &dyn Erased, t: f32) -> Option<NativeValue>;
	/// [`Native::absolutize`] of a copy, `None` when nothing changed.
	fn absolutized(&self, cx: &mut dyn Absolutize) -> Option<NativeValue>;
}

impl<T: Native> Erased for T {
	fn any(&self) -> &dyn Any {
		self
	}

	fn equals(&self, other: &dyn Erased) -> bool {
		other.any().downcast_ref::<Self>() == Some(self)
	}

	fn lerp(&self, other: &dyn Erased, t: f32) -> Option<NativeValue> {
		let other = other.any().downcast_ref::<Self>()?;
		self.interpolate(other, t).map(NativeValue::new)
	}

	fn absolutized(&self, cx: &mut dyn Absolutize) -> Option<NativeValue> {
		let mut copy = self.clone();
		copy.absolutize(cx);
		(copy != *self).then(|| NativeValue::new(copy))
	}
}

/// A shared [`Native`] value; cloning copies a pointer.
#[derive(Clone)]
pub struct NativeValue(Arc<dyn Erased>);

impl NativeValue {
	/// Wraps `value`.
	pub fn new<T: Native>(value: T) -> Self {
		Self(Arc::new(value))
	}

	/// The value when it is a `T`.
	#[must_use]
	pub fn get<T: Native>(&self) -> Option<&T> {
		self.0.any().downcast_ref()
	}

	/// [`Native::interpolate`]; `None` for values of different types.
	#[must_use]
	pub fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		self.0.lerp(&*other.0, t)
	}

	/// [`Native::absolutize`], copying the value only when it changes.
	pub fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		if let Some(value) = self.0.absolutized(cx) {
			*self = value;
		}
	}
}

impl PartialEq for NativeValue {
	fn eq(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.0, &other.0) || self.0.equals(&*other.0)
	}
}

impl Debug for NativeValue {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		Debug::fmt(&*self.0, f)
	}
}

impl Display for NativeValue {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		Display::fmt(&*self.0, f)
	}
}
