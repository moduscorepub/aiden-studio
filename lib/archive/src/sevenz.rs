//! 7z archive reader backed by `sevenz-rust2`, supporting plain and
//! AES-256 password-protected headers and entries under resource [`Limits`].

use std::io::Cursor;

use sevenz_rust2::{Archive as SzArchive, BlockDecoder, EncoderMethod, Error as SzError, Password};

use crate::{
	Entry, EntryKind, Error, Limits, Method, normalize_path,
	util::{
		check_entry_count, check_ratio_and_size, check_total_size, read_bounded,
		windows_filetime_to_unix,
	},
};

/// 7z signature magic (`37 7A BC AF 27 1C`).
const MAGIC: [u8; 6] = [b'7', b'z', 0xbc, 0xaf, 0x27, 0x1c];
/// Decoder dictionary memory limit in KiB (256 MiB).
const MEM_LIMIT_KB: usize = 256 * 1024;

/// Returns whether `bytes` starts with the 7z signature.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.starts_with(&MAGIC)
}

/// Opened 7z archive backing state.
pub struct SevenZArchive<'a> {
	bytes:        &'a [u8],
	archive:      SzArchive,
	file_indices: Vec<usize>,
	password:     Option<String>,
}

impl<'a> SevenZArchive<'a> {
	/// Opens a 7z archive from `bytes`, enforcing `limits` and optionally
	/// decrypting encrypted headers with `password`.
	pub(crate) fn open(
		bytes: &'a [u8],
		limits: Limits,
		password: Option<&str>,
	) -> Result<(Self, Vec<Entry>), Error> {
		if !sniff(bytes) {
			return Err(Error::Malformed("not a 7z archive".into()));
		}
		let pw = password.map_or_else(Password::empty, Password::from);
		let mut cursor = Cursor::new(bytes);
		let archive = SzArchive::read_with_memory_limit(&mut cursor, &pw, MEM_LIMIT_KB)
			.map_err(|err| map_sz_error(err, password.is_some(), false))?;

		let mut entries = Vec::new();
		let mut file_indices = Vec::new();
		let mut total_size = 0u64;

		for (file_idx, file) in archive.files.iter().enumerate() {
			if file.is_anti_item {
				continue;
			}
			let path = normalize_path(&file.name);
			if path.is_empty() {
				continue;
			}
			let kind = if file.is_directory {
				EntryKind::Directory
			} else {
				EntryKind::File
			};
			let size = if kind == EntryKind::Directory {
				0
			} else {
				file.size
			};

			check_entry_count(entries.len() + 1, limits)?;
			total_size = total_size.saturating_add(size);
			check_total_size(total_size, limits)?;

			let encrypted = archive.is_file_encrypted(file_idx);
			let method = entry_method(&archive, file_idx);
			let compressed = if file.compressed_size > 0 {
				Some(file.compressed_size)
			} else {
				None
			};
			let modified = if file.has_last_modified_date {
				windows_filetime_to_unix(u64::from(file.last_modified_date))
			} else {
				None
			};

			let index = file_indices.len();
			file_indices.push(file_idx);
			entries.push(Entry::new(
				path, kind, size, compressed, method, encrypted, modified, None, index,
			));
		}

		Ok((Self { bytes, archive, file_indices, password: password.map(str::to_owned) }, entries))
	}

	/// Extracts the entry at `index` under `limits`, using `password` (or the
	/// password supplied to `open`) when encrypted.
	pub(crate) fn read_entry(
		&self,
		index: usize,
		limits: Limits,
		password: Option<&str>,
	) -> Result<Vec<u8>, Error> {
		let &file_idx = self
			.file_indices
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid 7z entry index".into()))?;
		let file = &self.archive.files[file_idx];
		let path = normalize_path(&file.name);
		if file.is_directory || !file.has_stream || file.size == 0 {
			return Ok(Vec::new());
		}

		let encrypted = self.archive.is_file_encrypted(file_idx);
		let effective_pw = password.or(self.password.as_deref());
		if encrypted && effective_pw.is_none() {
			return Err(Error::PasswordRequired);
		}

		let block_idx = self
			.archive
			.stream_map
			.file_block_index
			.get(file_idx)
			.and_then(|opt| *opt)
			.ok_or_else(|| Error::Malformed(format!("7z entry '{path}' has no owning block")))?;

		let packed_bound =
			block_packed_size(&self.archive, block_idx).unwrap_or(self.bytes.len() as u64);
		check_ratio_and_size(packed_bound, file.size, limits, &path)?;

		let pw = effective_pw.map_or_else(Password::empty, Password::from);
		let mut cursor = Cursor::new(self.bytes);
		let target_ptr = std::ptr::from_ref(file);
		let mut result: Option<Result<Vec<u8>, Error>> = None;

		let decoder = BlockDecoder::new_with_memory_limit(
			1,
			MEM_LIMIT_KB,
			block_idx,
			&self.archive,
			&pw,
			&mut cursor,
		);
		let decode_res = decoder.for_each_entries(&mut |entry, reader| {
			if std::ptr::eq(entry, target_ptr) {
				result = Some(match read_bounded(reader, packed_bound, limits, &path, "7z") {
					Ok(data) if file.has_crc && u64::from(crate::gzip::crc32(&data)) != file.crc => {
						Err(if encrypted && effective_pw.is_some() {
							Error::WrongPassword
						} else {
							Error::Malformed(format!("7z entry '{path}' CRC mismatch"))
						})
					},
					Ok(data) => Ok(data),
					Err(Error::Malformed(_)) if encrypted && effective_pw.is_some() => {
						Err(Error::WrongPassword)
					},
					Err(err) => Err(err),
				});
				Ok(false)
			} else {
				// Solid block: earlier entries must be drained; bound by total
				// limit.
				let mut sink = [0u8; 8192];
				let mut drained = 0u64;
				loop {
					let n = reader.read(&mut sink).map_err(SzError::from)?;
					if n == 0 {
						break;
					}
					drained = drained.saturating_add(n as u64);
					if drained > limits.max_total_size {
						result = Some(Err(Error::TooLarge(
							aiden_i18n::tr!("error.total_size_exceeds_limit").into_owned(),
						)));
						return Ok(false);
					}
				}
				Ok(true)
			}
		});

		if let Some(err @ Err(_)) = result {
			return err;
		}
		if let Err(err) = decode_res {
			return Err(map_sz_error(err, effective_pw.is_some(), encrypted));
		}
		match result {
			Some(Ok(data)) => Ok(data),
			Some(Err(err)) => Err(err),
			None => Err(Error::NotFound(path)),
		}
	}
}

