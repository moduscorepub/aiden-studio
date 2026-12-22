//! What a paste into one of Companion's fields becomes ([`paste`]): the pill's,
//! or a Companion block's ([`super::block`]).
//!
//! The clipboard's files, an image alone, or text of more than [`WORDS`]
//! words become attachments: a token at the caret, written as omp's composer
//! writes its own (the Nerd glyph of `chip.paste`, `chip.image` or
//! `chip.video`, then `#N`) and kept whole by the field (an atom: the caret
//! steps over it, one ⌫ deletes all of it, it shows in the accent). The
//! question carries the attachments whose tokens it still holds ([`take`]);
//! shorter text goes into the field as typed. A Companion on another machine
//! (a browser tab's, an iOS window's) can't reach a file by its path here:
//! images go to her as bytes, other files are copied to her host first and
//! attached by their copies' paths there once they arrive
//! ([`crate::view::upload`]; a browser tab reads no files).

use std::{
	fmt::Write as _,
	io::Read as _,
	path::{Path, PathBuf},
};

use serde_json::{Value, json};
use aiden_encoding::base64::{Engine as _, STANDARD};
use aiden_filetype::{
	Class, FileType,
	clipboard::{PICTURE_HEAD, sniff_picture},
};
use aiden_kit::field::Atoms;
use aiden_ui::{Document, InputEvent, NodeId};
use aiden_window::ClipboardData;
use aiden_companion::{Attachment, Image};

use super::Aiden;

/// The most words a paste may have and still go into the field as text.
const WORDS: usize = 10;

/// Stored on the composer input for exactly the lifetime of the draft.
struct Attached {
	/// Its number (`#1`), counted in its field.
	n:    u32,
	/// What the question carries.
	body: Attachment,
}

impl Attached {
	/// Its token in the field: the glyph, then `#N`.
	fn token(&self) -> String {
		format!("{}#{}", kind(&self.body).1, self.n)
	}
}

/// What a paste becomes.
#[derive(Debug, PartialEq, Eq)]
enum Pasted {
	/// Text for the field.
	Text(String),
	/// Attachments.
	Attach(Vec<Attachment>),
}

/// The Companion field that has the keys: the pill's while she shows, or a
/// Companion block's.
fn field(app: &Aiden) -> Option<NodeId> {
	let focused = app.ui.focused()?;
	let pill = app.companion.open && focused == app.companion.input(&app.ui);
	(pill || app.ui.has_class(focused, super::block::INPUT)).then_some(focused)
}

/// Whether a paste goes to Companion: one of her fields has the keys.
pub fn takes_paste(app: &Aiden) -> bool {
	field(app).is_some()
}

/// Pastes the clipboard's `data` into the Companion field that has the keys
/// ([`pasted`] says how).
pub fn paste(app: &mut Aiden, data: ClipboardData) {
	let Some(input) = field(app) else {
		return;
	};
	match pasted(data) {
		Some(Pasted::Text(text)) => {
			app.ui.handle_input(InputEvent::Paste(text));
		},
		Some(Pasted::Attach(list)) => {
			let (list, files) = split(list, super::thinks_here(app));
			for body in list {
				add(app, input, body);
			}
			#[cfg(native)]
			upload(app, input, files);
			// A browser tab reads no files by their paths.
			#[cfg(wasm)]
			drop(files);
		},
		None => {},
	}
}

/// `list` as attached at once, and the files among it to copy to her host
/// first: none when she runs on this machine (`local`), which reads them by
/// their paths.
fn split(list: Vec<Attachment>, local: bool) -> (Vec<Attachment>, Vec<PathBuf>) {
	if local {
		return (list, Vec::new());
	}
	let mut files = Vec::new();
	let list = list
		.into_iter()
		.filter_map(|body| match body {
			Attachment::File(path) => {
				files.push(path);
				None
			},
			body => Some(body),
		})
		.collect();
	(list, files)
}

