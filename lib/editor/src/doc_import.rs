//! Table-driven document importers for read-only Document mode
//! (`Kind::Document`).
//!
//! Each format registers a [`DocImporter`] row in [`IMPORTERS`]; Word
//! documents (`.docx`, [`crate::docx`]) are the first entry. Importers
//! produce an [`ImportedDoc`] (Markdown body, embedded pictures, optional
//! table of contents and attachments) rendered by [`crate::DocxView`].

use std::{path::Path, sync::Arc};

use aiden_code::Kind;
use aiden_filetype::FileType;
use aiden_hash::HashMap;

/// The ZIP local file header signature (`.docx`, `.odt`, `.epub`).
const ZIP: &[u8] = b"PK\x03\x04";

/// One table-of-contents entry produced by a document importer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TocEntry {
	/// Display title of the section.
	pub title:  String,
	/// Heading anchor slug matching `data-anchor` in the rendered Markdown
	/// (without a leading `#`).
	pub anchor: String,
	/// Nesting depth (`1` for top-level headings).
	pub level:  u8,
}

/// An attachment embedded in a document (e.g. an email attachment).
#[derive(Clone, Debug)]
pub struct Attachment {
	/// File name of the attachment (e.g. `"report.pdf"`).
	pub name:  String,
	/// Optional MIME content type (e.g. `"application/pdf"`).
	pub mime:  Option<String>,
	/// Raw attachment bytes.
	pub bytes: Arc<[u8]>,
}

/// A document converted to Markdown for read-only rendering in
/// [`crate::DocxView`].
#[derive(Clone, Debug, Default)]
pub struct ImportedDoc {
	/// The document body as Markdown.
	pub markdown:    String,
	/// Embedded media/pictures keyed by the source path used in `markdown`.
	pub media:       HashMap<String, Arc<[u8]>>,
	/// Optional table of contents for in-document anchor navigation.
	pub toc:         Vec<TocEntry>,
	/// Optional attachments offered for opening via
	/// [`crate::EditorAction::OpenAttachment`].
	pub attachments: Vec<Attachment>,
}

impl From<crate::docx::Docx> for ImportedDoc {
	fn from(docx: crate::docx::Docx) -> Self {
		Self {
			markdown:    docx.markdown,
			media:       docx.media,
			toc:         Vec::new(),
			attachments: Vec::new(),
		}
	}
}

/// One row of [`IMPORTERS`]: recognizes and converts a document format into an
/// [`ImportedDoc`].
#[derive(Clone, Copy)]
pub struct DocImporter {
	/// The file identity handled by this importer.
	pub kind:    FileType,
	/// Verifies whether `head` at `path` matches this format.
	pub matches: fn(&Path, &[u8]) -> bool,
	/// Parses full document `bytes` into an [`ImportedDoc`].
	pub import:  fn(&[u8]) -> Result<ImportedDoc, String>,
}

/// The Word document (`.docx`) importer.
pub const DOCX_IMPORTER: DocImporter = DocImporter {
	kind:    FileType::Docx,
	matches: |_path, head| head.starts_with(ZIP),
	import:  |bytes| {
		crate::docx::parse(bytes)
			.map(ImportedDoc::from)
			.map_err(|e| e.to_string())
	},
};

/// Registered document importers, consulted by sniffing and [`import`].
///
/// Phase 1 slots (ODT, RTF, EPUB, EML, MBOX, …) add rows here.
pub const IMPORTERS: &[DocImporter] = &[
	DOCX_IMPORTER,
	crate::rtf::IMPORTER,
	crate::mail::EML_IMPORTER,
	crate::mail::MBOX_IMPORTER,
	crate::odt::IMPORTER,
	crate::epub::IMPORTER,
];

/// The importer for a recognized document path.
fn by_path(path: &Path) -> Option<&'static DocImporter> {
	let kind = FileType::from_path(path)?;
	IMPORTERS.iter().find(|imp| imp.kind == kind)
}

/// Whether `head` at `path` matches a registered document importer.
///
/// For a recognized document path only its importer is consulted, so a
/// misnamed file (e.g. a plain-text `.docx`) is rejected.
pub fn matches(path: &Path, head: &[u8]) -> bool {
	if let Some(imp) = by_path(path) {
		return (imp.matches)(path, head);
	}
	IMPORTERS.iter().any(|imp| (imp.matches)(path, head))
}

/// Unambiguous content-based document detection for
/// [`crate::sniff::MAGIC_RULES`].
///
/// Generic ZIP headers (`PK\x03\x04`) are *not* claimed here unless the first
/// entry unambiguously names a document format (e.g. `word/document.xml`), so
/// ordinary `.zip` archives and `.usdz` packages are unaffected.
pub fn sniff_magic(_path: &Path, head: &[u8]) -> Option<Kind> {
	if head.starts_with(ZIP) && first_zip_entry(head) == Some(b"word/document.xml".as_slice()) {
		return Some(Kind::Document);
	}
	if crate::rtf::is_rtf(head) {
		return Some(Kind::Document);
	}
	None
}

