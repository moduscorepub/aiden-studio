//! In-memory ZIP archive writer ([`Builder`]) supporting stored and deflated
//! entries, ZIP64 headers, and data descriptors.

use super::{CENTRAL, DEFLATED, END, END64, LOCAL, LOCATOR64, MASK32, STORED, UTF8};
use crate::{Method, gzip::crc32};

/// Writes ZIP archives in memory the way different tools do.
#[derive(Default)]
pub struct Builder {
	/// Local headers and data so far.
	out:        Vec<u8>,
	/// Central directory headers so far.
	central:    Vec<u8>,
	/// Entries written.
	count:      u64,
	/// Sizes and offsets in ZIP64 extra fields and a ZIP64 end record.
	zip64:      bool,
	/// Sizes and CRC in a data descriptor after the data.
	descriptor: bool,
}

impl Builder {
	/// Starts an empty ZIP archive.
	pub const fn new() -> Self {
		Self {
			out:        Vec::new(),
			central:    Vec::new(),
			count:      0,
			zip64:      false,
			descriptor: false,
		}
	}

	/// Writes ZIP64 structures for subsequent entries and the final directory.
	pub const fn zip64(mut self) -> Self {
		self.zip64 = true;
		self
	}

	/// Writes data descriptors after subsequent entries instead of inline sizes.
	pub const fn descriptor(mut self) -> Self {
		self.descriptor = true;
		self
	}

	/// Adds a stored (uncompressed) UTF-8 entry.
	pub fn stored(self, name: &str, data: &[u8]) -> Self {
		self.entry(name.as_bytes(), data, Method::Stored, UTF8)
	}

	/// Adds a deflated UTF-8 entry.
	pub fn deflated(self, name: &str, data: &[u8]) -> Self {
		self.entry(name.as_bytes(), data, Method::Deflate, UTF8)
	}

	/// Adds an entry named by raw `name` bytes with compression `method` and
	/// general-purpose `flags`.
	pub fn entry(mut self, name: &[u8], data: &[u8], method: Method, flags: u16) -> Self {
		let crc = crc32(data);
		let (code, payload) = match method {
			Method::Deflate => (DEFLATED, miniz_oxide::deflate::compress_to_vec(data, 6)),
			Method::Stored => (STORED, data.to_vec()),
			Method::Bzip2 => (12, data.to_vec()),
			Method::Zstd => (93, data.to_vec()),
			Method::Xz => (95, data.to_vec()),
			Method::Other(code) => (code, data.to_vec()),
			_ => (STORED, data.to_vec()),
		};
		let flags = flags | if self.descriptor { 8 } else { 0 };
		let offset = self.out.len() as u64;
		let (size, compressed) = (data.len() as u64, payload.len() as u64);
		let short = |value: u64| if self.zip64 { MASK32 } else { value as u32 };
		let local_extra: Vec<u8> = if self.zip64 {
			[
				&1u16.to_le_bytes()[..],
				&16u16.to_le_bytes(),
				&size.to_le_bytes(),
				&compressed.to_le_bytes(),
			]
			.concat()
		} else {
			Vec::new()
		};
		let out = &mut self.out;
		out.extend_from_slice(&LOCAL.to_le_bytes());
		out.extend_from_slice(&45u16.to_le_bytes());
		out.extend_from_slice(&flags.to_le_bytes());
		out.extend_from_slice(&code.to_le_bytes());
		out.extend_from_slice(&[0, 0, 0x21, 0]);
		if self.descriptor {
			out.extend_from_slice(&[0; 12]);
		} else {
			out.extend_from_slice(&crc.to_le_bytes());
			out.extend_from_slice(&short(compressed).to_le_bytes());
			out.extend_from_slice(&short(size).to_le_bytes());
		}
		out.extend_from_slice(&(name.len() as u16).to_le_bytes());
		out.extend_from_slice(&(local_extra.len() as u16).to_le_bytes());
		out.extend_from_slice(name);
		out.extend_from_slice(&local_extra);
		out.extend_from_slice(&payload);
		if self.descriptor {
			out.extend_from_slice(&0x0807_4b50u32.to_le_bytes());
			out.extend_from_slice(&crc.to_le_bytes());
			if self.zip64 {
				out.extend_from_slice(&compressed.to_le_bytes());
				out.extend_from_slice(&size.to_le_bytes());
			} else {
				out.extend_from_slice(&(compressed as u32).to_le_bytes());
				out.extend_from_slice(&(size as u32).to_le_bytes());
			}
		}
		let central_extra: Vec<u8> = if self.zip64 {
			[
				&1u16.to_le_bytes()[..],
				&24u16.to_le_bytes(),
				&size.to_le_bytes(),
				&compressed.to_le_bytes(),
				&offset.to_le_bytes(),
			]
			.concat()
		} else {
			Vec::new()
		};
		let central = &mut self.central;
		central.extend_from_slice(&CENTRAL.to_le_bytes());
		central.extend_from_slice(&0x031eu16.to_le_bytes());
		central.extend_from_slice(&45u16.to_le_bytes());
		central.extend_from_slice(&flags.to_le_bytes());
		central.extend_from_slice(&code.to_le_bytes());
		central.extend_from_slice(&[0, 0, 0x21, 0]);
		central.extend_from_slice(&crc.to_le_bytes());
		central.extend_from_slice(&short(compressed).to_le_bytes());
		central.extend_from_slice(&short(size).to_le_bytes());
		central.extend_from_slice(&(name.len() as u16).to_le_bytes());
		central.extend_from_slice(&(central_extra.len() as u16).to_le_bytes());
		// Comment length, disk number, internal and external attributes.
		central.extend_from_slice(&[0; 10]);
		central.extend_from_slice(&short(offset).to_le_bytes());
		central.extend_from_slice(name);
		central.extend_from_slice(&central_extra);
		self.count += 1;
		self
	}

