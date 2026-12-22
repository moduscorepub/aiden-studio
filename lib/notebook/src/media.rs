//! MIME policy for Jupyter display bundles and nbformat. Bundle values and
//! metadata stay with the caller; a selection always borrows its offered key.

use aiden_filetype::{FileType, mime};

use crate::MimeBundle;

/// How a notebook representation is consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// A script for an interactive output page.
	Javascript,
	/// An HTML fragment.
	Html,
	/// Markdown source.
	Markdown,
	/// TeX math.
	Latex,
	/// An image, with its decoder/file identity.
	Image(FileType),
	/// A structured JSON value.
	Json,
	/// A base64-encoded PDF.
	Pdf,
	/// Plain or ANSI-colored text.
	Plain,
}

/// Which representations the destination can use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
	/// The live notebook view, in Jupyter rendermime order.
	Display {
		/// Whether the caller permits an active page for a script.
		interactive: bool,
	},
	/// nbconvert's Markdown export.
	Markdown,
	/// A static HTML page.
	Html,
}

use FileType::{Bmp, Gif, Jpeg, Png, Svg, Webp};
use Kind::{Html, Image, Javascript, Json, Latex, Markdown, Pdf, Plain};

const DISPLAY: &[Kind] = &[
	Javascript,
	Html,
	Markdown,
	Latex,
	Image(Svg),
	Image(Png),
	Image(Jpeg),
	Image(Gif),
	Image(Webp),
	Image(Bmp),
	Json,
	Pdf,
	Plain,
];
const MARKDOWN: &[Kind] = &[Html, Markdown, Image(Svg), Latex, Image(Png), Image(Jpeg), Plain];
const HTML: &[Kind] =
	&[Html, Image(Svg), Image(Png), Image(Jpeg), Image(Gif), Markdown, Latex, Json, Plain];

impl Kind {
	/// The canonical Jupyter wire key wins a tie with an alias or a
	/// parameterized spelling of the same representation.
	fn key(self) -> &'static str {
		match self {
			Javascript => mime::APPLICATION_JAVASCRIPT,
			Html => mime::TEXT_HTML,
			Markdown => mime::TEXT_MARKDOWN,
			Latex => mime::TEXT_LATEX,
			Image(file) => file.mime(),
			Json => mime::APPLICATION_JSON,
			Pdf => mime::APPLICATION_PDF,
			Plain => mime::TEXT_PLAIN,
		}
	}
}

/// The chosen representation, if supported, and whether a widget view was
/// offered but cannot run without kernel comms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Choice<'a> {
	/// The exact offered key and how its payload is consumed.
	pub show:   Option<(&'a str, Kind)>,
	/// A widget was present and must be passed over.
	pub widget: bool,
}

fn known(key: &str) -> Option<Kind> {
	if mime::is(key, mime::TEXT_LATEX) {
		return Some(Latex);
	}
	if mime::is(key, mime::TEXT_PLAIN) {
		return Some(Plain);
	}
	Some(match FileType::from_mime(key)? {
		FileType::JavaScript => Javascript,
		FileType::Html => Html,
		FileType::Markdown => Markdown,
		file @ (Svg | Png | Jpeg | Gif | Webp | Bmp) => Image(file),
		FileType::Json => Json,
		FileType::Pdf => Pdf,
		_ => return None,
	})
}

/// Select by destination priority, not the bundle's iteration order. Unknown
/// text and structured JSON are last-resort display representations; neither
/// may turn a disabled script or a widget into an active representation.
pub fn choose<'a>(keys: impl IntoIterator<Item = &'a str>, destination: Destination) -> Choice<'a> {
	let order = match destination {
		Destination::Display { .. } => DISPLAY,
		Destination::Markdown => MARKDOWN,
		Destination::Html => HTML,
	};
	let interactive = matches!(destination, Destination::Display { interactive: true });
	let mut choice = Choice { show: None, widget: false };
	let mut best = usize::MAX;
	for key in keys {
		if mime::is(key, mime::APPLICATION_VND_JUPYTER_WIDGET_VIEW_JSON) {
			choice.widget = true;
			continue;
		}
		let (rank, kind) = match known(key) {
			Some(Javascript) if !interactive => continue,
			Some(kind) => {
				let Some(rank) = order.iter().position(|&entry| entry == kind) else {
					continue;
				};
				(rank, kind)
			},
			None
				if matches!(destination, Destination::Display { .. })
					&& mime::is_family(key, "text") =>
			{
				(order.len(), Plain)
			},
			None if destination != Destination::Markdown && mime::is_json(key) => {
				(order.len() + 1, Json)
			},
			None => continue,
		};
		if rank < best || (rank == best && key == kind.key()) {
			best = rank;
			choice.show = Some((key, kind));
		}
	}
	choice
}

