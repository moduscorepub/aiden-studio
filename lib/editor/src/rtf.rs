//! Rich Text Format (`.rtf`, RTF 1.x) importer for the file view's read-only
//! Document mode ([`crate::DocxView`]).
//!
//! [`parse`] scans an RTF byte stream with a bounded group-state stack and
//! converts its body into an [`ImportedDoc`] (Markdown plus embedded
//! pictures in [`ImportedDoc::media`]):
//!
//! - Paragraphs (`\par`), hard line breaks (`\line`), tabs (`\tab`), quotes and
//!   special characters (`\~`, `\-`, `\_`, `\emdash`, `\endash`, `\lquote`,
//!   `\rquote`, `\ldblquote`, `\rdblquote`, `\bullet`).
//! - Character formatting: bold (`\b`), italic (`\i`), strikethrough
//!   (`\strike`), hidden text (`\v`) omitted, and `\plain` reset.
//! - Headings inferred from `\stylesheet` definitions, `\outlinelevelN`, or
//!   standalone large font sizes (`\fsN`).
//! - Bulleted and numbered lists (`\pntext` / `\listtext`, `\ilvlN`).
//! - Hyperlinks (`{\field{\*\fldinst HYPERLINK "url"}{\fldrslt text}}`).
//! - Tables (`\trowd` / `\intbl` / `\cell` / `\row`).
//! - Unicode (`\uN` with UTF-16 surrogate pairs and `\ucN` fallback skipping)
//!   and single-/multi-byte code pages (`\'hh` via `\ansicpgN`, `\ansi`,
//!   `\mac`, `\pc`, `\pca`, and `\fonttbl` charsets).
//! - Embedded pictures (`\pict` with `\pngblip` / `\jpegblip` hex or `\binN`
//!   payloads) stored in [`ImportedDoc::media`].
//! - Metadata and ignorable destinations (`\fonttbl`, `\colortbl`,
//!   `\stylesheet`, `\info`, `\header*`, `\footer*`, `\listtable`,
//!   `\listoverridetable`, `{\*\...}`) skipped cleanly.

use std::{fmt::Write as _, sync::Arc};

use aiden_filetype::FileType;
use aiden_hash::{HashMap, HashSet};
use aiden_textbuf::encoding::{Encoding, UTF_8, WINDOWS_1252};

use crate::doc_import::{DocImporter, ImportedDoc};

/// Maximum braced group nesting depth accepted from untrusted input.
const MAX_DEPTH: usize = 512;
/// Maximum Markdown output size produced from one document (32 MiB).
const MAX_OUTPUT: usize = 32 * 1024 * 1024;
/// Maximum decoded byte size of a single embedded picture (16 MiB).
const MAX_PICT_BYTES: usize = 16 * 1024 * 1024;
/// Maximum combined byte size of all embedded pictures (64 MiB).
const MAX_TOTAL_MEDIA: usize = 64 * 1024 * 1024;
/// Maximum stylesheet entries retained.
const MAX_STYLES: usize = 4_096;
/// Maximum font-table codepage entries retained.
const MAX_FONTS: usize = 4_096;
/// Maximum nested `\field` depth tracked.
const MAX_FIELD_DEPTH: usize = 64;
/// Maximum columns kept in a single table row.
const MAX_CELLS_PER_ROW: usize = 256;
/// Maximum bytes collected for a `\fldinst` instruction.
const MAX_FLDINST_BYTES: usize = 8_192;
/// Maximum bytes collected for a `\pntext` / `\listtext` marker.
const MAX_LISTTEXT_BYTES: usize = 128;
/// Maximum bytes collected for a stylesheet entry name.
const MAX_STYLE_NAME_BYTES: usize = 128;

/// Why an RTF document could not be imported.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RtfError {
	/// Input does not begin with an RTF `{\rtf` header.
	#[error("not a valid RTF document")]
	NotRtf,
	/// Group brace nesting exceeded [`MAX_DEPTH`].
	#[error("RTF group nesting exceeds limit")]
	NestingTooDeep,
	/// Converted document exceeded [`MAX_OUTPUT`].
	#[error("RTF document output exceeds limit")]
	OutputTooLarge,
}

/// Whether `head` begins with an RTF header (`{\rtf`, allowing leading ASCII
/// whitespace).
pub fn is_rtf(head: &[u8]) -> bool {
	head.trim_ascii_start().starts_with(b"{\\rtf")
}

/// Document importer registration for Rich Text Format (`.rtf`) files.
pub const IMPORTER: DocImporter = DocImporter {
	kind:    FileType::Rtf,
	matches: |_path, head| is_rtf(head),
	import:  |bytes| parse(bytes).map_err(|e| e.to_string()),
};

/// Parses an RTF 1.x byte slice into an [`ImportedDoc`].
///
/// # Errors
///
/// Returns [`RtfError::NotRtf`] when `bytes` does not begin with `{\rtf`,
/// [`RtfError::NestingTooDeep`] if brace depth exceeds [`MAX_DEPTH`], or
/// [`RtfError::OutputTooLarge`] if converted text exceeds [`MAX_OUTPUT`].
pub fn parse(bytes: &[u8]) -> Result<ImportedDoc, RtfError> {
	let _span = tracing::debug_span!("rtf_parse", bytes = bytes.len()).entered();
	if !is_rtf(bytes) {
		return Err(RtfError::NotRtf);
	}
	Parser::new(bytes).parse()
}

// ---------------------------------------------------------------- code pages

/// Active single- or multi-byte character encoding for `\'hh` escapes and raw
/// 8-bit text bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodePage {
	/// A WHATWG / Windows / Mac / UTF-8 encoding backed by `encoding_rs`.
	Encoding(&'static Encoding),
	/// IBM PC code page 437 (`\pc`, `\ansicpg437`).
	Cp437,
	/// IBM PC multilingual code page 850 (`\pca`, `\ansicpg850`).
	Cp850,
}

impl Default for CodePage {
	fn default() -> Self {
		Self::Encoding(WINDOWS_1252)
	}
}

impl CodePage {
	/// Decodes `raw` bytes under this code page and appends them to `out`.
	fn decode(self, raw: &[u8], out: &mut String) {
		match self {
			Self::Encoding(enc) => {
				let (decoded, _) = enc.decode_without_bom_handling(raw);
				out.push_str(&decoded);
			},
			Self::Cp437 => {
				for &b in raw {
					if b < 0x80 {
						out.push(char::from(b));
					} else {
						out.push(CP437[usize::from(b - 0x80)]);
					}
				}
			},
			Self::Cp850 => {
				for &b in raw {
					if b < 0x80 {
						out.push(char::from(b));
					} else {
						out.push(CP850[usize::from(b - 0x80)]);
					}
				}
			},
		}
	}
}

/// Maps an RTF `\ansicpgN` / `\cpgN` numeric code page identifier to a
/// [`CodePage`].
fn codepage_from_id(id: i32) -> Option<CodePage> {
	let enc = match id {
		437 => return Some(CodePage::Cp437),
		850 => return Some(CodePage::Cp850),
		866 => Encoding::for_label(b"ibm866"),
		874 => Encoding::for_label(b"windows-874"),
		932 => Encoding::for_label(b"shift_jis"),
		936 => Encoding::for_label(b"gbk"),
		949 => Encoding::for_label(b"euc-kr"),
		950 => Encoding::for_label(b"big5"),
		1250 => Encoding::for_label(b"windows-1250"),
		1251 => Encoding::for_label(b"windows-1251"),
		1252 | 28591 => Some(WINDOWS_1252),
		1253 => Encoding::for_label(b"windows-1253"),
		1254 => Encoding::for_label(b"windows-1254"),
		1255 => Encoding::for_label(b"windows-1255"),
		1256 => Encoding::for_label(b"windows-1256"),
		1257 => Encoding::for_label(b"windows-1257"),
		1258 => Encoding::for_label(b"windows-1258"),
		10000 => Encoding::for_label(b"macintosh"),
		20866 => Encoding::for_label(b"koi8-r"),
		21866 => Encoding::for_label(b"koi8-u"),
		28592 => Encoding::for_label(b"iso-8859-2"),
		28593 => Encoding::for_label(b"iso-8859-3"),
		28594 => Encoding::for_label(b"iso-8859-4"),
		28595 => Encoding::for_label(b"iso-8859-5"),
		28596 => Encoding::for_label(b"iso-8859-6"),
		28597 => Encoding::for_label(b"iso-8859-7"),
		28598 => Encoding::for_label(b"iso-8859-8"),
		28605 => Encoding::for_label(b"iso-8859-15"),
		65001 => Some(UTF_8),
		_ => None,
	};
	enc.map(CodePage::Encoding)
}

/// Maps a non-default `\fcharsetN` value from `\fonttbl` to its [`CodePage`].
fn codepage_from_charset(charset: i32) -> Option<CodePage> {
	let id = match charset {
		77 => 10000,
		128 => 932,
		129 => 949,
		134 => 936,
		136 => 950,
		161 => 1253,
		162 => 1254,
		163 => 1258,
		177 => 1255,
		178 => 1256,
		186 => 1257,
		204 => 1251,
		222 => 874,
		238 => 1250,
		255 => 437,
		_ => return None,
	};
	codepage_from_id(id)
}

/// Unicode mapping for IBM CP437 bytes `0x80..=0xff`.
const CP437: [char; 128] = [
	'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
	'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
	'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
	'╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
	'╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
	'▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
	'≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{00a0}',
];

