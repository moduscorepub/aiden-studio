//! What a database block opens: the one list of file formats that
//! [`crate::sqlite::conn::Conn`] opens files by and Aiden routes files,
//! fills its dialogs and registers file associations with.
//!
//! A format either is a SQLite database ([`Opens::Database`]) or opens as a
//! read-only table of an in-memory database through its own virtual table
//! module ([`Opens::Table`]). Adding a table format: a module implementing
//! `table::Table` and its `Open`, and an entry here.

use std::{
	io::{Read as _, Seek as _, SeekFrom},
	path::Path,
};

use aiden_filetype::{FileType, HEAD_BYTES};
use aiden_hash::HashSet;

/// A kind of file a database block opens.
#[derive(Debug)]
pub struct Format {
	/// The localized picker title, which can describe a group of file types.
	name_key:  &'static str,
	/// File types handled by this database reader.
	types:     &'static [FileType],
	/// How a block opens it.
	pub opens: Opens,
}

/// How a database block opens a [`Format`].
#[derive(Debug)]
pub enum Opens {
	/// As the SQLite database it is.
	Database,
	/// Read-only, as one table of an in-memory database.
	Table(TableFormat),
}

/// A format that opens as a virtual table.
#[derive(Debug)]
pub struct TableFormat {
	/// The module `CREATE VIRTUAL TABLE … USING` names.
	pub module:           &'static str,
	/// Opens a file of it.
	#[cfg(native)]
	pub(crate) open:      crate::table::Open,
	/// Opens a large file of it on its leading rows while the rest is read,
	/// when the format can.
	#[cfg(native)]
	pub(crate) head:      Option<crate::table::load::OpenHead>,
	/// Registers its SQL functions on a connection.
	#[cfg(native)]
	pub(crate) functions: Option<fn(&rusqlite::Connection) -> rusqlite::Result<()>>,
}

/// SQLite database files.
pub const SQLITE: Format = Format {
	name_key: "file_format.sqlite_database",
	types:    &[FileType::Sqlite],
	opens:    Opens::Database,
};

/// Apache Parquet files (`PAR1`; encrypted footers, `PARE`, aren't read).
pub const PARQUET: Format = Format {
	name_key: "file_format.parquet_file",
	types:    &[FileType::Parquet],
	opens:    Opens::Table(TableFormat {
		module:                   "parquet",
		#[cfg(native)]
		open:                     crate::parquet::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                Some(crate::parquet::register_functions),
	}),
};

/// Comma-, tab-, semicolon- or pipe-separated text.
pub const CSV: Format = Format {
	name_key: "file_format.csv_or_tsv_file",
	types:    &[FileType::Csv, FileType::Tsv],
	opens:    Opens::Table(TableFormat {
		module:                   "csv",
		#[cfg(native)]
		open:                     crate::csv::open,
		#[cfg(native)]
		head:                     Some(crate::csv::head),
		#[cfg(native)]
		functions:                None,
	}),
};