	/// Finalizes the archive: entries, central directory, end records and
	/// trailing `comment`.
	pub fn finish(self, comment: &[u8]) -> Vec<u8> {
		let mut out = self.out;
		let offset = out.len() as u64;
		out.extend_from_slice(&self.central);
		let size = self.central.len() as u64;
		if self.zip64 {
			let record = out.len() as u64;
			out.extend_from_slice(&END64.to_le_bytes());
			out.extend_from_slice(&44u64.to_le_bytes());
			out.extend_from_slice(&[0x1e, 3, 45, 0]);
			out.extend_from_slice(&[0; 8]);
			out.extend_from_slice(&self.count.to_le_bytes());
			out.extend_from_slice(&self.count.to_le_bytes());
			out.extend_from_slice(&size.to_le_bytes());
			out.extend_from_slice(&offset.to_le_bytes());
			out.extend_from_slice(&LOCATOR64.to_le_bytes());
			out.extend_from_slice(&0u32.to_le_bytes());
			out.extend_from_slice(&record.to_le_bytes());
			out.extend_from_slice(&1u32.to_le_bytes());
		}
		let count = if self.zip64 {
			0xffff
		} else {
			self.count as u16
		};
		let short = |value: u64| if self.zip64 { MASK32 } else { value as u32 };
		out.extend_from_slice(&END.to_le_bytes());
		out.extend_from_slice(&[0; 4]);
		out.extend_from_slice(&count.to_le_bytes());
		out.extend_from_slice(&count.to_le_bytes());
		out.extend_from_slice(&short(size).to_le_bytes());
		out.extend_from_slice(&short(offset).to_le_bytes());
		out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
		out.extend_from_slice(comment);
		out
	}

	/// Adds a raw pre-encoded entry with custom extra fields (used by tests to
	/// build `ZipCrypto` and `WinZip` AES encrypted ZIP archives).
	#[cfg(test)]
	pub(crate) fn raw_entry(
		mut self,
		name: &[u8],
		payload: &[u8],
		uncompressed_size: u64,
		crc: u32,
		code: u16,
		flags: u16,
		extra: &[u8],
	) -> Self {
		let offset = self.out.len() as u64;
		let compressed = payload.len() as u64;
		let out = &mut self.out;
		out.extend_from_slice(&LOCAL.to_le_bytes());
		out.extend_from_slice(&51u16.to_le_bytes());
		out.extend_from_slice(&flags.to_le_bytes());
		out.extend_from_slice(&code.to_le_bytes());
		out.extend_from_slice(&[0, 0, 0x21, 0]);
		out.extend_from_slice(&crc.to_le_bytes());
		out.extend_from_slice(&(compressed as u32).to_le_bytes());
		out.extend_from_slice(&(uncompressed_size as u32).to_le_bytes());
		out.extend_from_slice(&(name.len() as u16).to_le_bytes());
		out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
		out.extend_from_slice(name);
		out.extend_from_slice(extra);
		out.extend_from_slice(payload);

		let central = &mut self.central;
		central.extend_from_slice(&CENTRAL.to_le_bytes());
		central.extend_from_slice(&0x0333u16.to_le_bytes());
		central.extend_from_slice(&51u16.to_le_bytes());
		central.extend_from_slice(&flags.to_le_bytes());
		central.extend_from_slice(&code.to_le_bytes());
		central.extend_from_slice(&[0, 0, 0x21, 0]);
		central.extend_from_slice(&crc.to_le_bytes());
		central.extend_from_slice(&(compressed as u32).to_le_bytes());
		central.extend_from_slice(&(uncompressed_size as u32).to_le_bytes());
		central.extend_from_slice(&(name.len() as u16).to_le_bytes());
		central.extend_from_slice(&(extra.len() as u16).to_le_bytes());
		central.extend_from_slice(&[0; 10]);
		central.extend_from_slice(&(offset as u32).to_le_bytes());
		central.extend_from_slice(name);
		central.extend_from_slice(extra);
		self.count += 1;
		self
	}
}