/// Copies `files` to her host ([`crate::view::upload`]), attached to field
/// `input` once there ([`uploaded`]).
#[cfg(native)]
fn upload(app: &mut Aiden, input: NodeId, files: Vec<PathBuf>) {
	let home = app
		.companion
		.brain
		.as_ref()
		.and_then(super::brain::Brain::host)
		.and_then(super::brain::HostBrain::home);
	if let Some(host) = home {
		crate::view::upload::start(app, host, files, crate::view::upload::Target::Companion(input));
	}
}

/// Attaches `paths`, files on her host, to field `input` while it is there.
pub fn uploaded(app: &mut Aiden, input: NodeId, paths: &[PathBuf]) {
	if !app.ui.contains(input) || !app.ui.is_attached(input) {
		return;
	}
	for path in paths {
		add(app, input, Attachment::File(path.clone()));
	}
}

/// What `data` pasted into her field becomes: its files (Finder's copy names
/// them in its text too), else its text, typed up to [`WORDS`] words, else
/// its image; `None` when it holds none of them.
fn pasted(data: ClipboardData) -> Option<Pasted> {
	let files: Vec<Attachment> = data.files.into_iter().map(file).collect();
	if !files.is_empty() {
		return Some(Pasted::Attach(files));
	}
	if let Some(text) = data.text.filter(|t| !t.is_empty()) {
		return Some(if text.split_whitespace().count() > WORDS {
			Pasted::Attach(vec![Attachment::Text(text)])
		} else {
			Pasted::Text(text)
		});
	}
	let image = data.image?;
	let mut png = Vec::new();
	aiden_image::encode_png(image.width, image.height, &image.pixels, &mut png).ok()?;
	let image =
		Image { mime: String::from(aiden_filetype::mime::IMAGE_PNG), data: STANDARD.encode(png) };
	Some(Pasted::Attach(vec![Attachment::Image(image)]))
}

/// A pasted file: a PNG, JPEG, GIF or WebP as an image the model sees,
/// anything else (a video, a document) by its path.
fn file(path: PathBuf) -> Attachment {
	image_file(&path).map_or(Attachment::File(path), Attachment::Image)
}

/// The image at `path` when its bytes start like one the model reads (a
/// video is never read whole).
fn image_file(path: &Path) -> Option<Image> {
	read_image(path, None).ok()
}

/// Reads the regular file at `path` as a PNG, JPEG, GIF or WebP the model
/// sees, sniffed by content; `limit` caps its size in bytes. The error says
/// why it isn't one.
pub(super) fn read_image(path: &Path, limit: Option<u64>) -> Result<Image, String> {
	let mut file = std::fs::File::open(path).map_err(|e| match e.kind() {
		std::io::ErrorKind::NotFound => {
			aiden_i18n::tr!("files_companion.companion_attach.not_found").into_owned()
		},
		_ => e.to_string(),
	})?;
	let meta = file.metadata().map_err(|e| e.to_string())?;
	if !meta.is_file() {
		return Err(aiden_i18n::tr!("files_companion.companion_attach.not_a_regular_file").into_owned());
	}
	let too_big = || {
		aiden_i18n::tr!(
			"files_companion.companion_attach.over_limit_mib",
			limit = limit.unwrap_or(0) / (1024 * 1024)
		)
	};
	if limit.is_some_and(|limit| meta.len() > limit) {
		return Err(too_big());
	}
	let mut head = [0; PICTURE_HEAD];
	let not_image =
		|| aiden_i18n::tr!("files_companion.companion_attach.not_a_png_jpeg_gif_webp_image").into_owned();
	file.read_exact(&mut head).map_err(|_| not_image())?;
	let format = sniff_picture(&head).ok_or_else(not_image)?;
	let mut bytes = head.to_vec();
	let rest = limit.map_or(u64::MAX, |limit| (limit + 1).saturating_sub(head.len() as u64));
	(&mut file)
		.take(rest)
		.read_to_end(&mut bytes)
		.map_err(|e| e.to_string())?;
	if limit.is_some_and(|limit| bytes.len() as u64 > limit) {
		return Err(too_big());
	}
	Ok(Image { mime: format.mime().to_owned(), data: STANDARD.encode(bytes) })
}