/// Unicode mapping for IBM CP850 bytes `0x80..=0xff`.
const CP850: [char; 128] = [
	'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
	'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', 'ø', '£', 'Ø', '×', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
	'ª', 'º', '¿', '®', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', 'Á', 'Â', 'À', '©',
	'╣', '║', '╗', '╝', '¢', '¥', '┐', '└', '┴', '┬', '├', '─', '┼', 'ã', 'Ã', '╚', '╔', '╩', '╦',
	'╠', '═', '╬', '¤', 'ð', 'Ð', 'Ê', 'Ë', 'È', 'ı', 'Í', 'Î', 'Ï', '┘', '┌', '█', '▄', '¦', 'Ì',
	'▀', 'Ó', 'ß', 'Ô', 'Ò', 'õ', 'Õ', 'µ', 'þ', 'Þ', 'Ú', 'Û', 'Ù', 'ý', 'Ý', '¯', '´', '\u{00ad}',
	'±', '‗', '¾', '¶', '§', '÷', '¸', '°', '¨', '·', '¹', '³', '²', '■', '\u{00a0}',
];

// ----------------------------------------------------------------- parser IR

/// Active destination role of a braced RTF group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Dest {
	/// Normal document body text.
	#[default]
	Body,
	/// Inside `\fonttbl`.
	FontTbl,
	/// One font entry inside `\fonttbl`.
	FontEntry,
	/// Inside `\stylesheet`.
	Stylesheet,
	/// One style entry inside `\stylesheet`.
	StyleEntry,
	/// Inside `{\*\fldinst ...}` of a `\field`.
	FldInst,
	/// Inside `{\fldrslt ...}` of a `\field`.
	FldRslt,
	/// Inside `{\pntext ...}` or `{\listtext ...}`.
	ListText,
	/// Inside `{\pict ...}`.
	Pict,
}

/// Group-scoped formatting and parser state pushed/popped at `{` and `}`.
#[derive(Clone, Copy, Debug)]
struct State {
	/// Bold run (`\b`).
	bold:        bool,
	/// Italic run (`\i`).
	italic:      bool,
	/// Strikethrough run (`\strike` / `\striked`).
	strike:      bool,
	/// Hidden / vanished run (`\v`).
	hidden:      bool,
	/// Font size in half-points (`\fsN`, default 24 = 12pt).
	font_size:   u16,
	/// Whether `\fsN` was set explicitly in the active run scope.
	fs_explicit: bool,
	/// ANSI replacement count to skip after `\uN` (`\ucN`, default 1).
	uc:          u8,
	/// Skip all content in this group and its descendants.
	skip:        bool,
	/// `\*` was just read; the next control word decides whether to skip.
	ignorable:   bool,
	/// Active document/group code page.
	codepage:    CodePage,
	/// Active destination role.
	dest:        Dest,
	/// Active paragraph style id (`\sN`).
	style_id:    Option<i32>,
	/// Active font id (`\fN`).
	font_id:     Option<i32>,
}

impl Default for State {
	fn default() -> Self {
		Self {
			bold:        false,
			italic:      false,
			strike:      false,
			hidden:      false,
			font_size:   24,
			fs_explicit: false,
			uc:          1,
			skip:        false,
			ignorable:   false,
			codepage:    CodePage::default(),
			dest:        Dest::Body,
			style_id:    None,
			font_id:     None,
		}
	}
}

/// Character formatting carried by an inline run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Fmt {
	/// Bold.
	bold:   bool,
	/// Italic.
	italic: bool,
	/// Strikethrough.
	strike: bool,
}

/// One piece of a paragraph's inline content.
#[derive(Clone, Debug)]
enum Piece {
	/// A text run with its formatting and optional hyperlink index.
	Text {
		/// Raw unescaped text.
		text: String,
		/// Character formatting.
		fmt:  Fmt,
		/// Index into [`Inline::links`].
		link: Option<usize>,
	},
	/// A hard line break (`\line`).
	Break,
	/// An embedded picture stored in [`ImportedDoc::media`].
	Picture {
		/// Media key (e.g. `rtf/media/image1.png`).
		src: String,
		/// Alt text.
		alt: String,
	},
}

/// Accumulated inline content of one paragraph.
#[derive(Debug, Default)]
struct Inline {
	/// Pieces in document order.
	pieces: Vec<Piece>,
	/// Deduplicated link destinations referenced by [`Piece::Text::link`].
	links:  Vec<String>,
}

impl Inline {
	/// Appends `text` with `fmt` and optional `link`.
	fn text(&mut self, text: &str, fmt: Fmt, link: Option<&str>) {
		if text.is_empty() {
			return;
		}
		let link = link.map(|url| {
			self.links.iter().position(|l| l == url).unwrap_or_else(|| {
				self.links.push(url.to_owned());
				self.links.len() - 1
			})
		});
		if let Some(Piece::Text { text: last, fmt: f, link: l }) = self.pieces.last_mut()
			&& *f == fmt
			&& *l == link
		{
			last.push_str(text);
			return;
		}
		self
			.pieces
			.push(Piece::Text { text: text.to_owned(), fmt, link });
	}

	/// Whether there is no visible text or picture.
	fn is_blank(&self) -> bool {
		self.pieces.iter().all(|piece| match piece {
			Piece::Text { text, .. } => text.trim().is_empty(),
			Piece::Break => true,
			Piece::Picture { .. } => false,
		})
	}

	/// Whether the paragraph contains any line break or picture.
	fn has_break_or_picture(&self) -> bool {
		self
			.pieces
			.iter()
			.any(|p| matches!(p, Piece::Break | Piece::Picture { .. }))
	}

	/// Combined length of non-whitespace text across pieces (used for heading
	/// heuristics).
	fn text_len(&self) -> usize {
		self
			.pieces
			.iter()
			.map(|p| match p {
				Piece::Text { text, .. } => text.len(),
				Piece::Break | Piece::Picture { .. } => 0,
			})
			.sum()
	}

	/// Removes uniform bold from every text piece (used when rendering headings
	/// so `# Title` is emitted rather than `# **Title**`).
	fn strip_uniform_bold(&mut self) {
		let all_bold = self.pieces.iter().all(|p| match p {
			Piece::Text { text, fmt, .. } => text.trim().is_empty() || fmt.bold,
			Piece::Break | Piece::Picture { .. } => true,
		});
		if all_bold {
			for piece in &mut self.pieces {
				if let Piece::Text { fmt, .. } = piece {
					fmt.bold = false;
				}
			}
		}
	}
}

/// Kind of list item detected from `\pntext` / `\listtext`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
	/// Bulleted list item.
	Unordered,
	/// Numbered list item with its parsed starting/item number.
	Ordered(u32),
}

/// Paragraph-scoped properties and inline content being accumulated.
#[derive(Debug, Default)]
struct Paragraph {
	/// Inline pieces.
	inline:       Inline,
	/// Whether this paragraph is inside a table cell (`\intbl`).
	in_table:     bool,
	/// Active paragraph style id (`\sN`).
	style_id:     Option<i32>,
	/// Explicit `\outlinelevelN` on the paragraph (`0..=5`).
	outline:      Option<u8>,
	/// List marker parsed from `\pntext` / `\listtext`.
	list:         Option<ListKind>,
	/// List indentation depth (`\ilvlN`).
	list_level:   u8,
	/// Minimum font size (half-points) seen across non-whitespace text runs.
	min_fs:       Option<u16>,
	/// Whether any non-whitespace text run had an explicit `\fsN`.
	any_explicit: bool,
	/// Whether every non-whitespace text run was bold.
	all_bold:     bool,
	/// Whether any non-whitespace text has been recorded for font metrics.
	has_text:     bool,
}

impl Paragraph {
	/// Resets inline content and per-paragraph heading/list tracking while
	/// preserving `in_table` and `style_id` as instructed.
	fn clear_content(&mut self, style_id: Option<i32>, keep_table: bool) {
		self.inline = Inline::default();
		if !keep_table {
			self.in_table = false;
		}
		self.style_id = style_id;
		self.outline = None;
		self.list = None;
		self.list_level = 0;
		self.min_fs = None;
		self.any_explicit = false;
		self.all_bold = true;
		self.has_text = false;
	}

	/// Resets paragraph formatting (`\pard`).
	const fn reset_pard(&mut self) {
		self.in_table = false;
		self.style_id = None;
		self.outline = None;
		self.list = None;
		self.list_level = 0;
	}

	/// Records font-size and bold statistics for non-whitespace text runs.
	fn note_run(&mut self, text: &str, state: &State) {
		if text.trim().is_empty() {
			return;
		}
		if self.has_text {
			self.min_fs = Some(
				self
					.min_fs
					.map_or(state.font_size, |m| m.min(state.font_size)),
			);
			self.all_bold &= state.bold;
			self.any_explicit |= state.fs_explicit;
		} else {
			self.has_text = true;
			self.min_fs = Some(state.font_size);
			self.all_bold = state.bold;
			self.any_explicit = state.fs_explicit;
		}
	}
}

/// Active `\field` group tracking.
#[derive(Debug)]
struct FieldState {
	/// Brace depth where `{\field ...}` opened.
	depth:         usize,
	/// Parsed hyperlink URL from `{\*\fldinst ...}`.
	url:           Option<String>,
	/// Brace depth where `{\fldrslt ...}` opened, if active.
	fldrslt_depth: Option<usize>,
	/// Whether `\fldrslt` produced any non-blank text.
	had_result:    bool,
}

/// Image format inside `\pict`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PictKind {
	/// Not yet specified (will sniff magic bytes).
	Unknown,
	/// PNG (`\pngblip`).
	Png,
	/// JPEG (`\jpegblip`).
	Jpeg,
	/// Unsupported legacy format (`\wmetafile`, `\emfblip`, …).
	Unsupported,
}

/// Active `\pict` group accumulator.
#[derive(Debug)]
struct PictState {
	/// Brace depth where `{\pict ...}` opened.
	depth:  usize,
	/// Declared picture format.
	kind:   PictKind,
	/// High hex nibble waiting for its pair.
	hex_hi: Option<u8>,
	/// Decoded picture bytes.
	bytes:  Vec<u8>,
}

