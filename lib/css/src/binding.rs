//! Typed expressions authored in Rust. Inline declarations resolve in the
//! cascade; programmatic animations snapshot the same inputs at start.

use std::{
	any::Any,
	fmt::{self, Debug, Display, Formatter},
	sync::Arc,
};

use aiden_color::Rgba;

use crate::{Length, Scheme, Value};

/// Inputs a [`Binding`] can read after custom property substitution.
pub trait Variables {
	/// A CSS color, or `None` for a missing or invalid variable.
	fn color(&mut self, name: &str) -> Option<Rgba>;
	/// A length or percentage, before conversion to the element's units.
	fn length(&mut self, name: &str) -> Option<Length>;
	/// The element's effective `color-scheme`.
	fn scheme(&mut self) -> Scheme;
}

/// A longhand whose value depends on the element's variables or scheme.
/// `Display` is for inspection only; the engine consumes the value directly.
pub trait Binding: Any + Debug + Display + PartialEq + Send + Sync {
	/// Computes the typed value. `None` is invalid at computed-value time.
	fn resolve(&self, vars: &mut dyn Variables) -> Option<Value>;
}

trait Erased: Any + Debug + Display + Send + Sync {
	fn evaluate(&self, vars: &mut dyn Variables) -> Option<Value>;
	fn equals(&self, other: &dyn Any) -> bool;
}

impl<T: Binding> Erased for T {
	fn evaluate(&self, vars: &mut dyn Variables) -> Option<Value> {
		self.resolve(vars)
	}

	fn equals(&self, other: &dyn Any) -> bool {
		other.downcast_ref::<T>() == Some(self)
	}
}

/// A shared [`Binding`] stored in a declaration alongside ordinary CSS values.
#[derive(Clone, Debug)]
pub struct BoundValue(Arc<dyn Erased>);

impl BoundValue {
	/// Retains the expression without evaluating it against a particular node.
	pub fn new(binding: impl Binding) -> Self {
		Self(Arc::new(binding))
	}

	/// Resolves only after this declaration wins the cascade.
	pub fn resolve(&self, vars: &mut dyn Variables) -> Option<Value> {
		self.0.evaluate(vars)
	}
}

impl PartialEq for BoundValue {
	fn eq(&self, other: &Self) -> bool {
		Arc::ptr_eq(&self.0, &other.0) || self.0.equals(&*other.0)
	}
}

impl Display for BoundValue {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		Display::fmt(&*self.0, f)
	}
}