/// Maps `sevenz-rust2` errors into [`Error`], distinguishing missing vs wrong
/// passwords.
fn map_sz_error(err: SzError, has_password: bool, is_encrypted: bool) -> Error {
	match err {
		SzError::PasswordRequired => Error::PasswordRequired,
		SzError::MaybeBadPassword(_) => {
			if has_password {
				Error::WrongPassword
			} else {
				Error::PasswordRequired
			}
		},
		SzError::ChecksumVerificationFailed
		| SzError::BadTerminatedHeader(_)
		| SzError::BadTerminatedStreamsInfo(_)
		| SzError::BadTerminatedPackInfo(_)
		| SzError::BadTerminatedUnpackInfo
		| SzError::BadTerminatedSubStreamsInfo
			if is_encrypted || has_password =>
		{
			if has_password {
				Error::WrongPassword
			} else {
				Error::PasswordRequired
			}
		},
		SzError::EntryLimitExceeded { max, .. } => {
			Error::TooLarge(aiden_i18n::tr!("error.too_many_entries", limit = max.to_string()))
		},
		SzError::TotalSizeLimitExceeded { .. } | SzError::MaxMemLimited { .. } => {
			Error::TooLarge(aiden_i18n::tr!("error.total_size_exceeds_limit").into_owned())
		},
		SzError::Unsupported(detail) => Error::Unsupported(detail.into_owned()),
		SzError::UnsupportedCompressionMethod(method) => Error::Unsupported(method),
		other => {
			if is_encrypted && has_password {
				Error::WrongPassword
			} else {
				Error::Malformed(format!("7z: {other}"))
			}
		},
	}
}

/// Infers the primary compression [`Method`] for `file_idx` in a 7z archive.
fn entry_method(archive: &SzArchive, file_idx: usize) -> Method {
	let Some(block_idx) = archive
		.stream_map
		.file_block_index
		.get(file_idx)
		.and_then(|opt| *opt)
	else {
		return Method::Stored;
	};
	let Some(block) = archive.blocks.get(block_idx) else {
		return Method::Stored;
	};
	for coder in &block.coders {
		let id = coder.encoder_method_id();
		if id == EncoderMethod::ID_AES256_SHA256 {
			continue;
		}
		if id == EncoderMethod::ID_COPY {
			return Method::Stored;
		}
		if id == EncoderMethod::ID_LZMA || id == EncoderMethod::ID_LZMA2 {
			return Method::Lzma;
		}
		if id == EncoderMethod::ID_DEFLATE || id == EncoderMethod::ID_DEFLATE64 {
			return Method::Deflate;
		}
		if id == EncoderMethod::ID_BZIP2 {
			return Method::Bzip2;
		}
		if id == EncoderMethod::ID_ZSTD {
			return Method::Zstd;
		}
	}
	Method::Stored
}

/// Computes total packed stream size for `block_idx` (upper bound on compressed
/// bytes for ratio enforcement).
fn block_packed_size(archive: &SzArchive, block_idx: usize) -> Option<u64> {
	let first = *archive
		.stream_map
		.block_first_pack_stream_index()
		.get(block_idx)?;
	let count = archive.blocks.get(block_idx)?.coders.len().max(1);
	let slice = archive
		.pack_sizes()
		.get(first..archive.pack_sizes().len().min(first + count))?;
	let sum: u64 = slice.iter().copied().fold(0u64, u64::saturating_add);
	(sum > 0).then_some(sum)
}