/// Newline-delimited JSON (`.jsonl`, `.ndjson`).
pub const JSONL: Format = Format {
	name_key: "file_format.jsonl_file",
	types:    &[FileType::Jsonl],
	opens:    Opens::Table(TableFormat {
		module:                   "jsonl",
		#[cfg(native)]
		open:                     crate::json_table::open_jsonl,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// HTTP Archive (HAR 1.2) files.
pub const HAR: Format = Format {
	name_key: "file_format.har_file",
	types:    &[FileType::Har],
	opens:    Opens::Table(TableFormat {
		module:                   "har",
		#[cfg(native)]
		open:                     crate::json_table::open_har,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// JSON arrays of objects (`[{...}, ...]`); plain JSON objects stay code.
pub const JSON_ARRAY: Format = Format {
	name_key: "file_format.json_table",
	types:    &[FileType::Json],
	opens:    Opens::Table(TableFormat {
		module:                   "json_table",
		#[cfg(native)]
		open:                     crate::json_table::open_json_array,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Excel workbooks (`.xlsx`, `.xlsm`), opened with one table per worksheet.
pub const XLSX: Format = Format {
	name_key: "file_format.excel_workbook",
	types:    &[FileType::Xlsx, FileType::Xlsm],
	opens:    Opens::Table(TableFormat {
		module:                   "xlsx",
		#[cfg(native)]
		open:                     crate::spreadsheet::open_xlsx,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// `OpenDocument` spreadsheets (`.ods`), opened with one table per worksheet.
pub const ODS: Format = Format {
	name_key: "file_format.ods_spreadsheet",
	types:    &[FileType::Ods],
	opens:    Opens::Table(TableFormat {
		module:                   "ods",
		#[cfg(native)]
		open:                     crate::spreadsheet::open_ods,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Legacy Excel workbooks (`.xls`, OLE2/BIFF5–BIFF8), opened with one table
/// per worksheet.
pub const XLS: Format = Format {
	name_key: "file_format.xls_file",
	types:    &[FileType::Xls],
	opens:    Opens::Table(TableFormat {
		module:                   "xls",
		#[cfg(native)]
		open:                     crate::xls::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Apache Arrow IPC files, streams and Feather v2 files (`ARROW1\0\0` or
/// stream).
pub const ARROW_IPC: Format = Format {
	name_key: "file_format.arrow_ipc_file",
	types:    &[FileType::Arrow],
	opens:    Opens::Table(TableFormat {
		module:                   "arrow_ipc",
		#[cfg(native)]
		open:                     crate::arrow_ipc::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Apache Avro Object Container Files (`Obj\x01`).
pub const AVRO: Format = Format {
	name_key: "file_format.avro_file",
	types:    &[FileType::Avro],
	opens:    Opens::Table(TableFormat {
		module:                   "avro",
		#[cfg(native)]
		open:                     crate::avro::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Network packet captures (`.pcap`, `.pcapng`, `.cap`).
pub const PCAP: Format = Format {
	name_key: "file_format.pcap_file",
	types:    &[FileType::Pcap, FileType::PcapNg],
	opens:    Opens::Table(TableFormat {
		module:                   "pcap",
		#[cfg(native)]
		open:                     crate::pcap::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// `SubRip` (`.srt`) and `WebVTT` (`.vtt`) subtitle files.
pub const SUBTITLE: Format = Format {
	name_key: "file_format.subtitle_file",
	types:    &[FileType::Srt, FileType::Vtt],
	opens:    Opens::Table(TableFormat {
		module:                   "subtitle",
		#[cfg(native)]
		open:                     crate::subtitle::open,
		#[cfg(native)]
		head:                     None,
		#[cfg(native)]
		functions:                None,
	}),
};

/// Every format, the database first.
pub static FORMATS: &[&Format] = &[
	&SQLITE,
	&PARQUET,
	&CSV,
	&JSONL,
	&HAR,
	&JSON_ARRAY,
	&XLSX,
	&ODS,
	&XLS,
	&ARROW_IPC,
	&AVRO,
	&PCAP,
	&SUBTITLE,
];

const OLE2_MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";

impl Format {
	/// The format name shown in dialogs and file associations.
	pub fn name(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!(self.name_key)
	}

	/// Catalog identities handled by this reader.
	pub const fn types(&self) -> &'static [FileType] {
		self.types
	}

	/// All extensions offered in this reader's file filter.
	pub fn extensions(&self) -> impl Iterator<Item = &'static str> {
		self
			.types
			.iter()
			.flat_map(|ty| ty.extensions().iter().copied())
	}

	/// MIME types for file associations handled by this reader.
	pub fn mimes(&self) -> impl Iterator<Item = &'static str> {
		self.types.iter().flat_map(|ty| ty.mimes().iter().copied())
	}

	/// Whether `path` names one of this reader's file types.
	pub fn names(&self, path: &Path) -> bool {
		FileType::from_path(path).is_some_and(|ty| self.types.contains(&ty))
	}

	/// The table format, unless it opens as a database.
	pub const fn table(&self) -> Option<&TableFormat> {
		match &self.opens {
			Opens::Database => None,
			Opens::Table(table) => Some(table),
		}
	}

	/// Whether this format requires leading-byte content verification in
	/// addition to its file extension (so extension-only checks never claim
	/// unrelated files such as `package.json`).
	pub fn requires_content_check(&self) -> bool {
		self.types[0] == FileType::Json
	}

	/// Whether `head` (the file's leading bytes) satisfies this format's
	/// content check. Formats without content restrictions return `true`.
	pub fn matches_content(&self, head: &[u8]) -> bool {
		if self.requires_content_check() {
			is_json_object_array_head(head)
		} else {
			true
		}
	}
}

/// Whether `head` begins a JSON array whose first element is an object
/// (optional UTF-8 BOM, whitespace, `[`, whitespace, `{`).
fn is_json_object_array_head(head: &[u8]) -> bool {
	let rest = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
	let mut iter = rest
		.iter()
		.copied()
		.skip_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
	if iter.next() != Some(b'[') {
		return false;
	}
	let mut after_bracket = iter.skip_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
	after_bracket.next() == Some(b'{')
}

/// Reads the same bounded prefix as the generic file detector.
fn read_head(path: &Path) -> Option<([u8; HEAD_BYTES], usize)> {
	let mut head = [0_u8; HEAD_BYTES];
	let read = std::fs::File::open(path).and_then(|mut file| {
		let mut n = 0;
		while n < HEAD_BYTES {
			match std::io::Read::read(&mut file, &mut head[n..]) {
				Ok(0) => break,
				Ok(got) => n += got,
				Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {},
				Err(e) => return Err(e),
			}
		}
		Ok(n)
	});
	read.ok().map(|n| (head, n))
}

/// The database reader for a catalog identity. Content-gated formats still
/// require [`Format::matches_content`] before opening.
pub fn for_type(ty: FileType) -> Option<&'static Format> {
	FORMATS.iter().copied().find(|f| f.types.contains(&ty))
}

/// The format `path` names without needing to inspect its contents.
pub fn by_name(path: &Path) -> Option<&'static Format> {
	for_type(FileType::from_path(path)?).filter(|f| !f.requires_content_check())
}

/// Checks whether a 128-byte OLE2 directory sector contains a stream named
/// `"Workbook"` or `"Book"` (case-insensitive).
fn ole2_dir_sector_has_workbook(sector: &[u8]) -> bool {
	for entry in sector.as_chunks::<128>().0 {
		if entry[66] != 2 {
			continue;
		}
		let name_len = usize::from(u16::from_le_bytes([entry[64], entry[65]])).min(64);
		if name_len < 2 {
			continue;
		}
		let units: Vec<u16> = entry[..name_len]
			.as_chunks::<2>()
			.0
			.iter()
			.copied()
			.map(u16::from_le_bytes)
			.take_while(|&u| u != 0)
			.collect();
		let name = String::from_utf16_lossy(&units);
		if name.eq_ignore_ascii_case("Workbook") || name.eq_ignore_ascii_case("Book") {
			return true;
		}
	}
	false
}

/// Bounded OLE2 directory probe used to distinguish legacy Excel `.xls` files
/// from other OLE2 containers (`.doc`, `.ppt`, `.msg`, `.msi`).
fn ole2_has_workbook<F>(header: &[u8], mut read_sector: F) -> bool
where
	F: FnMut(u32, usize) -> Option<Vec<u8>>,
{
	const MAXREGSECT: u32 = 0xffff_fffa;
	const MAX_SNIFF_DIR_SECTORS: usize = 64;

	if header.len() < 512 || !header.starts_with(OLE2_MAGIC) {
		return false;
	}
	if u16::from_le_bytes([header[28], header[29]]) != 0xfffe {
		return false;
	}
	let sector_size = match u16::from_le_bytes([header[30], header[31]]) {
		9 => 512_usize,
		12 => 4096_usize,
		_ => return false,
	};
	let first_dir = u32::from_le_bytes([header[48], header[49], header[50], header[51]]);
	if first_dir > MAXREGSECT {
		return false;
	}

	let entries_per_fat_sector = sector_size / 4;
	let mut seen = HashSet::default();
	let mut current = first_dir;
	for _ in 0..MAX_SNIFF_DIR_SECTORS {
		if current > MAXREGSECT || !seen.insert(current) {
			break;
		}
		let Some(dir_sector) = read_sector(current, sector_size) else {
			break;
		};
		if ole2_dir_sector_has_workbook(&dir_sector) {
			return true;
		}
		// Resolve next directory sector from the 109 inline header DIFAT slots.
		let fat_slot = (current as usize) / entries_per_fat_sector;
		let fat_idx = (current as usize) % entries_per_fat_sector;
		if fat_slot >= 109 {
			break;
		}
		let off = 76 + fat_slot * 4;
		let fat_sector_id =
			u32::from_le_bytes([header[off], header[off + 1], header[off + 2], header[off + 3]]);
		if fat_sector_id > MAXREGSECT {
			break;
		}
		let Some(fat_sector) = read_sector(fat_sector_id, sector_size) else {
			break;
		};
		let next_off = fat_idx * 4;
		let Some(next_bytes) = fat_sector.get(next_off..next_off + 4) else {
			break;
		};
		current = u32::from_le_bytes([next_bytes[0], next_bytes[1], next_bytes[2], next_bytes[3]]);
	}
	false
}

/// Whether an in-memory OLE2 buffer contains a `"Workbook"` or `"Book"` stream.
fn ole2_slice_has_workbook(data: &[u8]) -> bool {
	ole2_has_workbook(data, |sector_id, sector_size| {
		let start = (sector_id as usize)
			.checked_add(1)?
			.checked_mul(sector_size)?;
		let end = start.checked_add(sector_size)?;
		data.get(start..end).map(<[u8]>::to_vec)
	})
}

/// Whether the local OLE2 file at `path` contains a `"Workbook"` or `"Book"`
/// stream (reading only the header and directory sectors).
fn ole2_file_has_workbook(path: &Path) -> bool {
	let Ok(mut file) = std::fs::File::open(path) else {
		return false;
	};
	let mut header = [0_u8; 512];
	if file.read_exact(&mut header).is_err() {
		return false;
	}
	ole2_has_workbook(&header, |sector_id, sector_size| {
		let offset = u64::from(sector_id)
			.checked_add(1)?
			.checked_mul(sector_size as u64)?;
		file.seek(SeekFrom::Start(offset)).ok()?;
		let mut buf = vec![0_u8; sector_size];
		file.read_exact(&mut buf).ok()?;
		Some(buf)
	})
}

/// Reader-specific evidence outranks catalog hints. Local files can inspect
/// OLE2 directory sectors beyond `head`.
fn reader_for(
	head: &[u8],
	identify: impl FnOnce() -> Option<FileType>,
	has_workbook: impl FnOnce() -> bool,
) -> Option<&'static Format> {
	if head.starts_with(OLE2_MAGIC) && has_workbook() {
		Some(&XLS)
	} else {
		for_type(identify()?).filter(|f| f.matches_content(head))
	}
}

/// Selects a validated reader from an already detected identity and the
/// available header, without sniffing the catalog identity again.
pub fn for_head(ty: Option<FileType>, head: &[u8]) -> Option<&'static Format> {
	reader_for(head, || ty, || ole2_slice_has_workbook(head))
}

/// The database reader identified by leading bytes alone.
pub fn by_head(head: &[u8]) -> Option<&'static Format> {
	reader_for(head, || FileType::sniff(head), || ole2_slice_has_workbook(head))
}

/// The format of the local file at `path`: by its first bytes, else by its
/// name (checking leading bytes for content-gated formats such as `.json`).
/// Unreadable files go by their unconditional name.
pub fn detect(path: &Path) -> Option<&'static Format> {
	if let Some((head, n)) = read_head(path) {
		let slice = &head[..n];
		reader_for(slice, || FileType::detect(path, None, slice), || ole2_file_has_workbook(path))
	} else {
		by_name(path)
	}
}

/// Whether `path` is a text table format: unconditionally by extension, or by
/// extension plus leading bytes for content-gated formats such as `.json`.
pub fn is_text_table(path: &Path) -> bool {
	FileType::from_path(path)
		.filter(|ty| ty.is_text())
		.and_then(for_type)
		.is_some_and(|f| match read_head(path) {
			Some((head, n)) => {
				let slice = &head[..n];
				!aiden_filetype::sniff_binary(slice) && f.matches_content(slice)
			},
			None => !f.requires_content_check(),
		})
}

/// The table a file opens as: its name without the last extension (`trips`
/// for `trips.parquet`).
pub fn table_name(path: &Path) -> String {
	path
		.file_stem()
		.map(|stem| stem.to_string_lossy().into_owned())
		.filter(|stem| !stem.is_empty())
		.unwrap_or_else(|| String::from("data"))
}

#[cfg(test)]
mod tests {
	use std::path::Path;

	use super::*;

	#[test]
	fn first_bytes_outrank_names() {
		let dir = tempfile::tempdir().unwrap();
		let disguised = dir.path().join("export.csv");
		std::fs::write(&disguised, b"PAR1\x15\x04").unwrap();
		assert_eq!(detect(&disguised).map(|f| f.name()), Some(PARQUET.name()));
		let sqlite = dir.path().join("plain");
		std::fs::write(&sqlite, b"SQLite format 3\0rest").unwrap();
		assert_eq!(detect(&sqlite).map(|f| f.name()), Some(SQLITE.name()));
		assert_eq!(detect(&dir.path().join("missing.TSV")).map(|f| f.name()), Some(CSV.name()));
		assert!(detect(&dir.path().join("notes.txt")).is_none());
	}

	#[test]
	fn table_names_drop_only_the_last_extension() {
		assert_eq!(table_name(Path::new("/d/trips.v2.parquet")), "trips.v2");
		assert_eq!(table_name(Path::new("/d/.csv")), ".csv");
	}

	#[test]
	fn json_jsonl_and_har_detection() {
		let dir = tempfile::tempdir().unwrap();

		// Plain config objects and missing `.json` files are NOT detected as
		// tables.
		let pkg = dir.path().join("package.json");
		std::fs::write(&pkg, br#"{"name":"aiden","private":true}"#).unwrap();
		assert!(detect(&pkg).is_none());
		assert!(by_name(&pkg).is_none());
		assert!(!is_text_table(&pkg));
		assert!(detect(&dir.path().join("missing.json")).is_none());
		assert!(!is_text_table(&dir.path().join("missing.json")));

		// Empty arrays and scalar arrays are NOT detected as tables.
		let empty_arr = dir.path().join("empty.json");
		std::fs::write(&empty_arr, b"[]").unwrap();
		assert!(detect(&empty_arr).is_none());
		let scalars = dir.path().join("nums.json");
		std::fs::write(&scalars, b"[1, 2, 3]").unwrap();
		assert!(detect(&scalars).is_none());

		// JSON array of objects (including pretty-printed with UTF-8 BOM) IS
		// detected.
		let users = dir.path().join("users.json");
		std::fs::write(&users, b"\xef\xbb\xbf\n  [\n    {\"id\": 1}\n  ]\n").unwrap();
		assert_eq!(detect(&users).map(Format::name), Some(JSON_ARRAY.name()));
		assert!(is_text_table(&users));

		// JSONL / NDJSON and HAR match by extension and are text tables.
		assert_eq!(detect(&dir.path().join("events.jsonl")).map(Format::name), Some(JSONL.name()));
		assert_eq!(detect(&dir.path().join("events.NDJSON")).map(Format::name), Some(JSONL.name()));
		assert_eq!(detect(&dir.path().join("trace.har")).map(Format::name), Some(HAR.name()));
		assert!(is_text_table(&dir.path().join("events.jsonl")));
		assert!(is_text_table(&dir.path().join("trace.har")));
	}

	#[test]
	fn spreadsheet_formats_detect_by_extension() {
		let dir = tempfile::tempdir().unwrap();
		assert_eq!(detect(&dir.path().join("book.xlsx")).map(Format::name), Some(XLSX.name()));
		assert_eq!(detect(&dir.path().join("book.XLSM")).map(Format::name), Some(XLSX.name()));
		assert_eq!(detect(&dir.path().join("sheet.ods")).map(Format::name), Some(ODS.name()));
		assert_eq!(detect(&dir.path().join("legacy.xls")).map(Format::name), Some(XLS.name()));
		assert!(!is_text_table(&dir.path().join("book.xlsx")));
		assert!(!is_text_table(&dir.path().join("sheet.ods")));
		assert!(!is_text_table(&dir.path().join("legacy.xls")));
	}

	#[test]
	fn xls_magic_distinguishes_excel_from_other_ole2_containers() {
		fn minimal_ole2_with_stream(stream_name: &str) -> Vec<u8> {
			let mut buf = vec![0_u8; 512 * 3];
			buf[0..8].copy_from_slice(OLE2_MAGIC);
			buf[26..28].copy_from_slice(&3_u16.to_le_bytes());
			buf[28..30].copy_from_slice(&0xfffe_u16.to_le_bytes());
			buf[30..32].copy_from_slice(&9_u16.to_le_bytes());
			buf[32..34].copy_from_slice(&6_u16.to_le_bytes());
			buf[44..48].copy_from_slice(&1_u32.to_le_bytes());
			buf[48..52].copy_from_slice(&1_u32.to_le_bytes()); // dir sector = 1
			buf[68..72].copy_from_slice(&0xffff_fffe_u32.to_le_bytes());
			buf[76..80].copy_from_slice(&0_u32.to_le_bytes()); // FAT sector = 0
			for i in 1..109_usize {
				buf[76 + i * 4..80 + i * 4].copy_from_slice(&0xffff_ffff_u32.to_le_bytes());
			}
			// Sector 0: FAT
			buf[512..516].copy_from_slice(&0xffff_fffd_u32.to_le_bytes());
			buf[516..520].copy_from_slice(&0xffff_fffe_u32.to_le_bytes());
			// Sector 1: Directory (entry 1 = stream_name, type 2)
			let dir = &mut buf[1024..1536];
			let mut units: Vec<u16> = stream_name.encode_utf16().collect();
			units.push(0);
			for (i, u) in units.iter().enumerate() {
				dir[128 + i * 2..128 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
			}
			dir[128 + 64..128 + 66].copy_from_slice(&((units.len() * 2) as u16).to_le_bytes());
			dir[128 + 66] = 2; // stream
			buf
		}

		let dir = tempfile::tempdir().unwrap();
		// A Word .doc OLE2 file must NOT be misidentified as XLS.
		let doc_bytes = minimal_ole2_with_stream("WordDocument");
		let doc_path = dir.path().join("report.doc");
		std::fs::write(&doc_path, &doc_bytes).unwrap();
		assert!(by_head(&doc_bytes).is_none());
		assert!(by_head(&doc_bytes[..16]).is_none());
		assert!(detect(&doc_path).is_none());

		// A PowerPoint .ppt OLE2 file must NOT be misidentified as XLS.
		let ppt_path = dir.path().join("deck.ppt");
		std::fs::write(&ppt_path, minimal_ole2_with_stream("PowerPoint Document")).unwrap();
		assert!(detect(&ppt_path).is_none());

		// An OLE2 file with a Workbook stream IS detected even without `.xls`.
		let xls_bytes = minimal_ole2_with_stream("Workbook");
		let disguised = dir.path().join("export.bin");
		std::fs::write(&disguised, &xls_bytes).unwrap();
		assert_eq!(by_head(&xls_bytes).map(Format::name), Some(XLS.name()));
		assert_eq!(detect(&disguised).map(Format::name), Some(XLS.name()));

		// A BIFF5 OLE2 file with a `Book` stream IS also detected.
		let book_bytes = minimal_ole2_with_stream("Book");
		let biff5 = dir.path().join("legacy_no_ext");
		std::fs::write(&biff5, &book_bytes).unwrap();
		assert_eq!(detect(&biff5).map(Format::name), Some(XLS.name()));
	}

	#[test]
	fn pcap_subtitle_and_extra_sqlite_extensions_detect() {
		let dir = tempfile::tempdir().unwrap();

		// Extra SQLite extensions `.s3db` and `.itdb`.
		assert_eq!(detect(&dir.path().join("app.s3db")).map(Format::name), Some(SQLITE.name()));
		assert_eq!(detect(&dir.path().join("music.itdb")).map(Format::name), Some(SQLITE.name()));

		// PCAP / PCAPNG by extension and by magic bytes.
		assert_eq!(detect(&dir.path().join("trace.pcap")).map(Format::name), Some(PCAP.name()));
		assert_eq!(detect(&dir.path().join("trace.pcapng")).map(Format::name), Some(PCAP.name()));
		assert_eq!(detect(&dir.path().join("trace.cap")).map(Format::name), Some(PCAP.name()));
		assert!(!is_text_table(&dir.path().join("trace.pcap")));

		let raw_pcap = dir.path().join("capture_no_ext");
		std::fs::write(&raw_pcap, [0xd4, 0xc3, 0xb2, 0xa1, 2, 0, 4, 0]).unwrap();
		assert_eq!(detect(&raw_pcap).map(Format::name), Some(PCAP.name()));

		let raw_pcapng = dir.path().join("capture_ng_no_ext");
		std::fs::write(&raw_pcapng, [0x0a, 0x0d, 0x0d, 0x0a, 28, 0, 0, 0, 0x4d, 0x3c, 0x2b, 0x1a])
			.unwrap();
		assert_eq!(detect(&raw_pcapng).map(Format::name), Some(PCAP.name()));

		// Subtitles (`.srt`, `.vtt`) are text tables.
		assert_eq!(detect(&dir.path().join("movie.srt")).map(Format::name), Some(SUBTITLE.name()));
		assert_eq!(detect(&dir.path().join("movie.VTT")).map(Format::name), Some(SUBTITLE.name()));
		assert!(is_text_table(&dir.path().join("movie.srt")));
		assert!(is_text_table(&dir.path().join("movie.vtt")));
	}
}
