//! [`ModelFonts`]: the text stack's fonts for text in 3D models (VRML97
//! `Text`, §6.47), so model text draws with the faces the rest of the app
//! uses.
//!
//! The faces are the page fonts: those registered with the first document
//! with registered faces that shows a model ([`adopt_fonts`]), with its
//! family aliases.
//!
//! `FontStyle` families map onto the text stack's families: a named family
//! as written, `SERIF`, `SANS` and `TYPEWRITER` as the generic `serif`,
//! `sans-serif` and `monospace` (the platform's own where it has them, else
//! the page faces the document aliases them to). Each character takes the first
//! family that maps it, else the text stack's fallback cascade, as UI text
//! does. Bold draws at weight 700, italic takes an italic face or slants an
//! upright one. Among faces for the same characters the cascade picks by the
//! user's locale, not the text's `language`.

use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use aiden_hash::HashMap;
use aiden_mesh::{Face, FontFamily, FontQuery, FontSource};
use aiden_ui::text::{Family, FontRegistrations, FontSystem, TextStyle};

/// CSS weight of a `BOLD` face.
const BOLD: f32 = 700.0;
/// CSS weight of a `PLAIN` face.
const PLAIN: f32 = 400.0;

/// The text stack's fonts as a [`FontSource`] for model parses.
///
/// One registry serves every worker: lookups take a lock and are cached per
/// style and character, and the registry loads on the first lookup, so
/// models without text never pay for it.
pub struct ModelFonts {
	/// The registry.
	inner: Mutex<Registry>,
}

/// Where the registry stands.
enum Registry {
	/// No lookup yet: the registrations to load it from.
	Unloaded(FontRegistrations),
	/// Loaded, with its answers.
	Loaded(Box<Inner>),
}

/// The loaded registry and its answers.
struct Inner {
	/// The page fonts, the platform's installed fonts and its cascade.
	text:     FontSystem,
	/// The styles asked for: families, bold, italic, and the text style
	/// they stand for.
	styles:   Vec<(Vec<FontFamily>, bool, bool, TextStyle)>,
	/// Per (index into `styles`, character): the face that draws it.
	faces:    HashMap<(usize, char), Option<Face>>,
	/// Per face id: its outline-complete bytes, serialized once and shared by
	/// every character it draws (an installed face may have to be
	/// rebuilt into a whole font file to carry outlines).
	outlines: HashMap<u32, Option<Arc<dyn AsRef<[u8]> + Send + Sync>>>,
}

impl Inner {
	/// The registry `fonts` describe.
	fn load(fonts: &FontRegistrations) -> Self {
		Self {
			text:     fonts.font_system(),
			styles:   Vec::new(),
			faces:    HashMap::default(),
			outlines: HashMap::default(),
		}
	}

	/// The index into `styles` of `query`'s style, added on first use.
	fn style(&mut self, query: &FontQuery<'_>) -> usize {
		if let Some(at) = self.styles.iter().position(|(families, bold, italic, _)| {
			families == query.families && *bold == query.bold && *italic == query.italic
		}) {
			return at;
		}
		let style = TextStyle {
			families: query.families.iter().map(family).collect(),
			weight: if query.bold { BOLD } else { PLAIN },
			italic: query.italic,
			..TextStyle::default()
		};
		self
			.styles
			.push((query.families.to_vec(), query.bold, query.italic, style));
		self.styles.len() - 1
	}

	/// The face that draws `ch` in style `at`, with its outlines.
	fn face(&mut self, at: usize, ch: char) -> Option<Face> {
		let style = &self.styles[at].3;
		let (id, face) = self.text.drawable_face_for_char(style, ch)?;
		let (index, italic) = (face.index, face.italic);
		let text = &mut self.text;
		let data = self
			.outlines
			.entry(id)
			.or_insert_with(|| text.outline_data(id).map(|data| data.shared()))
			.clone()?;
		Some(Face {
			data,
			index,
			variations: vec![(*b"wght", style.weight)],
			oblique: style.italic && !italic,
		})
	}
}

/// The text stack's family for a `FontStyle` family.
fn family(family: &FontFamily) -> Family {
	Family::Named(
		match family {
			FontFamily::Named(name) => name,
			FontFamily::Serif => "serif",
			FontFamily::Sans => "sans-serif",
			FontFamily::Typewriter => "monospace",
		}
		.to_owned(),
	)
}

/// The page fonts, from the first document with registered faces.
static PAGE_FONTS: OnceLock<FontRegistrations> = OnceLock::new();

/// Takes the faces and aliases registered with `fonts` as the page fonts of
/// every model's text ([`ModelFonts::shared`]).
///
/// Does nothing when a document gave them already or `fonts` has no face
/// registered. Model views call it with their
/// document's fonts as they show a model. Copies the registration list once.
pub fn adopt_fonts(fonts: &FontSystem) {
	if PAGE_FONTS.get().is_some() {
		return;
	}
	let registrations = fonts.registrations();
	if registrations.faces().next().is_some() {
		PAGE_FONTS.get_or_init(|| registrations);
	}
}

impl ModelFonts {
	/// Fonts over a document's registrations
	/// ([`FontSystem::registrations`]) that load on their first lookup.
	pub const fn new(fonts: FontRegistrations) -> Self {
		Self { inner: Mutex::new(Registry::Unloaded(fonts)) }
	}

	/// The fonts every model parse of the process shares, over the page
	/// fonts ([`adopt_fonts`]); before a document gave them, fonts without
	/// registered faces that are not kept.
	pub fn shared() -> Arc<Self> {
		static SHARED: OnceLock<Arc<ModelFonts>> = OnceLock::new();
		PAGE_FONTS.get().map_or_else(
			|| Arc::new(Self::new(FontRegistrations::default())),
			|page| Arc::clone(SHARED.get_or_init(|| Arc::new(Self::new(page.clone())))),
		)
	}
}