/// First offered key matching an explicit caller-supplied preference list.
pub fn preferred_key<'a>(
	keys: impl Iterator<Item = &'a str> + Clone,
	order: &[&str],
) -> Option<&'a str> {
	order.iter().find_map(|&preferred| {
		keys
			.clone()
			.find(|&key| key == preferred)
			.or_else(|| keys.clone().find(|key| mime::is(key, preferred)))
	})
}

/// nbconvert extracts the first attachment entry, regardless of type. This
/// is intentionally not the richer display/output selection order.
pub fn attachment<'a>(mut keys: impl Iterator<Item = &'a str>) -> Option<&'a str> {
	keys.next()
}

/// A Markdown `attachment:` image displays the first offered image, including
/// unregistered image subtypes. Its identity distinguishes an SVG document
/// from the base64 payloads; the wire key still addresses the original data.
pub fn image_attachment<'a>(
	mut keys: impl Iterator<Item = &'a str>,
) -> Option<(&'a str, Option<FileType>)> {
	let key = keys.find(|key| mime::is_family(key, "image"))?;
	Some((key, FileType::from_mime(key)))
}

/// Whether nbformat writes a text payload as a list of lines.
pub fn splits_lines(key: &str) -> bool {
	!mime::is_json(key)
		&& (mime::is_family(key, "text") || matches!(known(key), Some(Javascript | Image(Svg))))
}

/// Formats extracted beside Markdown exports, in nbconvert's order.
pub fn extracted<'a>(
	keys: impl Iterator<Item = &'a str> + Clone,
) -> impl Iterator<Item = (&'a str, FileType)> {
	[Png, Jpeg, Svg, FileType::Pdf]
		.into_iter()
		.filter_map(move |file| {
			keys
				.clone()
				.find(|&key| key == file.mime())
				.or_else(|| {
					keys
						.clone()
						.find(|key| FileType::from_mime(key) == Some(file))
				})
				.map(|key| (key, file))
		})
}

impl MimeBundle {
	/// Selects the best representation in this bundle for `destination`,
	/// returning its original key.
	pub fn choose(&self, destination: Destination) -> Choice<'_> {
		choose(self.0.keys().map(String::as_str), destination)
	}

	/// The first attachment key in nbconvert's extraction order.
	pub fn attachment_key(&self) -> Option<&str> {
		attachment(self.0.keys().map(String::as_str))
	}

	/// The first offered image attachment key and its recognized [`FileType`],
	/// if any.
	pub fn image_attachment(&self) -> Option<(&str, Option<FileType>)> {
		image_attachment(self.0.keys().map(String::as_str))
	}

	/// Formats extracted beside Markdown exports, in nbconvert's order.
	pub fn extracted(&self) -> impl Iterator<Item = (&str, FileType)> {
		extracted(self.0.keys().map(String::as_str))
	}
}

/// Which raw cells an exported document includes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Export {
	/// A Python script.
	Python,
	/// A Markdown document.
	Markdown,
	/// A static HTML page.
	Html,
}

impl Export {
	/// Whether the raw cell's source belongs verbatim in this export.
	pub fn includes_raw(self, key: &str) -> bool {
		match self {
			Self::Python => key.is_empty() || mime::is(key, mime::TEXT_X_PYTHON),
			Self::Markdown => key.is_empty() || matches!(known(key), Some(Markdown | Html)),
			Self::Html => matches!(known(key), Some(Html)),
		}
	}
}

