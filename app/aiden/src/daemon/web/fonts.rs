//! The host's installed fonts for the web client's cascade.
//!
//! A browser tab has only the faces built into the web client (the page
//! fonts and `aiden_kit`'s symbol and emoji fallbacks): the browser gives
//! wasm none of the fonts installed where it runs, so Chinese, Japanese,
//! Korean and every other script those lack would draw as boxes. The tab
//! asks this server instead which installed face draws such a character, the
//! one a native window's cascade picks, and loads it (`crate::web::fonts`):
//!
//! - `GET /fonts?chars=4e2d,6587&families=…`: the faces for those characters
//!   (hex codepoints, at most [`MAX_CHARS`]) as
//!   `{"fonts":[{"id":"…","index":0}]}`, one entry per face, in the order the
//!   characters first need them; characters no installed face draws as text
//!   have none. A character comes from the first family that draws it among
//!   `families` (the tab's font settings, a percent-encoded CSS family list),
//!   then those this host's font settings name, then the UI font's cascade.
//! - `GET /fonts/ID`: that face's font file (a collection when `index` is not
//!   0), cacheable for good: ID is a digest of its bytes.
//!
//! Both need what an upgrade needs (the token or a tailnet login): they hand
//! out the user's fonts and make the server load them.

use std::{
	net::{IpAddr, SocketAddr},
	sync::Arc,
};

use parking_lot::Mutex;
use sha2::{Digest as _, Sha256};
use aiden_encoding::hex;
use aiden_hash::HashMap;
use aiden_kit::font::quoted_families;
use aiden_ui::text::{FaceData, FaceId, FontSystem, TextStyle};

use super::{Body, Head, Response, Server, log, origin_allowed, respond, send};
use crate::{profile, settings::Settings};

/// Characters one lookup may ask for.
pub const MAX_CHARS: usize = 512;
/// Bytes of the family list one lookup may name.
const MAX_FAMILIES: usize = 2048;
/// Bytes of the SHA-256 digest a file's id keeps.
const ID_BYTES: usize = 16;

/// The host's fonts as tabs ask for them, loaded on the first request.
pub struct Fonts(Mutex<State>);

/// Where the fonts stand.
enum State {
	/// No request yet.
	Unloaded,
	/// Loaded, with the answers given so far.
	Loaded(Box<Inner>),
	/// The page fonts did not parse: no face resolves, nothing is served.
	Broken,
}

/// A face as the tab loads it: its file's id and its index in the file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Served {
	/// The file's [`digest`].
	id:    Arc<str>,
	/// The face in the file (0 unless a collection).
	index: u32,
}

/// The loaded fonts and the answers given.
struct Inner {
	/// The page fonts and the host's installed fonts with their cascade.
	text:  FontSystem,
	/// Per family list looked up in, per character: the face drawing it, or
	/// none.
	chars: HashMap<String, HashMap<char, Option<Served>>>,
	/// Per face of `text`: its file, read and digested once for every
	/// character it draws (an installed face may have to be rebuilt into a
	/// whole font file to carry its outlines).
	faces: HashMap<FaceId, Option<Served>>,
	/// The files served, by id.
	files: HashMap<Arc<str>, FaceData>,
}

impl Inner {
	/// The page fonts over the installed ones, as a native window has them
	/// (the cascade needs a face to start from); `None` when they do not
	/// parse.
	fn load() -> Option<Self> {
		let mut text = FontSystem::new();
		aiden_theme_rbc::GEIST
			.register_fonts(&mut text)
			.inspect_err(|error| tracing::warn!(%error, "the web client's fonts cannot load"))
			.ok()?;
		aiden_termview::add_symbols(&mut text);
		Some(Self {
			text,
			chars: HashMap::default(),
			faces: HashMap::default(),
			files: HashMap::default(),
		})
	}

	/// The face drawing `ch` in `families` (a CSS family list), looked up
	/// once.
	fn face(&mut self, families: &str, ch: char) -> Option<Served> {
		if let Some(found) = self.chars.get(families).and_then(|chars| chars.get(&ch)) {
			return found.clone();
		}
		let found = self.find(families, ch);
		self
			.chars
			.entry(families.to_owned())
			.or_default()
			.insert(ch, found.clone());
		found
	}