impl FontSource for ModelFonts {
	fn face(&self, query: &FontQuery<'_>, ch: char) -> Option<Face> {
		let mut registry = self.inner.lock();
		if let Registry::Unloaded(fonts) = &*registry {
			*registry = Registry::Loaded(Box::new(Inner::load(fonts)));
		}
		let Registry::Loaded(inner) = &mut *registry else {
			return None;
		};
		let at = inner.style(query);
		if let Some(found) = inner.faces.get(&(at, ch)) {
			return found.clone();
		}
		let found = inner.face(at, ch);
		inner.faces.insert((at, ch), found.clone());
		found
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The page's Geist.
	const GEIST: &[u8] = include_bytes!("../../theme-rbc/fonts/GeistVariable.ttf");
	/// The page's Geist Italic.
	const GEIST_ITALIC: &[u8] = include_bytes!("../../theme-rbc/fonts/GeistItalicVariable.ttf");
	/// The page's regular Ioskeley Mono.
	const MONO: &[u8] = include_bytes!("../../theme-rbc/fonts/IoskeleyMonoTerm-Regular.ttf");
	/// The page's medium Ioskeley Mono (it serves bold).
	const MONO_BOLD: &[u8] = include_bytes!("../../theme-rbc/fonts/IoskeleyMonoTerm-Medium.ttf");

	/// The Geist theme's registrations, as a document holds them.
	fn geist() -> FontRegistrations {
		let mut fonts = FontSystem::new();
		aiden_theme_rbc::GEIST
			.register_fonts(&mut fonts)
			.expect("the Geist faces parse");
		fonts.registrations()
	}

	/// The face `fonts` gives `ch` for `families`.
	fn face(
		fonts: &ModelFonts,
		families: &[FontFamily],
		bold: bool,
		italic: bool,
		ch: char,
	) -> Face {
		let query = FontQuery { families, bold, italic, language: "" };
		fonts.face(&query, ch).expect("a face")
	}

	/// The font file a face's bytes are.
	fn bytes(face: &Face) -> &[u8] {
		(*face.data).as_ref()
	}

	#[test]
	fn named_families_come_first_in_order() {
		let fonts = ModelFonts::new(geist());
		let named = |name: &str| FontFamily::Named(name.to_owned());
		let families = [named("No Such Family"), named("Ioskeley Mono Term"), FontFamily::Sans];
		let found = face(&fonts, &families, false, false, 'A');
		assert_eq!(bytes(&found), MONO, "an unknown name passes the turn on");
		assert!(!found.oblique);
		let found = face(&fonts, &[named("Geist"), named("Ioskeley Mono Term")], false, false, 'A');
		assert_eq!(bytes(&found), GEIST);
	}

	#[test]
	fn bold_and_italic_pick_the_face_and_instance() {
		let fonts = ModelFonts::new(geist());
		let mono = [FontFamily::Named(String::from("Ioskeley Mono Term"))];
		let bold = face(&fonts, &mono, true, false, 'A');
		assert_eq!(bytes(&bold), MONO_BOLD, "the heavier face serves bold");
		assert_eq!(bold.variations, [(*b"wght", BOLD)]);
		let italic = face(&fonts, &[FontFamily::Named(String::from("Geist"))], false, true, 'A');
		assert_eq!(bytes(&italic), GEIST_ITALIC, "Geist's italic face serves italic");
		assert!(!italic.oblique, "a true italic face is not slanted again");
		assert_eq!(italic.variations, [(*b"wght", PLAIN)]);
	}

	#[test]
	fn generic_families_differ_and_characters_fall_back_one_by_one() {
		let fonts = ModelFonts::new(geist());
		let mut inner = Inner::load(&geist());
		inner
			.text
			.add_private_use_fallback(aiden_fonts_symbols::SYMBOLS);
		*fonts.inner.lock() = Registry::Loaded(Box::new(inner));
		let sans = face(&fonts, &[FontFamily::Sans], false, false, 'A');
		let typewriter = face(&fonts, &[FontFamily::Typewriter], false, false, 'A');
		assert_ne!(bytes(&sans), bytes(&typewriter), "SANS and TYPEWRITER are different faces");
		// Geist lacks the Nerd Fonts' private-use icons: that one character
		// comes from another face, the rest stay Geist's.
		let geist = [FontFamily::Named(String::from("Geist"))];
		let icon = face(&fonts, &geist, false, false, '\u{E0A0}');
		assert_ne!(bytes(&icon), GEIST);
		assert_eq!(bytes(&face(&fonts, &geist, false, false, 'b')), GEIST);
		let none = FontQuery { families: &geist, bold: false, italic: false, language: "" };
		assert!(fonts.face(&none, '\u{10FFFF}').is_none(), "nothing maps a noncharacter");
	}

	#[test]
	fn characters_of_one_face_share_its_outline_bytes() {
		let fonts = ModelFonts::new(geist());
		let geist = [FontFamily::Named(String::from("Geist"))];
		let first = face(&fonts, &geist, false, false, 'a');
		let second = face(&fonts, &geist, true, false, 'b');
		assert!(Arc::ptr_eq(&first.data, &second.data), "one buffer per face");
		let registry = fonts.inner.lock();
		let Registry::Loaded(inner) = &*registry else {
			panic!("loaded")
		};
		assert_eq!(inner.faces.len(), 2);
		assert_eq!(inner.outlines.len(), 1, "the face's outlines load once");
	}
}
