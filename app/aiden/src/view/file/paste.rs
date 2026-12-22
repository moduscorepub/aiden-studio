//! Pastes into a rendered Markdown view: the clipboard's Markdown in place of
//! its plain text, and an image, saved beside its document and linked there.

use aiden_editor::{FileHandle, markdown::MarkdownHandle};

use super::*;

/// The active file's mounted Markdown editor and its file policy owner.
fn markdown(app: &Aiden) -> Option<(FileHandle, MarkdownHandle)> {
	let file = file_handle(app, app.session.focus_id()?)?;
	Some((file, file.view(&app.ui)?.markdown()?))
}

/// Whether the focused rendered Markdown view takes copied Markdown in
/// place of plain text ([`pasted_markdown`]).
pub fn takes_markdown(app: &Aiden) -> bool {
	markdown(app).is_some_and(|(_, md)| {
		md.view(&app.ui)
			.is_some_and(|view| view.takes_markdown(&app.ui))
	})
}

/// The Markdown the focused Markdown view pastes from `clipboard`, if any.
///
/// The Markdown `clipboard` holds ([`aiden_ui::MARKDOWN_FLAVOR`]: what
/// copying rendered Markdown puts beside its plain text) when the focused
/// rendered Markdown view takes Markdown
/// ([`aiden_editor::markdown::MarkdownEditor::takes_markdown`]): what it
/// pastes in place of the text, so copied formatting pastes back.
pub fn pasted_markdown(app: &Aiden, clipboard: &dyn aiden_window::Clipboard) -> Option<String> {
	if !takes_markdown(app) {
		return None;
	}
	clipboard
		.flavors(&[aiden_ui::MARKDOWN_FLAVOR])
		.into_iter()
		.find_map(|(_, bytes)| String::from_utf8(bytes).ok())
		.filter(|text| !text.is_empty())
}

/// Pastes clipboard `image` into the focused rendered Markdown view.
///
/// The view takes the paste (a paste without text) and asks for the image
/// ([`EditorPolicy::paste_image`](aiden_editor::EditorPolicy::paste_image)),
/// which is saved beside the document and inserted. Returns whether such a view
/// has focus.
pub fn paste_markdown_image(app: &mut Aiden, image: aiden_window::Image) -> bool {
	let Some((handle, _)) = markdown(app) else {
		return false;
	};
	app.ui
		.set_state(handle.root(), super::editor_host::PendingPastedImage(image));
	app.ui
		.handle_input(aiden_ui::InputEvent::Paste(String::new()));
	let _ = app
		.ui
		.take_state::<super::editor_host::PendingPastedImage>(handle.root());
	true
}

/// Saves the pasted image of block `id` beside its document as
/// `<doc-stem>-<n>.png` (the first free `n`): its name, relative to the
/// document. `None` for documents not on this machine or not saved yet.
#[cfg(native)]
pub(super) fn save_pasted(app: &Aiden, id: u64, image: &aiden_window::Image) -> Option<String> {
	let block = app.session.pane(id).and_then(Pane::file)?;
	let path = &block.file.path;
	if block.is_note() || path.is_empty() || !crate::session::hosts::on_this_machine(block.file.host)
	{
		return None;
	}
	let dir = block.file.dir();
	let stem = path.file_stem()?.to_string_lossy().into_owned();
	let mut png = Vec::new();
	aiden_image::encode_png(image.width, image.height, &image.pixels, &mut png)
		.inspect_err(|error| tracing::warn!(%error, "pasted image not encoded"))
		.ok()?;
	let name = (1..=i32::MAX)
		.map(|n| format!("{stem}-{n}.png"))
		.find(|name| !dir.join(name).exists())?;
	std::fs::write(dir.join(&name), png)
		.inspect_err(|error| tracing::warn!(%error, %name, "pasted image not saved"))
		.ok()?;
	Some(name)
}

/// How a document in folder `dir` links to `path`: relative to `dir`
/// (`img/a.png`, `../b.pdf`) when both are absolute and share more than
/// the root, else `None` (the path as given).
pub(super) fn relative_link(dir: &Path, path: &Path) -> Option<String> {
	use std::path::Component;
	if !dir.is_absolute() || !path.is_absolute() {
		return None;
	}
	let from: Vec<Component<'_>> = dir.components().collect();
	let to: Vec<Component<'_>> = path.components().collect();
	let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
	if !from[..common]
		.iter()
		.any(|c| matches!(c, Component::Normal(_)))
	{
		return None;
	}
	let mut parts: Vec<String> = vec![String::from(".."); from.len() - common];
	parts.extend(
		to[common..]
			.iter()
			.map(|c| c.as_os_str().to_string_lossy().into_owned()),
	);
	Some(parts.join("/"))
}