/// Active `\fonttbl` entry being collected.
#[derive(Debug, Default)]
struct FontEntry {
	/// Brace depth where this font group opened (or `0` for flat entries).
	depth:   usize,
	/// Font id (`\fN`).
	id:      Option<i32>,
	/// Explicit code page (`\cpgN`).
	cpg:     Option<i32>,
	/// Font charset (`\fcharsetN`).
	charset: Option<i32>,
}

/// Active `\stylesheet` entry being collected.
#[derive(Debug)]
struct StyleEntry {
	/// Brace depth where this style group opened.
	depth:   usize,
	/// Paragraph style id (`\sN`).
	id:      Option<i32>,
	/// Whether this is a paragraph style (as opposed to `\csN`/`\dsN`/`\tsN`).
	is_para: bool,
	/// Explicit `\outlinelevelN`.
	outline: Option<u8>,
	/// Style name text.
	name:    String,
}

impl StyleEntry {
	/// Starts a new stylesheet entry at brace `depth`.
	const fn new(depth: usize) -> Self {
		Self { depth, id: None, is_para: true, outline: None, name: String::new() }
	}
}

/// Kind of last block written to Markdown (controls blank lines between
/// blocks).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Last {
	/// Nothing written yet.
	#[default]
	None,
	/// Unordered list item.
	UnorderedItem,
	/// Ordered list item.
	OrderedItem,
	/// Paragraph, heading, quote or table.
	Block,
}

// -------------------------------------------------------------------- parser

/// Stateful RTF 1.x parser producing an [`ImportedDoc`].
struct Parser<'a> {
	/// Full input bytes.
	bytes:             &'a [u8],
	/// Current byte offset.
	pos:               usize,
	/// Group-state stack (top is the active state).
	stack:             Vec<State>,
	/// Remaining ANSI replacement chars to skip after `\uN`.
	skip_chars:        u8,
	/// High UTF-16 surrogate waiting for its low surrogate pair from `\uN`.
	high_surrogate:    Option<u16>,
	/// Pending encoded bytes (`\'hh` or raw >= 0x80) awaiting codepage decode.
	pending_bytes:     Vec<u8>,
	/// Scratch string for decoding `pending_bytes`.
	decode_buf:        String,
	/// Current paragraph being built.
	para:              Paragraph,
	/// Paragraphs already finished in the active table cell.
	cell_parts:        Vec<String>,
	/// Cells already finished in the active table row.
	table_row:         Vec<String>,
	/// Completed rows of the active table.
	table_rows:        Vec<Vec<String>>,
	/// Font id -> explicit code page from `\fonttbl`.
	font_codepages:    HashMap<i32, CodePage>,
	/// Active `\fonttbl` entry.
	font_entry:        Option<FontEntry>,
	/// Whether a `\stylesheet` destination was seen.
	seen_stylesheet:   bool,
	/// Stylesheet paragraph style id -> heading level `1..=6`.
	style_headings:    HashMap<i32, u8>,
	/// Stylesheet paragraph style ids representing block quotes.
	style_quotes:      HashSet<i32>,
	/// Active `\stylesheet` entry.
	style_entry:       Option<StyleEntry>,
	/// Active `\field` stack.
	fields:            Vec<FieldState>,
	/// Brace depth where `{\*\fldinst ...}` opened, if active.
	fldinst_depth:     Option<usize>,
	/// Collected field instruction text.
	fldinst_buf:       String,
	/// Brace depth where `{\pntext ...}` / `{\listtext ...}` opened, if active.
	listtext_depth:    Option<usize>,
	/// Collected list marker text.
	listtext_buf:      String,
	/// Active `\pict` accumulator.
	pict:              Option<PictState>,
	/// Embedded media extracted from `\pict` groups.
	media:             HashMap<String, Arc<[u8]>>,
	/// Total bytes stored in [`Self::media`].
	total_media_bytes: usize,
	/// Counter for synthetic media keys (`rtf/media/imageN.<ext>`).
	media_counter:     usize,
	/// Accumulated Markdown output.
	out:               String,
	/// Approximate total emitted bytes (guards against output bombs).
	emitted_bytes:     usize,
	/// Last Markdown block kind written.
	last:              Last,
}

impl<'a> Parser<'a> {
	/// Creates a parser positioned at the leading `{` of `bytes`.
	fn new(bytes: &'a [u8]) -> Self {
		let start = bytes
			.iter()
			.position(|b| !b.is_ascii_whitespace())
			.unwrap_or(bytes.len());
		Self {
			bytes,
			pos: start,
			stack: Vec::with_capacity(16),
			skip_chars: 0,
			high_surrogate: None,
			pending_bytes: Vec::new(),
			decode_buf: String::new(),
			para: Paragraph { all_bold: true, ..Paragraph::default() },
			cell_parts: Vec::new(),
			table_row: Vec::new(),
			table_rows: Vec::new(),
			font_codepages: HashMap::default(),
			font_entry: None,
			seen_stylesheet: false,
			style_headings: HashMap::default(),
			style_quotes: HashSet::default(),
			style_entry: None,
			fields: Vec::new(),
			fldinst_depth: None,
			fldinst_buf: String::new(),
			listtext_depth: None,
			listtext_buf: String::new(),
			pict: None,
			media: HashMap::default(),
			total_media_bytes: 0,
			media_counter: 0,
			out: String::new(),
			emitted_bytes: 0,
			last: Last::None,
		}
	}

	/// Active group state (falls back to default only before the root `{`).
	fn state(&self) -> State {
		self.stack.last().copied().unwrap_or_default()
	}

	/// Mutable reference to the active group state.
	fn state_mut(&mut self) -> Option<&mut State> {
		self.stack.last_mut()
	}

	/// Active code page, honoring any per-font override from `\fonttbl`.
	fn active_codepage(&self) -> CodePage {
		let state = self.state();
		state
			.font_id
			.and_then(|id| self.font_codepages.get(&id).copied())
			.unwrap_or(state.codepage)
	}

	/// Runs the parser to completion and returns the resulting [`ImportedDoc`].
	fn parse(mut self) -> Result<ImportedDoc, RtfError> {
		while let Some(&b) = self.bytes.get(self.pos) {
			match b {
				b'{' => {
					self.flush_pending_bytes()?;
					self.high_surrogate = None;
					self.skip_chars = 0;
					self.pos += 1;
					self.push_group()?;
				},
				b'}' => {
					self.flush_pending_bytes()?;
					self.high_surrogate = None;
					self.skip_chars = 0;
					self.pos += 1;
					if self.pop_group()? {
						break;
					}
				},
				b'\r' | b'\n' => {
					self.pos += 1;
				},
				b'\\' => {
					self.pos += 1;
					self.read_escape()?;
				},
				_ => {
					self.pos += 1;
					self.handle_byte(b)?;
				},
			}
		}

		self.flush_pending_bytes()?;
		self.finish()?;

		if !self.out.is_empty() {
			self.out.push('\n');
		}
		Ok(ImportedDoc {
			markdown:    self.out,
			media:       self.media,
			toc:         Vec::new(),
			attachments: Vec::new(),
		})
	}

	/// Pushes a new group onto [`Self::stack`].
	fn push_group(&mut self) -> Result<(), RtfError> {
		if self.stack.len() >= MAX_DEPTH {
			return Err(RtfError::NestingTooDeep);
		}
		let mut next = self.state();
		next.ignorable = false;
		let new_depth = self.stack.len() + 1;
		if !next.skip {
			match next.dest {
				Dest::FontTbl => {
					next.dest = Dest::FontEntry;
					self.font_entry = Some(FontEntry { depth: new_depth, ..FontEntry::default() });
				},
				Dest::Stylesheet => {
					next.dest = Dest::StyleEntry;
					self.style_entry = Some(StyleEntry::new(new_depth));
				},
				_ => {},
			}
		}
		self.stack.push(next);
		Ok(())
	}

	/// Pops the current group from [`Self::stack`]; returns `true` when the root
	/// group closes.
	fn pop_group(&mut self) -> Result<bool, RtfError> {
		if self.stack.is_empty() {
			return Ok(true);
		}
		self.stack.pop();
		let depth = self.stack.len();

		if let Some(entry) = &self.font_entry
			&& entry.depth > depth
			&& let Some(entry) = self.font_entry.take()
		{
			self.commit_font_entry(&entry);
		}

		if let Some(entry) = &self.style_entry
			&& entry.depth > depth
			&& let Some(entry) = self.style_entry.take()
		{
			self.commit_style_entry(&entry);
		}

		if let Some(d) = self.fldinst_depth
			&& d > depth
		{
			self.fldinst_depth = None;
			let url = hyperlink_field(&self.fldinst_buf);
			self.fldinst_buf.clear();
			if let Some(field) = self.fields.last_mut()
				&& url.is_some()
			{
				field.url = url;
			}
		}

		if let Some(d) = self.listtext_depth
			&& d > depth
		{
			self.listtext_depth = None;
			let kind = classify_list_marker(&self.listtext_buf);
			self.listtext_buf.clear();
			self.para.list = Some(kind);
		}

		if let Some(pict) = &self.pict
			&& pict.depth > depth
			&& let Some(pict) = self.pict.take()
		{
			self.commit_pict(pict);
		}

		while let Some(field) = self.fields.last_mut() {
			if let Some(rslt_depth) = field.fldrslt_depth
				&& rslt_depth > depth
			{
				field.fldrslt_depth = None;
			}
			if field.depth <= depth {
				break;
			}
			if let Some(closed) = self.fields.pop()
				&& !closed.had_result
				&& let Some(url) = closed.url
			{
				self.emit_body_text(&url, Some(&url))?;
			}
		}

		// Sync style_id on an untouched paragraph when leaving a scoped style
		// group.
		if self.para.inline.pieces.is_empty() && !self.para.has_text {
			self.para.style_id = self.state().style_id;
		}

		Ok(depth == 0)
	}