/// Standard choices JupyterLab offers for a raw cell. Stored raw metadata
/// may name any media type, not just these menu entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawFormat {
	/// No format restriction.
	Unspecified,
	/// TeX source.
	Latex,
	/// reStructuredText.
	Rest,
	/// HTML.
	Html,
	/// Markdown.
	Markdown,
	/// Python source.
	Python,
	/// AsciiDoc.
	AsciiDoc,
}

impl RawFormat {
	/// The raw-format menu, in JupyterLab's order.
	pub const ALL: [Self; 7] = [
		Self::Unspecified,
		Self::Latex,
		Self::Rest,
		Self::Html,
		Self::Markdown,
		Self::Python,
		Self::AsciiDoc,
	];

	/// The `raw_mimetype` value, or the empty string to remove it.
	pub const fn key(self) -> &'static str {
		match self {
			Self::Unspecified => "",
			Self::Latex => mime::TEXT_LATEX,
			Self::Rest => mime::TEXT_RESTRUCTUREDTEXT,
			Self::Html => mime::TEXT_HTML,
			Self::Markdown => mime::TEXT_MARKDOWN,
			Self::Python => mime::TEXT_X_PYTHON,
			Self::AsciiDoc => mime::TEXT_ASCIIDOC,
		}
	}
}

/// Short output keys used in nbformat 3 before bundles had MIME keys.
pub const V3_MIMES: &[(&str, &str)] = &[
	("text", mime::TEXT_PLAIN),
	("html", mime::TEXT_HTML),
	("svg", mime::IMAGE_SVG_XML),
	("png", mime::IMAGE_PNG),
	("jpeg", mime::IMAGE_JPEG),
	("latex", mime::TEXT_LATEX),
	("json", mime::APPLICATION_JSON),
	("javascript", mime::APPLICATION_JAVASCRIPT),
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn preference_returns_the_offered_key_for_payload_and_metadata() {
		let html = "TEXT/HTML; charset=utf-8";
		let keys = [mime::TEXT_PLAIN, mime::IMAGE_PNG, html];
		for dest in
			[Destination::Display { interactive: false }, Destination::Html, Destination::Markdown]
		{
			assert_eq!(choose(keys, dest).show, Some((html, Html)));
		}
		let keys = [mime::TEXT_PLAIN, mime::IMAGE_SVG_XML, mime::TEXT_MARKDOWN];
		assert_eq!(choose(keys, Destination::Markdown).show, Some((mime::TEXT_MARKDOWN, Markdown)));
		assert_eq!(choose(keys, Destination::Html).show, Some((mime::IMAGE_SVG_XML, Image(Svg))));
	}

	#[test]
	fn richer_data_precedes_plain_text_and_canonical_keys_win_alias_ties() {
		let display = Destination::Display { interactive: false };
		let keys = [mime::TEXT_PLAIN, mime::IMAGE_JPEG, "image/png; name=first.png", mime::IMAGE_PNG];
		assert_eq!(choose(keys, display).show, Some((mime::IMAGE_PNG, Image(Png))));
		assert_eq!(
			choose([mime::TEXT_PLAIN, mime::APPLICATION_JSON], display).show,
			Some((mime::APPLICATION_JSON, Json))
		);
		assert_eq!(
			choose([mime::TEXT_PLAIN, mime::APPLICATION_PDF], display).show,
			Some((mime::APPLICATION_PDF, Pdf))
		);
		assert_eq!(choose([mime::TEXT_CSV], display).show, Some((mime::TEXT_CSV, Plain)));
		assert_eq!(choose(["application/x-thing"], display).show, None);
	}

	#[test]
	fn disabled_scripts_and_widgets_do_not_reenter_via_family_fallbacks() {
		let js = "TEXT/JAVASCRIPT; charset=utf-8";
		let widget = "application/vnd.jupyter.widget-view+json; version=2";
		let other = "application/vnd.plotly.v1+json";
		let keys = [widget, other, js];
		assert_eq!(choose(keys, Destination::Display { interactive: false }), Choice {
			show:   Some((other, Json)),
			widget: true,
		});
		assert_eq!(
			choose(keys, Destination::Display { interactive: true }).show,
			Some((js, Javascript))
		);
		assert_eq!(choose([widget], Destination::Html), Choice { show: None, widget: true });
	}
}
