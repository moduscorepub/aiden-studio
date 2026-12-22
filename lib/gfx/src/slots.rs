//! Animated value slots: a layer naming one composites with the value the
//! renderer holds for it, so a producer animates an unchanged recording without
//! recording it again.
use std::{
	borrow::Cow,
	sync::atomic::{AtomicU64, Ordering},
};

use aiden_hash::HashMap;

use crate::{Layer, damage::hash_of};

/// Identity of a value slot ([`Layer::slot`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct SlotId(u64);

impl SlotId {
	/// A process-unique id.
	pub fn next() -> Self {
		static NEXT: AtomicU64 = AtomicU64::new(1);
		Self(NEXT.fetch_add(1, Ordering::Relaxed))
	}
}

/// What a slot overrides in the layers naming it; `None` keeps the layer's own
/// value.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SlotValue {
	/// Group opacity.
	pub opacity:   Option<f32>,
	/// Local px to parent px.
	pub transform: Option<aiden_math::Mat4>,
}

/// The renderer's slot values ([`crate::Renderer::set_slot`]).
#[derive(Debug, Default)]
pub struct Slots {
	values: HashMap<SlotId, SlotValue>,
	epoch:  u64,
}

impl Slots {
	pub(crate) fn set(&mut self, id: SlotId, v: SlotValue) {
		let before = self.values.insert(id, v);
		if before.is_none_or(|old| value_hash(&old) != value_hash(&v)) {
			self.epoch = self.epoch.wrapping_add(1);
		}
	}

	pub(crate) fn remove(&mut self, id: SlotId) {
		if self.values.remove(&id).is_some() {
			self.epoch = self.epoch.wrapping_add(1);
		}
	}

	pub(crate) const fn epoch(&self) -> u64 {
		self.epoch
	}

	/// Effective opacity and transform without cloning the layer or its filters.
	pub(crate) fn values<'a>(&'a self, layer: &'a Layer) -> (f32, &'a aiden_math::Mat4) {
		let v = layer.slot.and_then(|id| self.values.get(&id));
		(
			v.and_then(|v| v.opacity).unwrap_or(layer.opacity),
			v.and_then(|v| v.transform.as_ref())
				.unwrap_or(&layer.transform),
		)
	}

	/// `layer` with its slot's values applied (borrowed when it has none).
	pub(crate) fn resolve<'a>(&self, layer: &'a Layer) -> Cow<'a, Layer> {
		let Some(v) = layer.slot.and_then(|id| self.values.get(&id)) else {
			return Cow::Borrowed(layer);
		};
		let mut l = layer.clone();
		if let Some(o) = v.opacity {
			l.opacity = o;
		}
		if let Some(m) = v.transform {
			l.transform = m;
		}
		Cow::Owned(l)
	}

	/// Hash of slot `id`'s value (0 without one).
	pub(crate) fn hash(&self, id: SlotId) -> u64 {
		self.values.get(&id).map_or(0, value_hash)
	}
}

fn value_hash(value: &SlotValue) -> u64 {
	hash_of(&(value.opacity, value.transform))
}