	/// Reads a backslash escape sequence (control word, hex escape or control
	/// symbol).
	fn read_escape(&mut self) -> Result<(), RtfError> {
		let Some(&b) = self.bytes.get(self.pos) else {
			return Ok(());
		};
		if b.is_ascii_alphabetic() {
			let word_start = self.pos;
			while self
				.bytes
				.get(self.pos)
				.is_some_and(u8::is_ascii_alphabetic)
			{
				self.pos += 1;
			}
			let word_end = self.pos;
			let param = self.read_param();
			// Single ASCII space after a control word is its delimiter.
			if self.bytes.get(self.pos) == Some(&b' ') {
				self.pos += 1;
			}
			let word = std::str::from_utf8(&self.bytes[word_start..word_end]).unwrap_or("");
			self.handle_control_word(word, param)?;
			return Ok(());
		}

		if b == b'\'' {
			self.pos += 1;
			self.read_hex_escape();
			return Ok(());
		}

		self.pos += 1;
		self.handle_control_symbol(b)
	}

	/// Parses an optional signed integer parameter after a control word.
	fn read_param(&mut self) -> Option<i32> {
		let start = self.pos;
		let neg = self.bytes.get(self.pos) == Some(&b'-');
		if neg {
			if !self.bytes.get(self.pos + 1).is_some_and(u8::is_ascii_digit) {
				return None;
			}
			self.pos += 1;
		} else if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
			return None;
		}
		let mut value: i64 = 0;
		while let Some(&d) = self.bytes.get(self.pos) {
			if !d.is_ascii_digit() {
				break;
			}
			value = value.saturating_mul(10).saturating_add(i64::from(d - b'0'));
			self.pos += 1;
		}
		if self.pos == start {
			return None;
		}
		if neg {
			value = value.saturating_neg();
		}
		Some(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
	}

	/// Reads a `\'hh` hexadecimal byte escape without panicking on malformed or
	/// truncated input.
	fn read_hex_escape(&mut self) {
		let mut digits = [0u8; 2];
		let mut count = 0usize;
		while count < 2 {
			let Some(&b) = self.bytes.get(self.pos) else {
				break;
			};
			if matches!(b, b'{' | b'}' | b'\\' | b'\r' | b'\n') {
				break;
			}
			digits[count] = b;
			count += 1;
			self.pos += 1;
		}
		let Some(byte) = (count == 2)
			.then(|| hex_val(digits[0]).zip(hex_val(digits[1])))
			.flatten()
			.map(|(hi, lo)| (hi << 4) | lo)
		else {
			return;
		};

		let state = self.state();
		if state.ignorable {
			if let Some(st) = self.state_mut() {
				st.ignorable = false;
				st.skip = true;
			}
			return;
		}
		if state.skip {
			return;
		}
		if self.skip_chars > 0 {
			self.skip_chars -= 1;
			return;
		}
		self.high_surrogate = None;
		self.pending_bytes.push(byte);
	}

	/// Handles a single-byte control symbol (`\\`, `\{`, `\}`, `\*`, `\~`,
	/// `\-`, `\_`, `\\\r`, `\\\n`, …).
	fn handle_control_symbol(&mut self, sym: u8) -> Result<(), RtfError> {
		let state = self.state();
		if state.skip {
			return Ok(());
		}
		if sym == b'*' {
			if let Some(st) = self.state_mut() {
				st.ignorable = true;
			}
			return Ok(());
		}
		if state.ignorable {
			if let Some(st) = self.state_mut() {
				st.ignorable = false;
				st.skip = true;
			}
			return Ok(());
		}

		match sym {
			b'\\' | b'{' | b'}' => {
				if self.skip_chars > 0 {
					self.skip_chars -= 1;
					return Ok(());
				}
				self.flush_pending_bytes()?;
				self.high_surrogate = None;
				self.emit_char(char::from(sym))?;
			},
			b'~' => {
				self.flush_pending_bytes()?;
				self.high_surrogate = None;
				self.emit_char('\u{00a0}')?;
			},
			b'_' => {
				self.flush_pending_bytes()?;
				self.high_surrogate = None;
				self.emit_char('-')?;
			},
			b'-' => {
				// Optional (discretionary) hyphen: omitted in Markdown output.
				self.flush_pending_bytes()?;
			},
			b'\r' => {
				if self.bytes.get(self.pos) == Some(&b'\n') {
					self.pos += 1;
				}
				self.flush_pending_bytes()?;
				self.high_surrogate = None;
				self.handle_par()?;
			},
			b'\n' => {
				self.flush_pending_bytes()?;
				self.high_surrogate = None;
				self.handle_par()?;
			},
			_ => {},
		}
		Ok(())
	}

	/// Handles one RTF control word and its optional numeric `param`.
	fn handle_control_word(&mut self, word: &str, param: Option<i32>) -> Result<(), RtfError> {
		// `\binN` skips N raw bytes even inside skipped groups so braces inside
		// binary payloads never confuse group nesting.
		if word == "bin" {
			self.flush_pending_bytes()?;
			self.handle_bin(param.unwrap_or(0));
			return Ok(());
		}

		let state = self.state();
		if state.skip {
			return Ok(());
		}

		// Resolve a pending `\*` ignorable-destination marker on the first
		// control word after `\*`.
		if state.ignorable {
			if let Some(st) = self.state_mut() {
				st.ignorable = false;
			}
			match word {
				"fldinst" if !self.fields.is_empty() => {
					self.flush_pending_bytes()?;
					if let Some(st) = self.state_mut() {
						st.dest = Dest::FldInst;
					}
					self.fldinst_depth = Some(self.stack.len());
					self.fldinst_buf.clear();
					return Ok(());
				},
				"shppict" => {
					// Keep modern Word picture container; legacy `\nonshppict` is
					// skipped.
					return Ok(());
				},
				_ => {
					if let Some(st) = self.state_mut() {
						st.skip = true;
					}
					return Ok(());
				},
			}
		}

		// Handle `\uN` before clearing `high_surrogate` so surrogate pairs
		// combine.
		if word == "u" {
			self.flush_pending_bytes()?;
			self.handle_unicode(param.unwrap_or(0))?;
			return Ok(());
		}

		self.flush_pending_bytes()?;
		self.high_surrogate = None;

		// Destination-specific handling for font table, stylesheet and pictures.
		match state.dest {
			Dest::FontTbl | Dest::FontEntry => {
				self.handle_fonttbl_word(word, param);
				return Ok(());
			},
			Dest::Stylesheet | Dest::StyleEntry => {
				self.handle_stylesheet_word(word, param);
				return Ok(());
			},
			Dest::Pict => {
				self.handle_pict_word(word);
				return Ok(());
			},
			Dest::FldInst | Dest::ListText => {
				self.handle_text_control_word(word)?;
				return Ok(());
			},
			Dest::Body | Dest::FldRslt => {},
		}

		match word {
			// Metadata / header destinations to skip.
			"colortbl" | "info" | "header" | "headerl" | "headerr" | "headerf" | "footer"
			| "footerl" | "footerr" | "footerf" | "listtable" | "listoverridetable" | "revtbl"
			| "rsidtbl" | "mmathPr" | "generator" | "themedata" | "colorschememapping"
			| "datastore" | "latentstyles" | "pgdsctbl" | "xmlnstbl" | "fldpriv" | "datafield"
			| "objdata" | "objclass" | "objalias" | "objsect" | "nonshppict" | "blipuid"
			| "picprop" | "sp" | "sn" | "sv" | "bkmkstart" | "bkmkend" | "xe" | "tc" | "rxe"
			| "atnid" | "atnauthor" | "annotation" | "footnote" | "pnseclvl" | "panose" | "fname"
			| "falt" | "aftncn" | "aftnsep" | "aftnsepc" | "ftncn" | "ftnsep" | "ftnsepc"
			| "pgbrdrhead" | "pgbrdrfoot" | "background" | "shpinst" | "nesttableprops"
			| "deleted" => {
				if let Some(st) = self.state_mut() {
					st.skip = true;
				}
			},
			// Structured header destinations we inspect without emitting body
			// text.
			"fonttbl" => {
				if let Some(st) = self.state_mut() {
					st.dest = Dest::FontTbl;
				}
			},
			"stylesheet" => {
				self.seen_stylesheet = true;
				if let Some(st) = self.state_mut() {
					st.dest = Dest::Stylesheet;
				}
			},
			// Embedded picture destination.
			"pict" => {
				if let Some(st) = self.state_mut() {
					st.dest = Dest::Pict;
				}
				self.pict = Some(PictState {
					depth:  self.stack.len(),
					kind:   PictKind::Unknown,
					hex_hi: None,
					bytes:  Vec::new(),
				});
			},
			// Fields and hyperlinks.
			"field" => {
				if self.fields.len() < MAX_FIELD_DEPTH {
					self.fields.push(FieldState {
						depth:         self.stack.len(),
						url:           None,
						fldrslt_depth: None,
						had_result:    false,
					});
				}
			},
			"fldinst" if !self.fields.is_empty() => {
				if let Some(st) = self.state_mut() {
					st.dest = Dest::FldInst;
				}
				self.fldinst_depth = Some(self.stack.len());
				self.fldinst_buf.clear();
			},
			"fldrslt" => {
				if let Some(st) = self.state_mut() {
					st.dest = Dest::FldRslt;
				}
				if let Some(field) = self.fields.last_mut() {
					field.fldrslt_depth = Some(self.stack.len());
				}
			},
			// List marker groups.
			"pntext" | "listtext" => {
				if let Some(st) = self.state_mut() {
					st.dest = Dest::ListText;
				}
				self.listtext_depth = Some(self.stack.len());
				self.listtext_buf.clear();
			},
			// Document / group code pages.
			"ansi" => {
				if let Some(st) = self.state_mut() {
					st.codepage = CodePage::Encoding(WINDOWS_1252);
				}
			},
			"mac" => {
				if let Some(st) = self.state_mut()
					&& let Some(cp) = codepage_from_id(10000)
				{
					st.codepage = cp;
				}
			},
			"pc" => {
				if let Some(st) = self.state_mut() {
					st.codepage = CodePage::Cp437;
				}
			},
			"pca" => {
				if let Some(st) = self.state_mut() {
					st.codepage = CodePage::Cp850;
				}
			},
			"ansicpg" => {
				if let Some(id) = param
					&& let Some(cp) = codepage_from_id(id)
					&& let Some(st) = self.state_mut()
				{
					st.codepage = cp;
				}
			},
			// Character formatting.
			"b" => {
				if let Some(st) = self.state_mut() {
					st.bold = param != Some(0);
				}
			},
			"i" => {
				if let Some(st) = self.state_mut() {
					st.italic = param != Some(0);
				}
			},
			"strike" | "striked" => {
				if let Some(st) = self.state_mut() {
					st.strike = param != Some(0);
				}
			},
			"v" => {
				if let Some(st) = self.state_mut() {
					st.hidden = param != Some(0);
				}
			},
			"plain" => {
				if let Some(st) = self.state_mut() {
					st.bold = false;
					st.italic = false;
					st.strike = false;
					st.hidden = false;
					st.font_size = 24;
					st.fs_explicit = false;
					st.font_id = None;
				}
			},
			"fs" => {
				if let Some(st) = self.state_mut() {
					st.font_size = param.unwrap_or(24).clamp(1, 2000) as u16;
					st.fs_explicit = true;
				}
			},
			"f" => {
				if let Some(st) = self.state_mut() {
					st.font_id = param;
				}
			},
			"uc" => {
				if let Some(st) = self.state_mut() {
					st.uc = param.unwrap_or(1).clamp(0, 16) as u8;
				}
			},
			// Paragraph formatting & structure.
			"pard" => {
				if let Some(st) = self.state_mut() {
					st.style_id = None;
				}
				self.para.reset_pard();
			},
			"s" => {
				if let Some(st) = self.state_mut() {
					st.style_id = param;
				}
				self.para.style_id = param;
			},
			"outlinelevel" => {
				if let Some(level) = param
					&& (0..=5).contains(&level)
				{
					self.para.outline = Some(level as u8);
				}
			},
			"ilvl" => {
				if let Some(level) = param {
					self.para.list_level = level.clamp(0, 8) as u8;
				}
			},
			// Paragraph & line breaks.
			"par" | "page" | "sect" => self.handle_par()?,
			"line" => {
				self.para.inline.pieces.push(Piece::Break);
			},
			// Tables.
			"trowd" => {
				if !self.para.in_table && !self.para.inline.is_blank() {
					self.flush_paragraph()?;
				}
			},
			"intbl" => {
				self.para.in_table = true;
			},
			"cell" | "nestcell" => self.handle_cell(),
			"row" | "nestrow" => self.handle_row(),
			// Text-emitting control words.
			_ => self.handle_text_control_word(word)?,
		}
		Ok(())
	}