/// What `body` is called and the Nerd glyph its token shows, with the space
/// after it: omp's composer chips' glyphs for pasted text, images and
/// videos, Font Awesome's file for any other file. Two spaces leave about
/// half an em before `#N`; the image and film glyphs overhang their advance
/// by a space, so they get three.
fn kind(body: &Attachment) -> (&'static str, &'static str) {
	match body {
		Attachment::Text(_) => ("text", "\u{f15c}  "),
		Attachment::Image(_) => ("image", "\u{f03e}   "),
		Attachment::File(path) => match FileType::from_path(path).map(FileType::class) {
			Some(Class::Video) => ("video", "\u{f008}   "),
			Some(Class::Audio) => ("audio", "\u{f001}  "),
			_ => ("file", "\u{f15b}  "),
		},
	}
}

/// Whether field `input` still holds `attached`'s token.
fn held(ui: &Document, input: NodeId, attached: &Attached) -> bool {
	let (value, token) = (ui.input_value(input), attached.token());
	Atoms::of(ui, input)
		.iter()
		.any(|atom| value[atom.range.clone()] == token)
}

/// The custom highlight attachment tokens paint in: the Companion fields'
/// `::highlight(companion-attachment)` (`companion.css`, `companion-block.css`).
const HIGHLIGHT: &str = "companion-attachment";

/// Puts `body`'s token at field `input`'s caret as `#N`, one past the
/// highest still there.
fn add(app: &mut Aiden, input: NodeId, body: Attachment) {
	let ui = &mut app.ui;
	let mut draft = ui.take_state::<Vec<Attached>>(input).unwrap_or_default();
	draft.retain(|a| held(ui, input, a));
	let n = draft.last().map_or(1, |a| a.n + 1);
	let attached = Attached { n, body };
	Atoms::insert(ui, input, &attached.token(), HIGHLIGHT);
	draft.push(attached);
	ui.set_state(input, draft);
}

/// Field `input`'s question with each token as its `#N`, and the
/// attachments whose tokens it holds, by number; none of its own are left
/// behind.
pub(super) fn take(app: &mut Aiden, input: NodeId) -> (String, Vec<(u32, Attachment)>) {
	let mut attached = app
		.ui
		.take_state::<Vec<Attached>>(input)
		.unwrap_or_default();
	let value = app.ui.input_value(input);
	let (mut text, mut kept, mut at) = (String::with_capacity(value.len()), Vec::new(), 0);
	for atom in Atoms::of(&app.ui, input).iter().map(|a| &a.range) {
		let token = &value[atom.clone()];
		let Some(i) = attached.iter().position(|a| a.token() == token) else {
			continue;
		};
		let Attached { n, body, .. } = attached.swap_remove(i);
		text.push_str(&value[at..atom.start]);
		let _ = write!(text, "#{n}");
		kept.push((n, body));
		at = atom.end;
	}
	text.push_str(&value[at..]);
	kept.sort_by_key(|&(n, _)| n);
	(text, kept)
}

