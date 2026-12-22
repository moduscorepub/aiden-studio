//! What a paste or a drop puts on a canvas, read from the host's clipboard
//! ([`Clipboard`]) in one order for every host:
//!
//! 1. the canvas's own clip ([`CLIP_TYPE`], or the HTML flavor carrying it
//!    where pasteboards hold no custom types: the web),
//! 2. a Freeform copy (only when it carries Freeform's own types: every app's
//!    image copy has the PNG/TIFF renders the importer also reads),
//! 3. a tldraw copy (its markup in the HTML, or in the text where the browser
//!    lacked the async Clipboard API),
//! 4. image files (a Finder copy also carries the file's icon as a picture,
//!    which must not win),
//! 5. an image flavor as encoded (keeping its density and compression), else
//!    the host's decoded bitmap,
//! 6. text: SVG markup as a picture, anything else (HTML without plain text
//!    stripped to it) as a text box.

use std::path::PathBuf;

use aiden_media::SvgFonts;
use aiden_ui::Clipboard;

use crate::{
	editor::{CLIP_TYPE, Clip, Decoded, Paste, Picture, SvgPicture},
	freeform,
	model::Ids,
	tldraw,
};

/// Whether [`read`] reads raw flavor `kind` ([`Clipboard::flavors`]): what
/// a paste that reads the clipboard ahead, off the UI thread, keeps for it
/// beside the standard flavors.
pub fn reads(kind: &str) -> bool {
	kind == CLIP_TYPE
		|| freeform::wanted(kind)
		|| aiden_filetype::clipboard::canvas_picture_rank(kind).is_some()
}

/// What a paste or a drop brings ([`read`], [`dropped`]).
#[derive(Debug)]
pub enum Incoming {
	/// Shapes or text, ready for the editor.
	Paste(Paste),
	/// Pictures laid out together, in order, once every SVG among them is
	/// drawn.
	Pictures(Vec<Decoded>),
}

/// What pasting `board` puts on a canvas (see the module docs).
///
/// `None` when it holds nothing a canvas shows. Reads its standard flavors
/// ([`Clipboard::data`]) at most once: decoding the bitmap can be slow.
/// SVG text draws in `fonts` (the document's [`SvgFonts`]).
pub fn read(board: &dyn Clipboard, fonts: &SvgFonts) -> Option<Incoming> {
	let types = board.types();
	let has = |kind: &str| types.iter().any(|t| t == kind);
	if has(CLIP_TYPE)
		&& let Some((_, bytes)) = board.flavors(&[CLIP_TYPE]).into_iter().next()
	{
		return Some(Incoming::Paste(Paste::Clip(bytes)));
	}
	if types.iter().any(|t| freeform::native(t)) {
		let wanted: Vec<&str> = types
			.iter()
			.map(String::as_str)
			.filter(|t| freeform::wanted(t))
			.collect();
		// The importer's ids only need to be distinct: a paste mints its own.
		if let Some(import) = freeform::import(board.flavors(&wanted), &mut Ids::new(1)) {
			return Some(Incoming::Paste(Paste::Shapes(import)));
		}
	}
	let standard = board.data();
	if let Some(bytes) = standard.html.as_deref().and_then(Clip::from_html) {
		return Some(Incoming::Paste(Paste::Clip(bytes)));
	}
	if let Some(import) = [&standard.html, &standard.text]
		.into_iter()
		.flatten()
		.find_map(|markup| tldraw::import(markup, &mut Ids::new(1)))
	{
		return Some(Incoming::Paste(Paste::Shapes(import)));
	}
	let pictures = files(&standard.files, fonts);
	if !pictures.is_empty() {
		return Some(Incoming::Pictures(pictures));
	}
	let rank = aiden_filetype::clipboard::canvas_picture_rank;
	let raw: Vec<_> = types
		.iter()
		.map(String::as_str)
		.filter(|key| rank(key).is_some())
		.collect();
	let mut flavored = if raw.is_empty() {
		Vec::new()
	} else {
		board.flavors(&raw)
	};
	flavored.sort_by_key(|(key, _)| rank(key));
	let picture = flavored
		.into_iter()
		.find_map(|(_, bytes)| Decoded::read(bytes, fonts))
		.or_else(|| {
			let image = standard.image.as_ref()?;
			Picture::bitmap(image.width, image.height, image.scale, &image.pixels)
				.map(Decoded::Picture)
		});
	if let Some(picture) = picture {
		return Some(Incoming::Pictures(vec![picture]));
	}
	let text = standard
		.text
		.filter(|t| !t.trim().is_empty())
		.or_else(|| standard.html.as_deref().map(strip_html))
		.filter(|t| !t.trim().is_empty())?;
	Some(text_or_svg(text, fonts))
}