	/// Handles control words that emit text characters (shared by body,
	/// `\fldinst` and `\listtext`).
	fn handle_text_control_word(&mut self, word: &str) -> Result<(), RtfError> {
		let ch = match word {
			"tab" => ' ',
			"emdash" => '\u{2014}',
			"endash" => '\u{2013}',
			"emspace" => '\u{2003}',
			"enspace" => '\u{2002}',
			"qmspace" => '\u{2005}',
			"lquote" => '\u{2018}',
			"rquote" => '\u{2019}',
			"ldblquote" => '\u{201c}',
			"rdblquote" => '\u{201d}',
			"bullet" => '\u{2022}',
			_ => return Ok(()),
		};
		self.emit_char(ch)
	}

	/// Handles `\binN` raw binary payloads.
	fn handle_bin(&mut self, count: i32) {
		let available = self.bytes.len().saturating_sub(self.pos);
		let n = usize::try_from(count.max(0)).unwrap_or(0).min(available);
		let slice = &self.bytes[self.pos..self.pos + n];
		self.pos += n;
		let in_pict = self.state().dest == Dest::Pict && !self.state().skip;
		let depth = self.stack.len();
		if in_pict
			&& let Some(pict) = &mut self.pict
			&& pict.depth == depth
		{
			let room = MAX_PICT_BYTES.saturating_sub(pict.bytes.len());
			pict
				.bytes
				.extend_from_slice(&slice[..slice.len().min(room)]);
		}
	}

	/// Handles a `\uN` signed 16-bit Unicode escape (including UTF-16 surrogate
	/// pairs) and arms [`Self::skip_chars`] from `\ucN`.
	fn handle_unicode(&mut self, raw: i32) -> Result<(), RtfError> {
		let state = self.state();
		self.skip_chars = state.uc;
		let code = if raw < 0 {
			let shifted = i64::from(raw) + 65_536;
			u32::try_from(shifted).ok()
		} else {
			u32::try_from(raw).ok()
		};
		let Some(code) = code else {
			self.high_surrogate = None;
			return Ok(());
		};

		if (0xd800..=0xdbff).contains(&code) {
			self.high_surrogate = Some(code as u16);
			return Ok(());
		}
		if (0xdc00..=0xdfff).contains(&code) {
			if let Some(hi) = self.high_surrogate.take() {
				let scalar = 0x10000 + ((u32::from(hi) - 0xd800) << 10) + (code - 0xdc00);
				if let Some(ch) = char::from_u32(scalar) {
					self.emit_char(ch)?;
				}
			} else {
				self.emit_char('\u{fffd}')?;
			}
			return Ok(());
		}

		self.high_surrogate = None;
		if let Some(ch) = char::from_u32(code)
			&& ch != '\0'
		{
			self.emit_char(ch)?;
		}
		Ok(())
	}

	/// Handles a control word inside `\fonttbl`.
	fn handle_fonttbl_word(&mut self, word: &str, param: Option<i32>) {
		let entry = self.font_entry.get_or_insert_default();
		match word {
			"f" => entry.id = param,
			"cpg" => entry.cpg = param,
			"fcharset" => entry.charset = param,
			_ => {},
		}
	}

	/// Stores a parsed `\fonttbl` entry's code page override, if any.
	fn commit_font_entry(&mut self, entry: &FontEntry) {
		if self.font_codepages.len() >= MAX_FONTS {
			return;
		}
		let Some(id) = entry.id else {
			return;
		};
		let cp = entry
			.cpg
			.and_then(codepage_from_id)
			.or_else(|| entry.charset.and_then(codepage_from_charset));
		if let Some(cp) = cp {
			self.font_codepages.insert(id, cp);
		}
	}

	/// Handles a control word inside `\stylesheet`.
	fn handle_stylesheet_word(&mut self, word: &str, param: Option<i32>) {
		let Some(entry) = self.style_entry.as_mut() else {
			return;
		};
		match word {
			"s" => entry.id = param,
			"cs" | "ds" | "ts" => entry.is_para = false,
			"outlinelevel" => {
				if let Some(level) = param
					&& (0..=5).contains(&level)
				{
					entry.outline = Some(level as u8);
				}
			},
			_ => {},
		}
	}

	/// Commits a parsed `\stylesheet` entry into heading/quote lookup tables.
	fn commit_style_entry(&mut self, entry: &StyleEntry) {
		if !entry.is_para {
			return;
		}
		let id = entry.id.unwrap_or(0);
		let heading = entry
			.outline
			.map(|o| (o + 1).min(6))
			.or_else(|| heading_from_style_name(&entry.name));
		if let Some(level) = heading
			&& self.style_headings.len() < MAX_STYLES
		{
			self.style_headings.insert(id, level);
		}
		if is_quote_style_name(&entry.name) && self.style_quotes.len() < MAX_STYLES {
			self.style_quotes.insert(id);
		}
	}

	/// Handles a control word inside `\pict`.
	fn handle_pict_word(&mut self, word: &str) {
		let Some(pict) = self.pict.as_mut() else {
			return;
		};
		if pict.depth != self.stack.len() {
			return;
		}
		match word {
			"pngblip" => pict.kind = PictKind::Png,
			"jpegblip" => pict.kind = PictKind::Jpeg,
			"emfblip" | "wmetafile" | "macpict" | "pmmetafile" | "dibitmap" | "wbitmap" => {
				pict.kind = PictKind::Unsupported;
			},
			_ => {},
		}
	}

	/// Commits a completed `\pict` group into [`Self::media`] and the current
	/// paragraph's inline pieces.
	fn commit_pict(&mut self, pict: PictState) {
		if pict.bytes.is_empty() || pict.kind == PictKind::Unsupported {
			return;
		}
		let ext = match pict.kind {
			PictKind::Png => FileType::Png.extension(),
			PictKind::Jpeg => FileType::Jpeg.extension(),
			PictKind::Unknown => FileType::from_signature(&pict.bytes)
				.filter(|kind| matches!(kind, FileType::Png | FileType::Jpeg))
				.and_then(FileType::extension),
			PictKind::Unsupported => None,
		};
		let Some(ext) = ext else {
			return;
		};
		if self.total_media_bytes.saturating_add(pict.bytes.len()) > MAX_TOTAL_MEDIA {
			return;
		}
		self.total_media_bytes += pict.bytes.len();
		self.media_counter += 1;
		let src = format!("rtf/media/image{}.{ext}", self.media_counter);
		self.media.insert(src.clone(), Arc::from(pict.bytes));
		self
			.para
			.inline
			.pieces
			.push(Piece::Picture { src, alt: String::new() });
	}

