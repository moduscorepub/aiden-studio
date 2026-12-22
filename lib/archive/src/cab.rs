//! Microsoft Cabinet (`.cab`) archive reader backed by the pure-Rust `cab`
//! crate, enforcing resource [`Limits`].

use std::io::Cursor;

use cab::{Cabinet, CompressionType};

use crate::{
	Entry, EntryKind, Error, Limits, Method, normalize_path,
	util::{check_entry_count, check_ratio_and_size, check_total_size, civil_to_unix, read_bounded},
};

/// Returns whether `bytes` starts with the Microsoft CAB header
/// (`MSCF\0\0\0\0`).
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= 36 && &bytes[0..4] == b"MSCF" && bytes[4..8] == [0, 0, 0, 0]
}

/// Opened CAB archive backing state.
pub struct CabArchive<'a> {
	bytes:     &'a [u8],
	raw_names: Vec<String>,
	sizes:     Vec<u64>,
}

impl<'a> CabArchive<'a> {
	/// Parses a Microsoft CAB archive from `bytes` under `limits`.
	pub(crate) fn open(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		if !sniff(bytes) {
			return Err(Error::Malformed("not a CAB archive".into()));
		}
		let cabinet =
			Cabinet::new(Cursor::new(bytes)).map_err(|err| Error::Malformed(format!("CAB: {err}")))?;

		let mut entries = Vec::new();
		let mut raw_names = Vec::new();
		let mut sizes = Vec::new();
		let mut total_size = 0u64;

		for folder in cabinet.folder_entries() {
			let method = match folder.compression_type() {
				CompressionType::None => Method::Stored,
				CompressionType::MsZip => Method::Deflate,
				CompressionType::Lzx(_) => Method::Lzx,
				CompressionType::Quantum(..) => Method::Other(2),
			};
			for file in folder.file_entries() {
				let path = normalize_path(file.name());
				if path.is_empty() {
					continue;
				}
				let size = u64::from(file.uncompressed_size());
				check_entry_count(entries.len() + 1, limits)?;
				total_size = total_size.saturating_add(size);
				check_total_size(total_size, limits)?;

				let modified = file.datetime().and_then(|dt| {
					civil_to_unix(
						i64::from(dt.year()),
						i64::from(dt.month() as u8),
						i64::from(dt.day()),
						i64::from(dt.hour()),
						i64::from(dt.minute()),
						i64::from(dt.second()),
					)
				});

				let index = raw_names.len();
				raw_names.push(file.name().to_owned());
				sizes.push(size);
				entries.push(Entry::new(
					path,
					EntryKind::File,
					size,
					None,
					method,
					false,
					modified,
					None,
					index,
				));
			}
		}

		Ok((Self { bytes, raw_names, sizes }, entries))
	}

	/// Extracts the file entry at `index` under `limits`.
	pub(crate) fn read_entry(&self, index: usize, limits: Limits) -> Result<Vec<u8>, Error> {
		let raw_name = self
			.raw_names
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid CAB entry index".into()))?;
		let size = self.sizes[index];
		let path = normalize_path(raw_name);
		check_ratio_and_size(self.bytes.len() as u64, size, limits, &path)?;

		let mut cabinet = Cabinet::new(Cursor::new(self.bytes))
			.map_err(|err| Error::Malformed(format!("CAB: {err}")))?;
		let reader = cabinet
			.read_file(raw_name)
			.map_err(|err| Error::Malformed(format!("CAB: {err}")))?;
		read_bounded(reader, self.bytes.len() as u64, limits, &path, "CAB")
	}
}
