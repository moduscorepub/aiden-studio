//! [`FontRegistrations`]: what a [`FontSystem`] was given, to rebuild it
//! elsewhere.

use std::sync::Arc;

use crate::{FaceData, Family, FontSystem};

/// One registration call that succeeded, as it was made.
#[derive(Clone)]
pub enum Registration {
	/// [`FontSystem::add_face_data`].
	Face {
		/// The `@font-face` family, as given.
		family: String,
		/// The font file.
		data:   FaceData,
		/// Face index in a collection.
		index:  u32,
		/// CSS weight range.
		weight: (f32, f32),
		/// Italic style.
		italic: bool,
	},
	/// [`FontSystem::add_fallback_data`].
	#[cfg_attr(not(portable), expect(dead_code, reason = "cascade faces are portable-only"))]
	Fallback {
		/// The label of parse errors.
		name:  String,
		/// The font file.
		data:  FaceData,
		/// Face index in a collection.
		index: u32,
	},
	/// [`FontSystem::set_emoji_face`]: at most one, the latest.
	Emoji {
		/// The label for parse errors.
		name: String,
		/// The font file.
		data: FaceData,
	},
	/// [`FontSystem::add_private_use_fallback`]: at most one, the latest.
	PrivateUse {
		/// The font file.
		data:  FaceData,
		/// Face index in a collection.
		index: u32,
	},
	/// [`FontSystem::alias`].
	Alias {
		/// The generic or system family.
		family: Family,
		/// The registered family it resolves to.
		to:     String,
	},
}

/// The `@font-face` faces, emoji face, cascade fallbacks, private-use fallback
/// and family aliases registered with a [`FontSystem`]
/// ([`FontSystem::registrations`]).
///
/// In registration order and sharing its font bytes: what renderers outside the
/// document (diagram layout, model text) rebuild the document's fonts from.
/// Cheap to clone and `Send`.
#[derive(Clone, Default)]
pub struct FontRegistrations(pub(crate) Arc<[Registration]>);

impl FontRegistrations {
	/// A new registry given the same registrations in the same order (its
	/// caches start empty), so it matches and falls back as the original
	/// does.
	pub fn font_system(&self) -> FontSystem {
		let mut fonts = FontSystem::new();
		for registration in self.0.iter() {
			let replayed = match registration {
				Registration::Face { family, data, index, weight, italic } => {
					fonts.add_indexed_face(family, data.clone(), *index, *weight, *italic)
				},
				#[cfg(portable)]
				Registration::Fallback { name, data, index } => {
					fonts.add_fallback_data(name, data.clone(), *index)
				},
				#[cfg(not(portable))]
				Registration::Fallback { .. } => Ok(()),
				Registration::Emoji { name, data } => fonts.set_emoji_face(name, data.clone()),
				Registration::PrivateUse { data, index } => {
					fonts.set_private_use_fallback(data.clone(), *index);
					Ok(())
				},
				Registration::Alias { family, to } => {
					fonts.alias(family.clone(), to);
					Ok(())
				},
			};
			// Each parsed once already: only a backend difference fails here.
			if let Err(error) = replayed {
				tracing::warn!(%error, "a font registration does not replay");
			}
		}
		fonts
	}

	/// The private-use fallback face
	/// ([`FontSystem::add_private_use_fallback`]), when one is registered.
	pub fn private_use(&self) -> Option<&FaceData> {
		self.0.iter().find_map(|registration| match registration {
			Registration::PrivateUse { data, .. } => Some(data),
			_ => None,
		})
	}

	/// The font files of the `@font-face` faces, in registration order.
	pub fn faces(&self) -> impl Iterator<Item = &FaceData> {
		self.0.iter().filter_map(|registration| match registration {
			Registration::Face { data, .. } => Some(data),
			_ => None,
		})
	}
}