	/// Handles a plain (non-structural, non-escape) input byte `b`.
	fn handle_byte(&mut self, b: u8) -> Result<(), RtfError> {
		let state = self.state();
		if state.skip {
			return Ok(());
		}
		if state.ignorable {
			if let Some(st) = self.state_mut() {
				st.ignorable = false;
				st.skip = true;
			}
			return Ok(());
		}

		// Picture hex stream.
		if state.dest == Dest::Pict {
			if let Some(pict) = self.pict.as_mut()
				&& pict.depth == self.stack.len()
				&& let Some(nibble) = hex_val(b)
			{
				match pict.hex_hi.take() {
					None => pict.hex_hi = Some(nibble),
					Some(hi) => {
						if pict.bytes.len() < MAX_PICT_BYTES {
							pict.bytes.push((hi << 4) | nibble);
						}
					},
				}
			}
			return Ok(());
		}

		// Flat `\fonttbl` entries separated by `;`.
		if state.dest == Dest::FontTbl {
			if b == b';'
				&& let Some(entry) = self.font_entry.take()
			{
				self.commit_font_entry(&entry);
			}
			return Ok(());
		}
		if state.dest == Dest::FontEntry || state.dest == Dest::Stylesheet {
			return Ok(());
		}

		if self.skip_chars > 0 {
			self.skip_chars -= 1;
			return Ok(());
		}

		self.high_surrogate = None;
		if b < 0x80 {
			self.flush_pending_bytes()?;
			if b != 0 {
				self.emit_char(char::from(b))?;
			}
		} else {
			self.pending_bytes.push(b);
		}
		Ok(())
	}

	/// Decodes any buffered codepage bytes and emits them into the active
	/// destination.
	fn flush_pending_bytes(&mut self) -> Result<(), RtfError> {
		if self.pending_bytes.is_empty() {
			return Ok(());
		}
		let cp = self.active_codepage();
		self.decode_buf.clear();
		cp.decode(&self.pending_bytes, &mut self.decode_buf);
		self.pending_bytes.clear();
		let text = std::mem::take(&mut self.decode_buf);
		let res = self.emit_str(&text);
		self.decode_buf = text;
		self.decode_buf.clear();
		res
	}

	/// Emits one Unicode scalar value into the active destination.
	fn emit_char(&mut self, ch: char) -> Result<(), RtfError> {
		let mut buf = [0u8; 4];
		let s = ch.encode_utf8(&mut buf);
		self.emit_str(s)
	}

	/// Emits decoded text `s` into the active destination.
	fn emit_str(&mut self, s: &str) -> Result<(), RtfError> {
		if s.is_empty() {
			return Ok(());
		}
		let state = self.state();
		if state.skip {
			return Ok(());
		}
		match state.dest {
			Dest::Body | Dest::FldRslt => {
				if state.hidden {
					return Ok(());
				}
				let link = self.active_link().map(str::to_owned);
				self.emit_body_text(s, link.as_deref())?;
			},
			Dest::FldInst => {
				if self.fldinst_buf.len() < MAX_FLDINST_BYTES {
					let room = MAX_FLDINST_BYTES - self.fldinst_buf.len();
					self.fldinst_buf.push_str(truncate_utf8(s, room));
				}
			},
			Dest::ListText => {
				if self.listtext_buf.len() < MAX_LISTTEXT_BYTES {
					let room = MAX_LISTTEXT_BYTES - self.listtext_buf.len();
					self.listtext_buf.push_str(truncate_utf8(s, room));
				}
			},
			Dest::StyleEntry => {
				if let Some(entry) = self.style_entry.as_mut()
					&& entry.name.len() < MAX_STYLE_NAME_BYTES
				{
					let room = MAX_STYLE_NAME_BYTES - entry.name.len();
					entry.name.push_str(truncate_utf8(s, room));
				}
			},
			Dest::FontTbl | Dest::FontEntry | Dest::Stylesheet | Dest::Pict => {},
		}
		Ok(())
	}

	/// Appends `text` to the active paragraph's inline runs and enforces
	/// [`MAX_OUTPUT`].
	fn emit_body_text(&mut self, text: &str, link: Option<&str>) -> Result<(), RtfError> {
		self.emitted_bytes = self.emitted_bytes.saturating_add(text.len());
		if self.emitted_bytes > MAX_OUTPUT {
			return Err(RtfError::OutputTooLarge);
		}
		let state = self.state();
		let cleaned = clean(text);
		self.para.note_run(&cleaned, &state);
		let fmt = Fmt { bold: state.bold, italic: state.italic, strike: state.strike };
		self.para.inline.text(&cleaned, fmt, link);
		if let Some(field) = self.fields.last_mut()
			&& field.fldrslt_depth.is_some()
			&& !cleaned.trim().is_empty()
		{
			field.had_result = true;
		}
		Ok(())
	}

	/// URL of the innermost active `\fldrslt` hyperlink field, if any.
	fn active_link(&self) -> Option<&str> {
		self
			.fields
			.iter()
			.rev()
			.find_map(|f| f.fldrslt_depth.and(f.url.as_deref()))
	}

	/// Handles `\par` (ends a paragraph in the body, or separates paragraphs
	/// inside a table cell).
	fn handle_par(&mut self) -> Result<(), RtfError> {
		if self.para.in_table {
			self.push_para_to_cell();
			let style_id = self.state().style_id;
			self.para.clear_content(style_id, true);
			return Ok(());
		}
		self.flush_table()?;
		self.flush_paragraph()
	}

	/// Handles `\cell` (closes the active table cell).
	fn handle_cell(&mut self) {
		self.push_para_to_cell();
		let cell_text = self.cell_parts.join(" ");
		self.cell_parts.clear();
		if self.table_row.len() < MAX_CELLS_PER_ROW {
			self.table_row.push(cell_text);
		}
		let style_id = self.state().style_id;
		self.para.clear_content(style_id, true);
	}

	/// Handles `\row` (closes the active table row).
	fn handle_row(&mut self) {
		if !self.para.inline.is_blank() || !self.cell_parts.is_empty() {
			self.push_para_to_cell();
			let cell_text = self.cell_parts.join(" ");
			self.cell_parts.clear();
			if self.table_row.len() < MAX_CELLS_PER_ROW {
				self.table_row.push(cell_text);
			}
		}
		if !self.table_row.is_empty() {
			self.table_rows.push(std::mem::take(&mut self.table_row));
		}
		let style_id = self.state().style_id;
		self.para.clear_content(style_id, false);
	}

	/// Renders the current paragraph as inline cell text into
	/// [`Self::cell_parts`].
	fn push_para_to_cell(&mut self) {
		if self.para.inline.is_blank() {
			return;
		}
		let mut rendered = String::new();
		render(&mut rendered, &self.para.inline, " ", false);
		if !rendered.is_empty() {
			self.cell_parts.push(rendered);
		}
	}

	/// Writes the active paragraph to Markdown and resets [`Self::para`].
	fn flush_paragraph(&mut self) -> Result<(), RtfError> {
		let style_id = self.state().style_id;
		if self.para.inline.is_blank() {
			self.para.clear_content(style_id, false);
			return Ok(());
		}

		let heading = self.resolve_heading();
		let quote = heading.is_none()
			&& self.para.list.is_none()
			&& self
				.para
				.style_id
				.is_some_and(|id| self.style_quotes.contains(&id));

		if let (None, Some(list_kind)) = (heading, self.para.list) {
			let indent = "  ".repeat(usize::from(self.para.list_level.min(6)));
			let (marker, next_last) = match list_kind {
				ListKind::Unordered => (String::from("-"), Last::UnorderedItem),
				ListKind::Ordered(n) => (format!("{n}."), Last::OrderedItem),
			};
			let cont = " ".repeat(indent.len() + marker.len() + 1);
			self.start_block(next_last);
			let _ = write!(self.out, "{indent}{marker} ");
			render(&mut self.out, &self.para.inline, &format!("\\\n{cont}"), true);
		} else {
			self.start_block(Last::Block);
			if let Some(level) = heading {
				self.para.inline.strip_uniform_bold();
				let hashes = "#".repeat(usize::from(level.clamp(1, 6)));
				let _ = write!(self.out, "{hashes} ");
				render(&mut self.out, &self.para.inline, " ", true);
			} else if quote {
				self.out.push_str("> ");
				render(&mut self.out, &self.para.inline, "\\\n> ", true);
			} else {
				render(&mut self.out, &self.para.inline, "\\\n", true);
			}
		}

		self.para.clear_content(style_id, false);
		if self.out.len() > MAX_OUTPUT {
			return Err(RtfError::OutputTooLarge);
		}
		Ok(())
	}

	/// Determines whether the current paragraph is a heading (`1..=6`), from
	/// explicit `\outlinelevelN`, `\stylesheet` style mapping, or standalone
	/// large font size (`\fsN`).
	fn resolve_heading(&self) -> Option<u8> {
		if let Some(level) = self.para.outline {
			return Some((level + 1).min(6));
		}
		if let Some(id) = self.para.style_id {
			if let Some(&level) = self.style_headings.get(&id) {
				return Some(level);
			}
			if !self.seen_stylesheet && (1..=6).contains(&id) {
				return Some(id as u8);
			}
		}
		// Size-based heading inference applies only to standalone, non-list,
		// single-line short paragraphs.
		if self.para.list.is_some()
			|| !self.para.has_text
			|| self.para.inline.has_break_or_picture()
			|| self.para.inline.text_len() > 200
		{
			return None;
		}
		let min_fs = self.para.min_fs?;
		if min_fs >= 36 {
			Some(1)
		} else if min_fs >= 28 {
			Some(2)
		} else if min_fs >= 24 && self.para.all_bold && self.para.any_explicit {
			Some(3)
		} else {
			None
		}
	}

	/// Flushes any accumulated table rows as a Markdown table.
	fn flush_table(&mut self) -> Result<(), RtfError> {
		if !self.cell_parts.is_empty() {
			let cell_text = self.cell_parts.join(" ");
			self.cell_parts.clear();
			if self.table_row.len() < MAX_CELLS_PER_ROW {
				self.table_row.push(cell_text);
			}
		}
		if !self.table_row.is_empty() {
			self.table_rows.push(std::mem::take(&mut self.table_row));
		}
		if self.table_rows.is_empty() {
			return Ok(());
		}
		let rows = std::mem::take(&mut self.table_rows);
		let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
		if columns == 0 {
			return Ok(());
		}
		self.start_block(Last::Block);
		for (i, row) in rows.iter().enumerate() {
			if i > 0 {
				self.out.push('\n');
			}
			self.out.push('|');
			for col in 0..columns {
				let text = row.get(col).map_or("", String::as_str);
				let _ = write!(self.out, " {text} |");
			}
			if i == 0 {
				self.out.push_str("\n|");
				for _ in 0..columns {
					self.out.push_str(" --- |");
				}
			}
		}
		if self.out.len() > MAX_OUTPUT {
			return Err(RtfError::OutputTooLarge);
		}
		Ok(())
	}