	/// The face a native window draws `ch` with in `families`, then the UI
	/// font, unless it is a color face: the tab has its own emoji, and a
	/// color font (Apple Color Emoji's 200 MB) is no text face to download.
	fn find(&mut self, families: &str, ch: char) -> Option<Served> {
		let mut style = TextStyle::default();
		let mut named = profile::text_families(families);
		named.append(&mut style.families);
		style.families = named;
		let (id, face) = self.text.drawable_face_for_char(&style, ch)?;
		if face.color {
			return None;
		}
		let index = face.index;
		if let Some(served) = self.faces.get(&id) {
			return served.clone();
		}
		let served = self.text.outline_data(id).map(|data| {
			let digest: Arc<str> = digest(&data).into();
			self.files.entry(Arc::clone(&digest)).or_insert(data);
			Served { id: digest, index }
		});
		self.faces.insert(id, served.clone());
		served
	}
}

impl Fonts {
	/// Fonts that load on the first request.
	pub const fn new() -> Self {
		Self(Mutex::new(State::Unloaded))
	}

	/// Runs `f` on the loaded fonts, loading them first; `None` when they
	/// do not load.
	fn with<T>(&self, f: impl FnOnce(&mut Inner) -> T) -> Option<T> {
		let mut state = self.0.lock();
		if matches!(*state, State::Unloaded) {
			*state = Inner::load().map_or(State::Broken, |inner| State::Loaded(Box::new(inner)));
		}
		match &mut *state {
			State::Loaded(inner) => Some(f(inner)),
			State::Unloaded | State::Broken => None,
		}
	}

	/// The faces drawing `chars` in `families` (a CSS family list), each
	/// once, in the order they first appear.
	fn lookup(&self, families: &str, chars: &[char]) -> Vec<Served> {
		self
			.with(|inner| {
				let mut found: Vec<Served> = Vec::new();
				for &ch in chars {
					if let Some(served) = inner.face(families, ch)
						&& !found.contains(&served)
					{
						found.push(served);
					}
				}
				found
			})
			.unwrap_or_default()
	}

	/// The file a lookup gave as `id`.
	fn file(&self, id: &str) -> Option<FaceData> {
		self.with(|inner| inner.files.get(id).cloned()).flatten()
	}
}

/// A font file's id: the leading [`ID_BYTES`] of its SHA-256, in hex.
fn digest(bytes: &[u8]) -> String {
	hex::encode(&Sha256::digest(bytes)[..ID_BYTES])
}

/// The characters of a lookup's `chars` (hex codepoints separated by
/// commas): `None` unless there are 1 to [`MAX_CHARS`] of them, each a
/// scalar value.
fn parse_chars(list: &str) -> Option<Vec<char>> {
	let chars: Vec<char> = list
		.split(',')
		.map(|hex| u32::from_str_radix(hex, 16).ok().and_then(char::from_u32))
		.collect::<Option<_>>()?;
	(!chars.is_empty() && chars.len() <= MAX_CHARS).then_some(chars)
}

/// The families a lookup tries first: those the tab names (`families`,
/// percent-encoded; ignored past [`MAX_FAMILIES`] bytes or when not UTF-8),
/// then those this host's font settings name (the Font setting's styles,
/// the Code font, the UI font).
fn families(tab: Option<&str>, host: &Settings) -> String {
	let tab = tab
		.filter(|list| list.len() <= MAX_FAMILIES)
		.and_then(aiden_encoding::percent::decode_str)
		.map_or_default(|list| quoted_families(&list));
	let host = profile::configured_families(host);
	[tab, host]
		.into_iter()
		.filter(|list| !list.is_empty())
		.collect::<Vec<_>>()
		.join(", ")
}