/// Returns the filename of the first local ZIP header in `head`, if complete.
fn first_zip_entry(head: &[u8]) -> Option<&[u8]> {
	if head.len() < 30 || !head.starts_with(ZIP) {
		return None;
	}
	let name_len = usize::from(u16::from_le_bytes([head[26], head[27]]));
	head.get(30..30 + name_len)
}

/// Imports document `bytes` at `path` via [`IMPORTERS`].
///
/// Prefers the importer for `path`, then any importer matching `bytes`,
/// falling back to [`crate::docx::parse`].
///
/// # Errors
///
/// Returns the importer's error message if parsing fails.
pub fn import(path: &Path, bytes: &[u8]) -> Result<ImportedDoc, String> {
	if let Some(imp) = by_path(path) {
		return (imp.import)(bytes);
	}
	let head = &bytes[..bytes.len().min(crate::SNIFF_LEN)];
	for importer in IMPORTERS {
		if (importer.matches)(path, head) {
			return (importer.import)(bytes);
		}
	}
	crate::docx::parse(bytes)
		.map(ImportedDoc::from)
		.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
	use super::*;

	/// CRC-32 (IEEE) for constructing a minimal stored ZIP in tests.
	fn crc32(bytes: &[u8]) -> u32 {
		let mut crc = !0u32;
		for &byte in bytes {
			crc ^= u32::from(byte);
			for _ in 0..8 {
				crc = if crc & 1 == 1 {
					(crc >> 1) ^ 0xedb8_8320
				} else {
					crc >> 1
				};
			}
		}
		!crc
	}

	/// Builds a stored ZIP archive of `(name, data)` entries.
	fn stored_zip(files: &[(&str, &str)]) -> Vec<u8> {
		let mut out = Vec::new();
		let mut central = Vec::new();
		for (name, data) in files {
			let offset = u32::try_from(out.len()).unwrap();
			let (crc, len) = (crc32(data.as_bytes()), u32::try_from(data.len()).unwrap());
			let name_len = u16::try_from(name.len()).unwrap();
			let mut head = Vec::new();
			head.extend(0x0403_4b50u32.to_le_bytes());
			head.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
			head.extend(crc.to_le_bytes());
			head.extend(len.to_le_bytes());
			head.extend(len.to_le_bytes());
			head.extend(name_len.to_le_bytes());
			head.extend([0, 0]);
			out.extend(&head);
			out.extend(name.as_bytes());
			out.extend(data.as_bytes());
			central.extend(0x0201_4b50u32.to_le_bytes());
			central.extend([20, 0]);
			central.extend(&head[4..28]);
			central.extend([0; 12]);
			central.extend(offset.to_le_bytes());
			central.extend(name.as_bytes());
		}
		let (start, size) =
			(u32::try_from(out.len()).unwrap(), u32::try_from(central.len()).unwrap());
		let count = u16::try_from(files.len()).unwrap();
		out.extend(central);
		out.extend(0x0605_4b50u32.to_le_bytes());
		out.extend([0, 0, 0, 0]);
		out.extend(count.to_le_bytes());
		out.extend(count.to_le_bytes());
		out.extend(size.to_le_bytes());
		out.extend(start.to_le_bytes());
		out.extend([0, 0]);
		out
	}

	#[test]
	fn matches_accepts_docx_zip_and_rejects_plain_text() {
		assert!(matches(Path::new("report.docx"), b"PK\x03\x04rest"));
		assert!(matches(Path::new("REPORT.DOCX"), b"PK\x03\x04rest"));
		assert!(!matches(Path::new("notes.docx"), b"plain words"));
	}

	#[test]
	fn sniff_magic_distinguishes_docx_entry_from_generic_zip() {
		let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#;
		let docx = stored_zip(&[("word/document.xml", doc_xml)]);
		let other = stored_zip(&[("image.png", "not-a-doc")]);
		assert_eq!(sniff_magic(Path::new("mystery.bin"), &docx), Some(Kind::Document));
		assert_eq!(sniff_magic(Path::new("photos.zip"), &other), None);
	}

	#[test]
	fn import_dispatches_docx_cleanly() {
		let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello world</w:t></w:r></w:p></w:body></w:document>"#;
		let docx = stored_zip(&[("word/document.xml", doc_xml)]);
		let imported = import(Path::new("memo.docx"), &docx).expect("docx imports");
		assert_eq!(imported.markdown, "Hello world\n");
		assert!(imported.toc.is_empty());
		assert!(imported.attachments.is_empty());
		assert!(import(Path::new("broken.docx"), b"not a zip").is_err());
	}
}