	/// Flushes any remaining table or paragraph content at EOF.
	fn finish(&mut self) -> Result<(), RtfError> {
		if self.para.in_table {
			self.push_para_to_cell();
			self.para.clear_content(None, false);
		}
		self.flush_table()?;
		self.flush_paragraph()
	}

	/// Writes the separator between the previous block and `now`.
	fn start_block(&mut self, now: Last) {
		match (self.last, now) {
			(Last::None, _) => {},
			(Last::UnorderedItem, Last::UnorderedItem) | (Last::OrderedItem, Last::OrderedItem) => {
				self.out.push('\n');
			},
			_ => self.out.push_str("\n\n"),
		}
		self.last = now;
	}
}

// ------------------------------------------------------------------- helpers

/// Decodes a single ASCII hex digit into `0..=15`.
const fn hex_val(b: u8) -> Option<u8> {
	match b {
		b'0'..=b'9' => Some(b - b'0'),
		b'a'..=b'f' => Some(b - b'a' + 10),
		b'A'..=b'F' => Some(b - b'A' + 10),
		_ => None,
	}
}

/// Truncates `s` to at most `max_bytes` on a UTF-8 character boundary.
fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
	if s.len() <= max_bytes {
		return s;
	}
	let mut end = max_bytes;
	while end > 0 && !s.is_char_boundary(end) {
		end -= 1;
	}
	&s[..end]
}

/// Classifies captured `\pntext` / `\listtext` marker text into an ordered or
/// unordered list item.
fn classify_list_marker(raw: &str) -> ListKind {
	let trimmed = raw.trim();
	let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
	if digits > 0 {
		let rest = &trimmed[digits..];
		if rest.starts_with(['.', ')']) {
			let num = trimmed[..digits].parse::<u32>().unwrap_or(1).max(1);
			return ListKind::Ordered(num);
		}
	}
	ListKind::Unordered
}

/// Extracts a heading level (`1..=6`) from a `\stylesheet` style name.
fn heading_from_style_name(raw: &str) -> Option<u8> {
	let name = raw.trim().trim_end_matches(';').trim().to_ascii_lowercase();
	if name == "title" {
		return Some(1);
	}
	if name == "subtitle" {
		return Some(2);
	}
	if let Some(rest) = name.strip_prefix("heading") {
		let digits = rest.trim_start_matches([' ', '-', '_']);
		if let Ok(level) = digits.parse::<u8>()
			&& (1..=6).contains(&level)
		{
			return Some(level);
		}
	}
	if let Some(rest) = name.strip_prefix('h')
		&& rest.len() == 1
		&& let Ok(level) = rest.parse::<u8>()
		&& (1..=6).contains(&level)
	{
		return Some(level);
	}
	None
}

/// Whether a `\stylesheet` style name represents a block quote.
fn is_quote_style_name(raw: &str) -> bool {
	let name = raw.trim().trim_end_matches(';').trim().to_ascii_lowercase();
	matches!(name.as_str(), "quote" | "intense quote" | "blockquote" | "block text")
}

/// Parses the target URL from an RTF `HYPERLINK` field instruction (internal
/// `\l` bookmark links return `None`).
fn hyperlink_field(instruction: &str) -> Option<String> {
	let trimmed = instruction.trim();
	if !trimmed.get(..9)?.eq_ignore_ascii_case("HYPERLINK") {
		return None;
	}
	let rest = trimmed[9..].trim_start();
	if rest.is_empty() || rest.starts_with("\\l") {
		return None;
	}
	let url = if let Some(quoted) = rest.strip_prefix('"') {
		quoted.split('"').next()?
	} else {
		rest.split_whitespace().next()?
	};
	(!url.is_empty()).then(|| url.to_owned())
}

/// Replaces control characters with spaces.
fn clean(text: &str) -> String {
	text
		.chars()
		.map(|ch| if ch.is_control() { ' ' } else { ch })
		.collect()
}

// ------------------------------------------------------------------ markdown

/// Strikethrough, bold and italic Markdown delimiters in opening order.
const MARKS: [&str; 3] = ["~~", "**", "*"];

/// Tracks open emphasis delimiters so marks hug text cleanly per `CommonMark`.
#[derive(Debug)]
struct Marks {
	/// Currently open delimiters, outermost first.
	open:       Vec<&'static str>,
	/// Pending trailing whitespace to emit outside closing delimiters.
	pending:    bool,
	/// Whether nothing has been written on the current line yet.
	line_start: bool,
}

impl Marks {
	/// Writes `text` under `fmt`, adjusting open delimiters only where
	/// formatting changes.
	fn text(&mut self, out: &mut String, text: &str, fmt: Fmt) {
		let inner = text.trim();
		if inner.is_empty() {
			self.pending |= !text.is_empty();
			return;
		}
		let needed: Vec<&'static str> = [fmt.strike, fmt.bold, fmt.italic]
			.into_iter()
			.zip(MARKS)
			.filter_map(|(on, mark)| on.then_some(mark))
			.collect();
		let keep = self
			.open
			.iter()
			.take_while(|mark| needed.contains(mark))
			.count();
		while self.open.len() > keep {
			out.push_str(self.open.pop().unwrap_or_default());
		}
		if (self.pending || text.starts_with(char::is_whitespace)) && !self.line_start {
			out.push(' ');
		}
		self.pending = false;
		for mark in needed {
			if !self.open.contains(&mark) {
				out.push_str(mark);
				self.open.push(mark);
			}
		}
		let mut start = self.line_start && self.open.is_empty();
		escape(out, inner, &mut start);
		self.line_start = false;
		self.pending = text.ends_with(char::is_whitespace);
	}

	/// Closes all open emphasis delimiters.
	fn close(&mut self, out: &mut String) {
		while let Some(mark) = self.open.pop() {
			out.push_str(mark);
		}
	}

	/// Emits any pending inter-run whitespace unless at the start of a line.
	fn flush(&mut self, out: &mut String) {
		if self.pending && !self.line_start {
			out.push(' ');
		}
		self.pending = false;
	}
}

/// Renders `inline` pieces to Markdown in `out`.
fn render(out: &mut String, inline: &Inline, brk: &str, block: bool) {
	let mut marks = Marks { open: Vec::new(), pending: false, line_start: block };
	let mut link: Option<usize> = None;
	for piece in trim(&inline.pieces) {
		let next = match &piece {
			Piece::Text { link, .. } => *link,
			Piece::Break | Piece::Picture { .. } => None,
		};
		if next != link {
			marks.close(out);
			if let Some(index) = link {
				let _ = write!(out, "]({})", destination(&inline.links[index]));
			}
			marks.flush(out);
			if next.is_some() {
				out.push('[');
				marks.line_start = false;
			}
			link = next;
		}
		match piece {
			Piece::Text { text, fmt, .. } => marks.text(out, &text, fmt),
			Piece::Break => {
				marks.close(out);
				out.push_str(brk);
				marks.pending = false;
				marks.line_start = true;
			},
			Piece::Picture { src, alt } => {
				marks.close(out);
				marks.flush(out);
				out.push_str("![");
				escape(out, &alt, &mut false);
				let _ = write!(out, "](<{src}>)");
				marks.line_start = false;
			},
		}
	}
	marks.close(out);
	if let Some(index) = link {
		let _ = write!(out, "]({})", destination(&inline.links[index]));
	}
}

/// Strips leading/trailing line breaks and whitespace from `pieces`.
fn trim(pieces: &[Piece]) -> Vec<Piece> {
	let mut pieces = pieces.to_vec();
	let blank = |piece: &Piece| match piece {
		Piece::Break => true,
		Piece::Text { text, .. } => text.trim().is_empty(),
		Piece::Picture { .. } => false,
	};
	while pieces.last().is_some_and(blank) {
		pieces.pop();
	}
	let lead = pieces.iter().take_while(|piece| blank(piece)).count();
	pieces.drain(..lead);
	if let Some(Piece::Text { text, .. }) = pieces.first_mut() {
		*text = text.trim_start().to_owned();
	}
	if let Some(Piece::Text { text, .. }) = pieces.last_mut() {
		*text = text.trim_end().to_owned();
	}
	pieces
}

/// Escapes literal Markdown syntax characters; when `*line_start` is true, also
/// escapes block-opening markers (`#`, `-`, `+`, `=`, ordered-list `.` / `)`).
fn escape(out: &mut String, text: &str, line_start: &mut bool) {
	let mut number_end = None;
	for (at, ch) in text.char_indices() {
		if std::mem::take(line_start) {
			match ch {
				'#' | '-' | '+' | '=' => out.push('\\'),
				'0'..='9' => {
					let digits = text[at..]
						.find(|c: char| !c.is_ascii_digit())
						.map_or(text.len(), |n| at + n);
					if matches!(text[digits..].chars().next(), Some('.' | ')')) {
						number_end = Some(digits);
					}
				},
				_ => {},
			}
		}
		if number_end == Some(at)
			|| matches!(
				ch,
				'\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' | '~' | '$' | '&' | '!'
			) {
			out.push('\\');
		}
		out.push(ch);
	}
}

