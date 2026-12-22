//! SVG documents without a renderer: XML parsing (including SVGZ), selector
//! matching and a CSS cascade, a host-independent evaluator for drawing and
//! geometry queries, and a resolved vector tree. Load a [`Tree`] from XML or a
//! byte stream, serialize it back to SVG, or use [`probe`] to read the
//! intrinsic size without resolving the document body.

use std::{borrow::Cow, cell::Cell, io::Read, ops::ControlFlow};

use flate2::bufread::GzDecoder;
use aiden_math::Size;
pub use aiden_path::{FillRule, LineCap, LineJoin, Path, PathBuilder, PathSink, StrokeStyle};

/// SVG document loading errors.
pub mod error;
/// Host-independent SVG traversal, resource resolution, drawing, and geometry
/// queries.
pub mod eval;
/// SVG parsing, resource resolution, and serialization options.
pub mod options;
/// SVG text placement, with shaping and outlines supplied by the host.
pub mod text;
/// The resolved SVG scene tree.
pub mod tree;
/// SVG length, angle, transform, and viewBox parsing.
pub mod units;
/// SVG XML serialization for resolved trees.
pub mod write;
use aiden_xml as xml;

pub use self::{
	error::*,
	options::*,
	text::{
		ColorGlyph, Shaper, SharedShaper, TextFlow, TypesetGlyph, TypesetMetrics, TypesetSpan,
		Typesetter,
	},
	tree::*,
};

const MAX_SVGZ_BYTES: usize = 64 * 1024 * 1024;
const MAX_EMBEDDED_SVG_DEPTH: usize = 8;

thread_local! {
	static SVG_PARSE_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// Only entering a new SVG parse takes a level, not resolving an image.
/// Resolver callbacks can call any `Tree` parse entry point; re-entry on
/// this thread inherits the active depth regardless of which options it uses.
struct ParseDepth;

impl ParseDepth {
	fn enter() -> Result<Self, Error> {
		SVG_PARSE_DEPTH.with(|depth| {
			let current = depth.get();
			if current > MAX_EMBEDDED_SVG_DEPTH {
				return Err(Error::EmbeddedImageDepthLimit);
			}
			depth.set(current + 1);
			Ok(Self)
		})
	}
}

impl Drop for ParseDepth {
	fn drop(&mut self) {
		SVG_PARSE_DEPTH.with(|depth| depth.set(depth.get() - 1));
	}
}

fn is_gzip(bytes: &[u8]) -> bool {
	bytes.starts_with(b"\x1f\x8b")
}

fn markup_start(bytes: &[u8]) -> Option<u8> {
	bytes
		.strip_prefix(b"\xef\xbb\xbf")
		.unwrap_or(bytes)
		.iter()
		.copied()
		.find(|&byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
}

fn has_svg_header(bytes: &[u8]) -> bool {
	is_gzip(bytes) || markup_start(bytes) == Some(b'<')
}

/// The XML bytes to parse or put on the clipboard, borrowed for an uncompressed
/// SVG.
///
/// # Errors
///
/// Returns [`Error::MalformedGZip`] for invalid gzip or more than 64 MiB of
/// inflated XML.
pub fn source_bytes(data: &[u8]) -> Result<Cow<'_, [u8]>, Error> {
	if is_gzip(data) {
		decompress_svgz(data).map(Cow::Owned)
	} else {
		Ok(Cow::Borrowed(data))
	}
}

/// Decompresses a gzip-compressed SVG document, up to 64 MiB of output.
///
/// # Errors
///
/// Returns [`Error::MalformedGZip`] if the gzip stream is invalid or if its
/// decompressed contents exceed the size limit.
pub fn decompress_svgz(data: &[u8]) -> Result<Vec<u8>, Error> {
	let mut output = Vec::new();
	GzDecoder::new(data)
		.take(MAX_SVGZ_BYTES as u64 + 1)
		.read_to_end(&mut output)
		.map_err(|_| Error::MalformedGZip)?;
	if output.len() > MAX_SVGZ_BYTES {
		return Err(Error::MalformedGZip);
	}
	Ok(output)
}

/// Reads the SVG's intrinsic size from its root tag, including for gzip input.
/// Stylesheets in the body and host-specific options do not affect this probe.
pub fn probe(bytes: &[u8]) -> Option<Size> {
	const HEAD: usize = 512;
	if is_gzip(bytes) {
		let mut decoder = GzDecoder::new(bytes);
		let mut head = Vec::with_capacity(HEAD);
		let mut limit = HEAD;
		loop {
			let remaining = limit - head.len();
			let read = decoder
				.by_ref()
				.take(remaining as u64)
				.read_to_end(&mut head);
			if let ControlFlow::Break(root) = xml::RootTag::parse_prefix(&head) {
				return root.and_then(|root| eval::probe_root(&root));
			}
			if !read.is_ok_and(|read| read == remaining) || limit == MAX_SVGZ_BYTES {
				return None;
			}
			limit = (limit * 2).min(MAX_SVGZ_BYTES);
		}
	}
	xml::RootTag::sniff(bytes).and_then(|root| eval::probe_root(&root))
}