/// What a system drag drops: its image files and blobs laid out together,
/// else its text, else its links (one per line). SVG text draws in `fonts`.
pub fn dropped(data: aiden_ui::DragData, fonts: &SvgFonts) -> Option<Incoming> {
	let mut pictures = files(&data.files, fonts);
	pictures.extend(
		data
			.blobs
			.into_iter()
			.filter_map(|blob| Decoded::read(blob.bytes.to_vec(), fonts)),
	);
	if !pictures.is_empty() {
		return Some(Incoming::Pictures(pictures));
	}
	if let Some(text) = data.text.filter(|t| !t.trim().is_empty()) {
		return Some(text_or_svg(text, fonts));
	}
	(!data.urls.is_empty()).then(|| Incoming::Paste(Paste::Text(data.urls.join("\n"))))
}

/// The image files among `paths`, read from disk.
fn files(paths: &[PathBuf], fonts: &SvgFonts) -> Vec<Decoded> {
	paths
		.iter()
		.filter_map(|path| {
			std::fs::read(path)
				.inspect_err(|e| tracing::debug!(path = %path.display(), %e, "file unread"))
				.ok()
		})
		.filter_map(|bytes| Decoded::read(bytes, fonts))
		.collect()
}

/// SVG markup as a picture, other text as a text box.
fn text_or_svg(text: String, fonts: &SvgFonts) -> Incoming {
	match SvgPicture::parse(&text, fonts) {
		Some(svg) => Incoming::Pictures(vec![Decoded::Svg(svg)]),
		None => Incoming::Paste(Paste::Text(text)),
	}
}

