//! Errors returned when reading an SVG document.

/// The reason an SVG document could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum Error {
	/// The SVG source was not valid UTF-8.
	#[error("SVG source is not valid UTF-8")]
	NotAnUtf8Str,
	/// The gzip stream is invalid or its decompressed size exceeds the limit.
	#[error("invalid or oversized gzip-compressed SVG")]
	MalformedGZip,
	/// The document does not resolve to a finite, positive viewport size.
	#[error("SVG document has an invalid viewport size")]
	InvalidSize,
	/// The document exceeds the maximum number of allowed elements.
	#[error("SVG element limit exceeded")]
	ElementsLimitReached,
	/// An image would require opening another SVG beyond the nesting limit.
	#[error("embedded SVG image nesting limit exceeded")]
	EmbeddedImageDepthLimit,
	/// The XML root is not an SVG element in the SVG namespace.
	#[error("document does not have an SVG root element")]
	NotAnSvg,
	/// The SVG source contains malformed XML.
	#[error("invalid SVG XML: {0}")]
	Xml(#[from] aiden_xml::Error),
}