/// Percent-encodes characters that cannot appear verbatim in a Markdown link
/// destination.
fn destination(url: &str) -> String {
	let mut out = String::with_capacity(url.len());
	for ch in url.chars() {
		match ch {
			' ' => out.push_str("%20"),
			'<' => out.push_str("%3C"),
			'>' => out.push_str("%3E"),
			'(' => out.push_str("%28"),
			')' => out.push_str("%29"),
			ch if ch.is_control() => {},
			ch => out.push(ch),
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use aiden_code::Kind;

	use super::*;

	#[test]
	fn paragraphs_line_breaks_and_special_chars() {
		let rtf = concat!(
			r"{\rtf1\ansi First paragraph.\par ",
			r"Second line\line third line.\par ",
			r"Quotes: \lquote single\rquote , \ldblquote double\rdblquote , ",
			r"dashes \endash  and \emdash , bullet \bullet , ",
			r"nbsp a\~b, hyph c\_d, opt e\-f, tab\tab col.\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"First paragraph.\n\nSecond line\\\nthird line.\n\nQuotes: \u{2018}single\u{2019}, \
			 \u{201c}double\u{201d}, dashes \u{2013} and \u{2014}, bullet \u{2022}, nbsp a\u{00a0}b, \
			 hyph c-d, opt ef, tab col.\n"
		);
	}

	#[test]
	fn inline_formatting_bold_italic_strike_and_plain() {
		let rtf = concat!(
			r"{\rtf1\ansi ",
			r"Normal \b bold\b0  and \i italic\i0  and \strike struck\strike0 .\par ",
			r"{\b nested {\i both}} and \b\i\strike all\plain  reset {\v hidden}visible.\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"Normal **bold** and *italic* and ~~struck~~.\n\n**nested *both*** and ~~***all***~~ \
			 reset visible.\n"
		);
	}

	#[test]
	fn headings_by_font_size_and_stylesheet() {
		let by_size = concat!(
			r"{\rtf1\ansi ",
			r"{\fs36\b Main Title}\par ",
			r"{\fs28 Section Heading}\par ",
			r"{\fs24\b Subsection}\par ",
			r"\fs20 Regular body text.\par}"
		);
		let doc = parse(by_size.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"# Main Title\n\n## Section Heading\n\n### Subsection\n\nRegular body text.\n"
		);

		let by_style = concat!(
			r"{\rtf1\ansi ",
			r"{\stylesheet{\s0 Normal;}{\s1 Heading 1;}{\s2 Heading 2;}{\s9 Quote;}}",
			r"\pard\s1 Chapter One\par ",
			r"\pard\s2 Overview\par ",
			r"\pard\s9 A wise remark.\par ",
			r"\pard\s0 Plain paragraph.\par}"
		);
		let doc = parse(by_style.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"# Chapter One\n\n## Overview\n\n> A wise remark.\n\nPlain paragraph.\n"
		);
	}

	#[test]
	fn bulleted_and_numbered_lists() {
		let rtf = concat!(
			r"{\rtf1\ansi ",
			r"{\pntext\pard\plain \bullet\tab}{\*\pn\pnlvlblt}Alpha\par ",
			r"{\pntext\pard\plain \'b7\tab}{\*\pn\pnlvlblt}\ilvl1 Nested\par ",
			r"{\listtext\pard\plain 1.\tab}First step\par ",
			r"{\listtext\pard\plain 2.\tab}Second step\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(doc.markdown, "- Alpha\n  - Nested\n\n1. First step\n2. Second step\n");
	}

	#[test]
	fn hyperlinks_inside_fields() {
		let rtf = concat!(
			r"{\rtf1\ansi Visit ",
			r#"{\field{\*\fldinst HYPERLINK "https://example.com/a b"}{\fldrslt{\b Example Site}}}"#,
			r" today.\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(doc.markdown, "Visit [**Example Site**](https://example.com/a%20b) today.\n");
	}

	#[test]
	fn tables_with_cells_and_rows() {
		let rtf = concat!(
			r"{\rtf1\ansi ",
			r"\trowd\cellx2000\cellx4000",
			r"\pard\intbl Name\cell Score\cell\row",
			r"\trowd\cellx2000\cellx4000",
			r"\pard\intbl Alice\cell 10 | 10\cell\row",
			r"\trowd\cellx2000\cellx4000",
			r"\pard\intbl Bob\par Jr.\cell 9\cell\row",
			r"\pard After table.\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"| Name | Score |\n| --- | --- |\n| Alice | 10 \\| 10 |\n| Bob Jr. | 9 |\n\nAfter \
			 table.\n"
		);
	}

	#[test]
	fn unicode_escapes_and_code_pages() {
		// Windows-1252 default + \uN with \uc1, \uc2, negative \u, surrogate
		// pair.
		let rtf = concat!(
			r"{\rtf1\ansi\ansicpg1252 ",
			r"Caf\'e9 \'80 ",
			r"\uc1\u8212\'97 ",
			r"\uc2\u20013\'d6\'d0 ",
			r"\uc1\u-255? ",
			r"\u-10179?\u-8704?\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(doc.markdown, "Café € \u{2014} 中 \u{ff01} 😀\n");

		// Windows-1251 Cyrillic code page via \ansicpg1251.
		let cyrillic = br"{\rtf1\ansi\ansicpg1251 \'cf\'f0\'e8\'e2\'e5\'f2\par}";
		let doc = parse(cyrillic).expect("parses cp1251");
		assert_eq!(doc.markdown, "Привет\n");

		// MacRoman (\mac) and IBM PC CP437 (\pc).
		let mac = br"{\rtf1\mac Caf\'8e\par}";
		assert_eq!(parse(mac).expect("parses mac").markdown, "Café\n");
		let pc = br"{\rtf1\pc Caf\'82\par}";
		assert_eq!(parse(pc).expect("parses pc").markdown, "Café\n");
	}

	#[test]
	fn skips_metadata_and_ignorable_destinations() {
		let rtf = concat!(
			r"{\rtf1\ansi",
			r"{\fonttbl{\f0\fnil Arial;}}",
			r"{\colortbl;\red0\green0\blue0;}",
			r"{\info{\title Secret Title}{\author Someone}}",
			r"{\header Running Header}",
			r"{\footer Page 1}",
			r"{\*\generator CustomGen 1.0}",
			r"{\*\listtable{\list\listid1}}",
			r"{\*\listoverridetable{\listoverride}}",
			r"\pard Visible body.\par}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(doc.markdown, "Visible body.\n");
	}

	#[test]
	fn embedded_png_and_jpeg_pictures() {
		let png_hex = "89504e470d0a1a0a0000000d49484452";
		let jpg_hex = "ffd8ffe000104a464946";
		let rtf = format!(
			"{{\\rtf1\\ansi {{\\pict\\pngblip\\picw10\\pich10 {png_hex}}}\\par \
			 {{\\*\\shppict{{\\pict\\jpegblip {jpg_hex}}}}}{{\\nonshppict{{\\pict\\wmetafile8 \
			 01020304}}}}\\par}}"
		);
		let doc = parse(rtf.as_bytes()).expect("parses pictures");
		assert_eq!(doc.markdown, "![](<rtf/media/image1.png>)\n\n![](<rtf/media/image2.jpg>)\n");
		assert_eq!(doc.media.len(), 2);
		assert_eq!(
			doc.media.get("rtf/media/image1.png").map(AsRef::as_ref),
			Some(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".as_slice())
		);
		assert_eq!(
			doc.media.get("rtf/media/image2.jpg").map(AsRef::as_ref),
			Some(b"\xff\xd8\xff\xe0\x00\x10JFIF".as_slice())
		);
	}

	#[test]
	fn escapes_literal_markdown_syntax() {
		let rtf = r"{\rtf1\ansi # not heading\par 1. not list\par *stars* _under_ [a](b) | pipe\par}";
		let doc = parse(rtf.as_bytes()).expect("parses");
		assert_eq!(
			doc.markdown,
			"\\# not heading\n\n1\\. not list\n\n\\*stars\\* \\_under\\_ \\[a\\](b) \\| pipe\n"
		);
	}

	#[test]
	fn malformed_truncated_and_non_rtf_inputs() {
		// Unclosed braces, invalid hex escapes, truncated escape at EOF.
		let broken = br"{\rtf1\ansi Hello {\b world \'zz \'a \";
		let doc = parse(broken).expect("recovers gracefully");
		assert_eq!(doc.markdown, "Hello **world**\n");

		// Extra closing braces.
		let extra = br"{\rtf1\ansi Hello}}} trailing";
		let doc = parse(extra).expect("stops at root close");
		assert_eq!(doc.markdown, "Hello\n");

		// Truncated header only.
		let minimal = br"{\rtf";
		assert_eq!(parse(minimal).expect("minimal header").markdown, "");

		// Excessively nested braces rejected cleanly without stack overflow.
		let mut deep = b"{\\rtf1".to_vec();
		deep.extend(std::iter::repeat_n(b'{', MAX_DEPTH + 10));
		deep.extend(b"x");
		assert_eq!(parse(&deep).unwrap_err(), RtfError::NestingTooDeep);

		// Non-RTF text rejected and sniffed as plain code even with `.rtf`
		// extension.
		assert_eq!(parse(b"just plain text").unwrap_err(), RtfError::NotRtf);
		assert!(!is_rtf(b"just plain text"));
		assert!(is_rtf(b"  \n\t{\\rtf1\\ansi Hi}"));
		assert_eq!(crate::sniff(Path::new("notes.rtf"), b"just plain text"), Kind::Code);
		assert_eq!(crate::sniff(Path::new("notes.rtf"), b"{\\rtf1\\ansi Hello}"), Kind::Document);
		assert_eq!(crate::sniff(Path::new("mystery.txt"), b"{\\rtf1\\ansi Hello}"), Kind::Document);
		let imported = crate::doc_import::import(Path::new("memo.rtf"), b"{\\rtf1\\ansi Hi\\par}")
			.expect("doc_import dispatches rtf");
		assert_eq!(imported.markdown, "Hi\n");
		assert!(crate::doc_import::import(Path::new("fake.rtf"), b"plain text").is_err());
	}
}