/// The text HTML markup shows: tags dropped (block ends and `<br>` as line
/// breaks), the common entities decoded, `<script>`/`<style>` bodies and
/// comments skipped.
fn strip_html(html: &str) -> String {
	let mut out = String::with_capacity(html.len());
	let mut rest = html;
	while let Some(open) = rest.find('<') {
		out.push_str(&rest[..open]);
		rest = &rest[open..];
		if let Some(after) = rest.strip_prefix("<!--") {
			rest = after.find("-->").map_or_default(|end| &after[end + 3..]);
			continue;
		}
		let Some(close) = rest.find('>') else {
			rest = "";
			break;
		};
		let tag = rest[1..close].trim_start_matches('/').to_ascii_lowercase();
		let name = tag
			.split(|c: char| c.is_whitespace() || c == '/')
			.next()
			.unwrap_or("");
		rest = &rest[close + 1..];
		if matches!(name, "script" | "style") && !rest.is_empty() {
			let end = format!("</{name}");
			rest = rest
				.to_ascii_lowercase()
				.find(&end)
				.map_or_default(|at| &rest[at..]);
			continue;
		}
		if matches!(name, "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
			&& !out.ends_with('\n')
			&& !out.is_empty()
		{
			out.push('\n');
		}
	}
	out.push_str(rest);
	out.replace("&nbsp;", " ")
		.replace("&lt;", "<")
		.replace("&gt;", ">")
		.replace("&quot;", "\"")
		.replace("&#39;", "'")
		.replace("&amp;", "&")
		.trim()
		.to_owned()
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use aiden_color::Rgba8;
	use aiden_text::FontSystem;
	use aiden_ui::ClipboardData;

	use super::*;

	/// [`super::read`] with a registry without registered faces.
	fn read(board: &dyn Clipboard) -> Option<Incoming> {
		super::read(board, &SvgFonts::from_system(FontSystem::new()))
	}

	/// [`super::dropped`] with a registry without registered faces.
	fn dropped(data: aiden_ui::DragData) -> Option<Incoming> {
		super::dropped(data, &SvgFonts::from_system(FontSystem::new()))
	}

	/// A decoded bitmap of `width` × `height` opaque black pixels at `scale`.
	fn bitmap(width: u32, height: u32, scale: f64) -> aiden_window::Image {
		aiden_window::Image {
			width,
			height,
			scale,
			pixels: Arc::from(vec![Rgba8::new(0, 0, 0, 255); (width * height) as usize]),
			template: false,
		}
	}

	fn png(width: u32, height: u32) -> Vec<u8> {
		let mut bytes = Vec::new();
		let pixels = vec![Rgba8::new(10, 20, 30, 255); (width * height) as usize];
		aiden_image::encode_png(width, height, &pixels, &mut bytes).expect("encodes");
		bytes
	}

	/// The pictures `incoming` brings, every one ready.
	fn pictures(incoming: Option<Incoming>) -> Vec<Picture> {
		match incoming {
			Some(Incoming::Pictures(p)) => p
				.into_iter()
				.map(|d| match d {
					Decoded::Picture(p) => p,
					Decoded::Svg(svg) => panic!("an SVG to draw: {svg:?}"),
				})
				.collect(),
			other => panic!("not pictures: {other:?}"),
		}
	}

	#[test]
	fn the_canvas_clip_wins_over_its_picture_and_text() {
		let board = ClipboardData {
			custom: vec![
				("public.png".into(), png(2, 2)),
				(CLIP_TYPE.into(), b"{\"shapes\":[]}".to_vec()),
			],
			text: Some("hi".into()),
			..ClipboardData::default()
		};
		assert!(matches!(read(&board), Some(Incoming::Paste(Paste::Clip(b))) if b.starts_with(b"{")));
	}

	#[test]
	fn a_clip_in_html_pastes_as_shapes_where_custom_flavors_are_lost() {
		let clip = Clip {
			data:   b"{\"shapes\":[]}".to_vec(),
			text:   Some("a < b & c\nnext".into()),
			bounds: crate::geom::DRect::new(0.0, 0.0, 1.0, 1.0),
			ids:    Vec::new(),
		};
		// Browsers wrap what they put on the pasteboard.
		let html = format!("<meta charset='utf-8'><html><body>{}</body></html>", clip.html());
		let board = ClipboardData {
			text: Some("a < b & c".into()),
			html: Some(html.clone()),
			image: Some(bitmap(1, 1, 1.0)),
			..ClipboardData::default()
		};
		assert!(matches!(read(&board), Some(Incoming::Paste(Paste::Clip(b))) if b == clip.data));
		assert_eq!(strip_html(&html), "a < b & c\nnext", "other apps get the text");
	}

	#[test]
	fn image_files_win_over_the_icon_a_finder_copy_carries() {
		let dir = std::env::temp_dir().join(format!("canvas-paste-{}", std::process::id()));
		std::fs::create_dir_all(&dir).expect("temp dir");
		let (a, b, notes) = (dir.join("a.png"), dir.join("b.png"), dir.join("notes.txt"));
		std::fs::write(&a, png(30, 20)).expect("write");
		std::fs::write(&b, png(10, 10)).expect("write");
		std::fs::write(&notes, "not a picture").expect("write");
		let board = ClipboardData {
			custom: vec![("public.tiff".into(), png(64, 64))],
			text: Some("a.png".into()),
			files: vec![a, notes, b],
			..ClipboardData::default()
		};
		let got = pictures(read(&board));
		std::fs::remove_dir_all(&dir).ok();
		let sizes: Vec<(u32, u32)> = got.iter().map(|p| (p.width, p.height)).collect();
		assert_eq!(sizes, [(30, 20), (10, 10)], "the files, not the icon nor the text file");
	}

	#[test]
	fn an_image_flavor_keeps_its_bytes_before_the_decoded_bitmap() {
		let bytes = png(8, 4);
		let board = ClipboardData {
			custom: vec![("public.png".into(), bytes.clone())],
			image: Some(bitmap(1, 1, 1.0)),
			..ClipboardData::default()
		};
		assert_eq!(pictures(read(&board))[0].bytes, bytes, "a PNG-only copy is a picture");
		// The web hands a decoded bitmap at its own density.
		let board = ClipboardData { image: Some(bitmap(4, 2, 2.0)), ..ClipboardData::default() };
		let got = pictures(read(&board));
		assert_eq!(got[0].size, aiden_math::DVec2::new(2.0, 1.0));
	}

	#[test]
	fn text_pastes_as_text_svg_markup_as_a_picture_and_bare_html_as_its_text() {
		let text = |t: &str| ClipboardData { text: Some(t.into()), ..ClipboardData::default() };
		assert!(
			matches!(read(&text("https://tldraw.dev")), Some(Incoming::Paste(Paste::Text(t))) if t == "https://tldraw.dev")
		);
		let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="10"><rect width="30" height="10"/></svg>"#;
		let Some(Incoming::Pictures(got)) = read(&text(svg)) else {
			panic!("pictures")
		};
		let [Decoded::Svg(got)] = got.as_slice() else {
			panic!("one SVG to draw: {got:?}")
		};
		assert_eq!((got.size, got.pixels), (aiden_math::DVec2::new(30.0, 10.0), [60, 20]));
		let html = ClipboardData {
			html: Some("<p>One</p><p>Two &amp; <b>three</b></p><script>x()</script>".into()),
			..ClipboardData::default()
		};
		assert!(
			matches!(read(&html), Some(Incoming::Paste(Paste::Text(t))) if t == "One\nTwo & three")
		);
		assert!(read(&text("  \n")).is_none());
	}

	#[test]
	fn a_drop_lays_out_its_pictures_else_its_text_else_its_links() {
		let blob = |name: &str, bytes: Vec<u8>| aiden_ui::input::Blob {
			name:  name.into(),
			mime:  String::new(),
			bytes: bytes.into(),
		};
		let data = aiden_ui::DragData {
			blobs: vec![
				blob("a.png", png(3, 3)),
				blob("b.txt", b"text".to_vec()),
				blob("c.png", png(5, 5)),
			],
			text: Some("caption".into()),
			..aiden_ui::DragData::default()
		};
		assert_eq!(pictures(dropped(data)).len(), 2);
		let links = aiden_ui::DragData {
			urls: vec!["https://a.example".into(), "https://b.example".into()],
			..aiden_ui::DragData::default()
		};
		assert!(
			matches!(dropped(links), Some(Incoming::Paste(Paste::Text(t))) if t == "https://a.example\nhttps://b.example")
		);
	}
}
