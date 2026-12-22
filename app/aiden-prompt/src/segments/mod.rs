//! The segment catalog: every element Aiden computes, by family. Each family
//! module lists its segments in `all()`, in the designer's order.

mod cloud;
pub(crate) mod core;
mod environment;
mod languages;
mod system;

use std::sync::LazyLock;

use crate::Segment;

/// Every segment, family by family.
static CATALOG: LazyLock<Vec<&'static dyn Segment>> = LazyLock::new(|| {
	let mut all = core::all();
	all.extend(languages::all());
	all.extend(cloud::all());
	all.extend(system::all());
	all.extend(environment::all());
	all
});

/// [`crate::Engine::catalog`].
pub(crate) fn catalog() -> &'static [&'static dyn Segment] {
	&CATALOG
}

#[cfg(test)]
mod tests {
	use std::collections::HashSet;

	use super::*;
	use crate::Out;

	#[test]
	fn names_are_unique() {
		let mut seen = HashSet::new();
		for segment in catalog() {
			assert!(seen.insert(segment.name()), "{} twice", segment.name());
		}
	}

	#[test]
	fn every_segment_has_metadata() {
		for segment in catalog() {
			assert!(!segment.title().is_empty(), "{}", segment.name());
			assert!(!segment.about().is_empty(), "{}", segment.name());
		}
	}

	#[test]
	fn computed_segments_have_samples() {
		for segment in catalog() {
			if !core::STATE_ELEMENTS.contains(&segment.name()) {
				assert_ne!(segment.sample(), Out::Hidden, "{}", segment.name());
			}
		}
	}
}