/// Answers `GET /fonts?chars=…` and `GET /fonts/ID` from `peer` (to
/// `local`) once its origin and its token (or tailnet login) check out.
pub(super) fn serve(server: &Server, head: &Head, peer: SocketAddr, local: IpAddr) -> Response {
	let origin = head.header("origin");
	if !origin_allowed(origin, head.header("host"), &server.allow_origin) {
		log(Some(peer), "fonts denied: another site's page");
		return respond("403 Forbidden", "", "this origin may not read fonts\n");
	}
	if let Err(why) = server.authorize(head, peer, local) {
		log(Some(peer), &format!("fonts denied: {why}"));
		return respond("401 Unauthorized", "", "a token is needed (?token=…)\n");
	}
	// A page of another origin `--allow-origin` lists reads them too.
	let cors = origin.map_or_default(|origin| {
		format!("Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n")
	});
	if let Some(id) = head.path.strip_prefix("/fonts/") {
		let Some(data) = server.fonts.file(id) else {
			return respond("404 Not Found", &cors, "no such font\n");
		};
		let headers = format!("Cache-Control: private, max-age=31536000, immutable\r\n{cors}");
		return send(
			aiden_filetype::mime::FONT_SFNT,
			&headers,
			data.len() as u64,
			Body::Font(data),
			head,
		);
	}
	let Some(chars) = head.param("chars").and_then(parse_chars) else {
		let usage = format!("chars=HEX,HEX… (1 to {MAX_CHARS} codepoints)\n");
		return respond("400 Bad Request", &cors, usage);
	};
	let families = families(head.param("families"), &Settings::load());
	let fonts: Vec<_> = server
		.fonts
		.lookup(&families, &chars)
		.into_iter()
		.map(|served| serde_json::json!({ "id": &*served.id, "index": served.index }))
		.collect();
	let body = serde_json::json!({ "fonts": fonts }).to_string();
	let headers = format!("Cache-Control: no-store\r\n{cors}");
	send(
		aiden_filetype::mime::APPLICATION_JSON,
		&headers,
		body.len() as u64,
		Body::Bytes(body.into()),
		head,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_lookup_names_one_to_max_scalar_values() {
		assert_eq!(parse_chars("4e2d,6587,61"), Some(vec!['中', '文', 'a']));
		assert_eq!(parse_chars("1F600"), Some(vec!['😀']));
		assert_eq!(parse_chars(""), None);
		assert_eq!(parse_chars("4e2d,"), None, "an empty codepoint");
		assert_eq!(parse_chars("d800"), None, "a surrogate is no character");
		assert_eq!(parse_chars("110000"), None, "past Unicode");
		assert_eq!(parse_chars("zz"), None);
		let most = vec!["61"; MAX_CHARS].join(",");
		assert_eq!(parse_chars(&most).map(|chars| chars.len()), Some(MAX_CHARS));
		assert_eq!(parse_chars(&format!("{most},61")), None);
	}

	#[test]
	fn characters_of_one_face_share_its_entry_and_its_file_is_under_its_digest() {
		let fonts = Fonts::new();
		// No face draws an unassigned codepoint.
		let found = fonts.lookup("", &['a', 'b', '\u{378}', 'a']);
		assert_eq!(found.len(), 1, "{found:?}");
		let file = fonts.file(&found[0].id).expect("the file the lookup named");
		assert_eq!(digest(&file), *found[0].id);
		assert!(fonts.lookup("", &['\u{378}']).is_empty());
		assert!(fonts.file("00").is_none());
	}

	#[test]
	fn configured_families_come_before_the_ui_font() {
		let fonts = Fonts::new();
		let ui = fonts.lookup("", &['a']);
		// Excalifont is built in, so every host has it.
		let named = fonts.lookup("\"Excalifont\"", &['a']);
		assert_eq!(named.len(), 1, "{named:?}");
		assert_ne!(named, ui, "the configured family draws it");
		assert_eq!(fonts.lookup("", &['a']), ui, "each family list keeps its own answers");
		let missing = fonts.lookup("\"No Such Family Qqq\"", &['a']);
		assert_eq!(missing, ui, "an uninstalled family falls through to the UI font");
	}

	#[test]
	fn the_tabs_families_are_decoded_and_come_before_the_hosts() {
		let host = Settings { code_font: String::from("Sarasa Mono SC"), ..Settings::default() };
		assert_eq!(
			families(Some("%22JetBrains%20Mono%22"), &host),
			"\"JetBrains Mono\", \"Sarasa Mono SC\""
		);
		assert_eq!(families(None, &host), "\"Sarasa Mono SC\"");
		assert_eq!(families(None, &Settings::default()), "");
		let long = "a".repeat(MAX_FAMILIES + 1);
		assert_eq!(families(Some(&long), &Settings::default()), "", "too long to take");
	}
}