/// The attachments field `input` holds, for `state`.
pub(super) fn state(app: &Aiden, input: NodeId) -> Value {
	app.ui
		.state::<Vec<Attached>>(input)
		.into_iter()
		.flatten()
		.filter(|a| held(&app.ui, input, a))
		.map(|a| json!({ "n": a.n, "kind": kind(&a.body).0 }))
		.collect()
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use aiden_color::Rgba8;
	use aiden_ui::EditCommand;

	use super::*;
	use crate::{session::Session, settings::Settings};

	fn text(text: &str) -> ClipboardData {
		ClipboardData { text: Some(text.to_owned()), ..ClipboardData::default() }
	}

	#[test]
	fn text_goes_into_the_field_up_to_ten_words_and_attaches_past_them() {
		let ten = "one two three four five six seven eight nine ten";
		assert_eq!(pasted(text(ten)), Some(Pasted::Text(ten.to_owned())));
		let eleven = format!("{ten}\neleven");
		assert_eq!(
			pasted(text(&eleven)),
			Some(Pasted::Attach(vec![Attachment::Text(eleven.clone())]))
		);
	}

	#[test]
	fn a_question_carries_the_attachments_whose_tokens_it_holds() {
		let mut app = Aiden::new(Session::new(Settings::default(), std::env::temp_dir(), true));
		super::super::open(&mut app);
		let input = app.companion.input(&app.ui);
		let key = |app: &mut Aiden, event| {
			app.ui.handle_input(event);
		};
		let file = |path: &str| ClipboardData {
			files: vec![PathBuf::from(path)],
			..ClipboardData::default()
		};
		key(&mut app, InputEvent::Text(String::from("compare")));
		paste(&mut app, text(&"word ".repeat(11)));
		paste(&mut app, file("/tmp/clip.mov"));
		assert_eq!(app.ui.input_value(input), "compare \u{f15c}  #1 \u{f008}   #2 ");
		// The space after the video's token, then all of it.
		key(&mut app, InputEvent::Command(EditCommand::DeleteBackward));
		key(&mut app, InputEvent::Command(EditCommand::DeleteBackward));
		paste(&mut app, file("/tmp/notes.pdf"));
		assert_eq!(app.ui.input_value(input), "compare \u{f15c}  #1 \u{f15b}  #2 ");

		let (question, attached) = take(&mut app, input);
		assert_eq!(question, "compare #1 #2 ");
		assert_eq!(attached, [
			(1, Attachment::Text("word ".repeat(11))),
			(2, Attachment::File(PathBuf::from("/tmp/notes.pdf"))),
		]);
	}

	#[test]
	fn files_win_over_their_names_and_text_over_an_image() {
		let dir = tempfile::tempdir().expect("a temporary directory");
		let (png, clip) = (dir.path().join("shot.png"), dir.path().join("clip.MOV"));
		let mut bytes = Vec::new();
		aiden_image::encode_png(1, 1, &[Rgba8::new(255, 0, 0, 255)], &mut bytes).unwrap();
		std::fs::write(&png, &bytes).unwrap();
		std::fs::write(&clip, b"\0\0\0\x18ftypqt  ").unwrap();
		let image = aiden_window::Image {
			width:    1,
			height:   1,
			scale:    1.0,
			pixels:   Arc::from([Rgba8::new(0, 0, 0, 255)]),
			template: false,
		};
		let finder = ClipboardData {
			text: Some(String::from("shot.png clip.MOV")),
			image: Some(image.clone()),
			files: vec![png, clip.clone()],
			..ClipboardData::default()
		};
		let Some(Pasted::Attach(list)) = pasted(finder) else {
			panic!("files attach");
		};
		let image_file = Attachment::Image(Image {
			mime: String::from("image/png"),
			data: STANDARD.encode(&bytes),
		});
		assert_eq!(list, [image_file.clone(), Attachment::File(clip.clone())]);
		assert_eq!(kind(&list[1]).0, "video");
		assert_eq!(kind(&Attachment::File(PathBuf::from("/tmp/song.mp3"))), ("audio", "\u{f001}  "));
		// Here she reads every file by its path.
		assert_eq!(split(list.clone(), true), (list.clone(), Vec::new()));
		// A Companion on another machine gets the image's bytes at once and the
		// video once copied to her host, never a path here.
		assert_eq!(split(list, false), (vec![image_file], vec![clip]));

		let both = ClipboardData { image: Some(image.clone()), ..text("a caption") };
		assert_eq!(pasted(both), Some(Pasted::Text(String::from("a caption"))));
		let Some(Pasted::Attach(list)) =
			pasted(ClipboardData { image: Some(image), ..ClipboardData::default() })
		else {
			panic!("an image alone attaches");
		};
		assert!(matches!(&list[0], Attachment::Image(i) if i.mime == "image/png"));
		assert_eq!(pasted(ClipboardData::default()), None);
	}
}
