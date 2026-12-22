//! Apple `CoreUI` Asset Catalog (`.car` / `BOMStore`) reader.
//!
//! Parses the big-endian `BOMStore` container (32-byte header, block table,
//! variable table, and `tree` B-trees), walks `FACETKEYS` and `RENDITIONS`,
//! unwraps `CTSI` / `RAWD` raw payloads (PDF, SVG, PNG, JSON, …), converts
//! uncompressed and `LZVN`-compressed `BGRA` bitmap renditions into standard
//! RGBA PNG images, and falls back to exposing BOM variable blocks under
//! `metadata/` when `RENDITIONS` is absent.

use std::borrow::Cow;

use aiden_filetype::FileType;
use aiden_hash::{HashMap, HashSet};

use crate::{
	Entry, EntryKind, Error, Limits, Method, gzip, normalize_path,
	util::{
		check_entry_count, check_entry_size, check_ratio_and_size, check_total_size, max_output_for,
		u16_be, u16_le, u32_be, u32_le,
	},
};

/// 8-byte `BOMStore` magic signature.
const BOM_MAGIC: &[u8; 8] = b"BOMStore";
/// Minimum `BOMStore` header size in bytes.
const BOM_HEADER_SIZE: usize = 32;
/// 4-byte BOM B-tree header signature.
const TREE_MAGIC: &[u8; 4] = b"tree";
/// Maximum B-tree recursion depth to prevent stack overflow on hostile inputs.
const MAX_BTREE_DEPTH: usize = 32;
/// Hard ceiling on BOM block table entries accepted for untrusted archives.
const MAX_BOM_BLOCKS: u32 = 1_048_576;
/// Maximum bitmap dimension converted to PNG (16,384 px per side).
const MAX_PNG_DIM: u32 = 16_384;

/// `CoreUI` rendition attribute identifier for facet ID (`FACETKEYS` join key).
const ATTR_IDENTIFIER: u32 = 17;
/// `CoreUI` rendition attribute identifier for display scale factor (`1`, `2`,
/// `3`).
const ATTR_SCALE: u32 = 12;

/// Returns whether `bytes` begins with a valid `BOMStore` v1 header.
pub fn sniff(bytes: &[u8]) -> bool {
	bytes.len() >= BOM_HEADER_SIZE && bytes.starts_with(BOM_MAGIC) && u32_be(bytes, 8) == Some(1)
}

/// How an indexed `.car` entry's bytes are materialized on read.
#[derive(Clone, Debug)]
enum CarPayload {
	/// Direct byte slice inside the `.car` buffer (raw asset, unwrapped `RAWD`,
	/// metadata block, or compressed blob).
	Slice { offset: usize, len: usize },
	/// Uncompressed `BGRA` pixel buffer wrapped into a valid RGBA PNG on read.
	BgraToPng { offset: usize, len: usize, width: u32, height: u32 },
	/// `LZVN`-compressed `BGRA` pixel buffer decoded and wrapped into a PNG on
	/// read.
	LzvnBgraToPng { offset: usize, len: usize, width: u32, height: u32 },
}

/// Indexed metadata for a single `.car` entry.
#[derive(Clone, Debug)]
struct CarRecord {
	path:       String,
	size:       u64,
	compressed: Option<u64>,
	payload:    CarPayload,
}

/// Opened Apple `CoreUI` Asset Catalog (`.car`) archive.
pub struct CarArchive<'a> {
	bytes:   &'a [u8],
	records: Vec<CarRecord>,
}

/// Zero-copy view of a validated `BOMStore` container's block table.
struct BomView<'a> {
	bytes:        &'a [u8],
	index_offset: usize,
	block_count:  u32,
}

/// Decoded rendition classification produced from one `RENDITIONS` value block.
struct ClassifiedRendition {
	payload:    CarPayload,
	ext:        String,
	method:     Method,
	size:       u64,
	compressed: Option<u64>,
	modified:   Option<i64>,
	csi_name:   Option<String>,
	csi_scale:  u32,
}

impl<'a> BomView<'a> {
	/// Parses the 32-byte `BOMStore` header, validates the block table bounds,
	/// and reads the variable table `(name, block_index)` pairs.
	fn parse(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<(String, u32)>), Error> {
		if bytes.len() < BOM_HEADER_SIZE || !bytes.starts_with(BOM_MAGIC) {
			return Err(Error::Malformed("truncated or invalid BOMStore header".into()));
		}
		let version = u32_be(bytes, 8).unwrap_or(0);
		if version != 1 {
			return Err(Error::Unsupported(format!("BOMStore version {version}")));
		}
		let index_offset = u32_be(bytes, 16).unwrap_or(0) as usize;
		let index_length = u32_be(bytes, 20).unwrap_or(0) as usize;
		let vars_offset = u32_be(bytes, 24).unwrap_or(0) as usize;
		let vars_length = u32_be(bytes, 28).unwrap_or(0) as usize;

		if index_length < 4
			|| index_offset
				.checked_add(index_length)
				.is_none_or(|end| end > bytes.len())
		{
			return Err(Error::Malformed("BOMStore block table out of bounds".into()));
		}
		let block_count = u32_be(bytes, index_offset).unwrap_or(0);
		let max_blocks = limits
			.max_entries
			.saturating_mul(64)
			.clamp(4_096, MAX_BOM_BLOCKS as usize) as u32;
		if block_count > max_blocks {
			return Err(Error::TooLarge(aiden_i18n::tr!(
				"error.too_many_entries",
				limit = max_blocks.to_string()
			)));
		}
		let table_bytes = (block_count as usize)
			.checked_mul(8)
			.and_then(|n| n.checked_add(4))
			.ok_or_else(|| Error::Malformed("BOMStore block table overflow".into()))?;
		if table_bytes > index_length {
			return Err(Error::Malformed("BOMStore block count exceeds table length".into()));
		}

		if vars_length < 4
			|| vars_offset
				.checked_add(vars_length)
				.is_none_or(|end| end > bytes.len())
		{
			return Err(Error::Malformed("BOMStore variable table out of bounds".into()));
		}
		let vars_end = vars_offset + vars_length;
		let var_count = u32_be(bytes, vars_offset).unwrap_or(0) as usize;
		if var_count > vars_length / 5 {
			return Err(Error::Malformed("BOMStore variable count exceeds table length".into()));
		}

		let mut vars = Vec::with_capacity(var_count.min(64));
		let mut pos = vars_offset + 4;
		for _ in 0..var_count {
			let Some(block_idx) = u32_be(bytes, pos) else {
				return Err(Error::Malformed("truncated BOMStore variable entry".into()));
			};
			let Some(&name_len) = bytes.get(pos + 4) else {
				return Err(Error::Malformed("truncated BOMStore variable name length".into()));
			};
			let name_start = pos + 5;
			let name_end = name_start + usize::from(name_len);
			if name_end > vars_end {
				return Err(Error::Malformed("BOMStore variable name extends past table".into()));
			}
			let name = String::from_utf8_lossy(&bytes[name_start..name_end]).into_owned();
			vars.push((name, block_idx));
			pos = name_end;
		}

		Ok((Self { bytes, index_offset, block_count }, vars))
	}

	/// Returns `(offset, length)` inside `self.bytes` for block `idx`.
	fn block_range(&self, idx: u32) -> Result<(usize, usize), Error> {
		if idx == 0 || idx >= self.block_count {
			return Err(Error::Malformed(format!("BOM block index {idx} out of range")));
		}
		let entry_off = self.index_offset + 4 + (idx as usize) * 8;
		let addr = u32_be(self.bytes, entry_off)
			.ok_or_else(|| Error::Malformed("truncated BOM block entry".into()))?
			as usize;
		let len = u32_be(self.bytes, entry_off + 4)
			.ok_or_else(|| Error::Malformed("truncated BOM block length".into()))?
			as usize;
		if len == 0 {
			return Ok((0, 0));
		}
		if addr
			.checked_add(len)
			.is_none_or(|end| end > self.bytes.len())
		{
			return Err(Error::Malformed(format!("BOM block {idx} extends past archive")));
		}
		Ok((addr, len))
	}

	/// Returns the byte slice for block `idx`.
	fn block(&self, idx: u32) -> Result<&'a [u8], Error> {
		let (addr, len) = self.block_range(idx)?;
		Ok(&self.bytes[addr..addr + len])
	}

	/// Walks a BOM `tree` B-tree and collects `(key_block_idx, val_block_idx)`
	/// pairs in sorted key order, enforcing depth, cycle, and item-count bounds.
	fn walk_tree(&self, tree_block_idx: u32, max_items: usize) -> Result<Vec<(u32, u32)>, Error> {
		let tree = self.block(tree_block_idx)?;
		if tree.len() < 20 || &tree[..4] != TREE_MAGIC {
			return Err(Error::Malformed("invalid BOM B-tree header".into()));
		}
		let version = u32_be(tree, 4).unwrap_or(0);
		if version != 1 {
			return Err(Error::Unsupported(format!("BOM B-tree version {version}")));
		}
		let root = u32_be(tree, 8).unwrap_or(0);
		let path_count = u32_be(tree, 16).unwrap_or(0) as usize;
		if root == 0 || path_count == 0 {
			return Ok(Vec::new());
		}
		if path_count > max_items {
			return Err(Error::TooLarge(aiden_i18n::tr!(
				"error.too_many_entries",
				limit = max_items.to_string()
			)));
		}

		let mut out = Vec::with_capacity(path_count.min(1024));
		let mut visited = HashSet::default();
		self.walk_node(root, 0, &mut visited, &mut out, max_items)?;
		Ok(out)
	}

	/// Recursively traverses one `BOMPaths` node (`is_leaf != 0` collects leaf
	/// pairs; `is_leaf == 0` descends through child pointers).
	fn walk_node(
		&self,
		node_idx: u32,
		depth: usize,
		visited: &mut HashSet<u32>,
		out: &mut Vec<(u32, u32)>,
		max_items: usize,
	) -> Result<(), Error> {
		if depth > MAX_BTREE_DEPTH {
			return Err(Error::Malformed("BOM B-tree exceeds nesting depth limit".into()));
		}
		if !visited.insert(node_idx) {
			return Err(Error::Malformed("BOM B-tree contains a cycle".into()));
		}

		let node = self.block(node_idx)?;
		if node.len() < 12 {
			return Err(Error::Malformed("truncated BOM B-tree node".into()));
		}
		let is_leaf = u16_be(node, 0).unwrap_or(0);
		let count = usize::from(u16_be(node, 2).unwrap_or(0));
		let forward = u32_be(node, 4).unwrap_or(0);
		let needed = 12usize
			.checked_add(count.saturating_mul(8))
			.ok_or_else(|| Error::Malformed("BOM B-tree node count overflow".into()))?;
		if needed > node.len() {
			return Err(Error::Malformed("BOM B-tree node entries extend past block".into()));
		}

		if is_leaf != 0 {
			for i in 0..count {
				if out.len() >= max_items {
					return Err(Error::TooLarge(aiden_i18n::tr!(
						"error.too_many_entries",
						limit = max_items.to_string()
					)));
				}
				let base = 12 + i * 8;
				let val_idx = u32_be(node, base).unwrap_or(0);
				let key_idx = u32_be(node, base + 4).unwrap_or(0);
				out.push((key_idx, val_idx));
			}
			// If the root itself is a leaf with a linked sibling chain, follow it.
			if depth == 0 && forward != 0 {
				let mut next = forward;
				while next != 0 {
					if !visited.insert(next) {
						return Err(Error::Malformed("BOM B-tree leaf chain contains a cycle".into()));
					}
					let sib = self.block(next)?;
					if sib.len() < 12 {
						return Err(Error::Malformed("truncated BOM B-tree sibling leaf".into()));
					}
					let sib_count = usize::from(u16_be(sib, 2).unwrap_or(0));
					let sib_next = u32_be(sib, 4).unwrap_or(0);
					let sib_needed = 12 + sib_count * 8;
					if sib_needed > sib.len() {
						return Err(Error::Malformed("BOM B-tree sibling extends past block".into()));
					}
					for i in 0..sib_count {
						if out.len() >= max_items {
							return Err(Error::TooLarge(aiden_i18n::tr!(
								"error.too_many_entries",
								limit = max_items.to_string()
							)));
						}
						let base = 12 + i * 8;
						let val_idx = u32_be(sib, base).unwrap_or(0);
						let key_idx = u32_be(sib, base + 4).unwrap_or(0);
						out.push((key_idx, val_idx));
					}
					next = sib_next;
				}
			}
		} else {
			for i in 0..count {
				let base = 12 + i * 8;
				let child_idx = u32_be(node, base).unwrap_or(0);
				self.walk_node(child_idx, depth + 1, visited, out, max_items)?;
			}
		}
		Ok(())
	}
}

impl<'a> CarArchive<'a> {
	/// Parses an Apple `CoreUI` `.car` / `BOMStore` archive from `bytes`,
	/// enforcing `limits`.
	pub fn open(bytes: &'a [u8], limits: Limits) -> Result<(Self, Vec<Entry>), Error> {
		let (bom, vars) = BomView::parse(bytes, limits)?;

		let find_var = |target: &str| -> Option<u32> {
			vars
				.iter()
				.find(|(name, _)| name == target)
				.map(|(_, idx)| *idx)
		};

		let key_format = find_var("KEYFORMAT")
			.and_then(|idx| bom.block(idx).ok())
			.map_or_default(parse_key_format);

		let facet_map = if let Some(fk_idx) = find_var("FACETKEYS") {
			let max_facets = limits.max_entries.saturating_mul(16).max(4_096);
			parse_facet_keys(&bom, fk_idx, max_facets)?
		} else {
			HashMap::default()
		};

		let mut records = Vec::new();
		let mut entries = Vec::new();
		let mut used_paths = HashSet::default();
		let mut total_size = 0u64;

		if let Some(rend_idx) = find_var("RENDITIONS") {
			let pairs = bom.walk_tree(rend_idx, limits.max_entries)?;
			for (idx, (key_block_idx, val_block_idx)) in pairs.into_iter().enumerate() {
				let key_bytes = bom.block(key_block_idx)?;
				let (val_offset, val_len) = bom.block_range(val_block_idx)?;
				let val_bytes = &bytes[val_offset..val_offset + val_len];

				let (identifier, key_scale) = decode_rendition_key(key_bytes, &key_format);
				let facet_name = identifier
					.and_then(|id| facet_map.get(&id))
					.map(String::as_str);

				let classified = classify_rendition(val_bytes, val_offset);
				let scale = if key_scale > 0 {
					key_scale
				} else {
					classified.csi_scale
				};
				let raw_path = build_rendition_path(
					facet_name,
					classified.csi_name.as_deref(),
					key_bytes,
					idx,
					scale,
					&classified.ext,
				);
				let path = deduplicate_path(raw_path, &mut used_paths);

				check_entry_count(entries.len() + 1, limits)?;
				total_size = total_size.saturating_add(classified.size);
				check_total_size(total_size, limits)?;

				let rec_idx = records.len();
				records.push(CarRecord {
					path:       path.clone(),
					size:       classified.size,
					compressed: classified.compressed,
					payload:    classified.payload,
				});
				entries.push(Entry::new(
					path,
					EntryKind::File,
					classified.size,
					classified.compressed,
					classified.method,
					false,
					classified.modified,
					None,
					rec_idx,
				));
			}
		}

		// Fall back to exposing raw BOM variable blocks when RENDITIONS is
		// absent or empty (e.g. generic BOMStore / macOS installer Bom files).
		if entries.is_empty() {
			for (var_name, block_idx) in vars {
				if block_idx == 0 || block_idx >= bom.block_count {
					continue;
				}
				let (offset, len) = bom.block_range(block_idx)?;
				let clean = sanitize_segment(&var_name);
				let segment = if clean.is_empty() {
					format!("block_{block_idx}")
				} else {
					clean
				};
				let raw_path = normalize_path(&format!("metadata/{segment}"));
				let path = deduplicate_path(raw_path, &mut used_paths);
				let size = len as u64;

				check_entry_count(entries.len() + 1, limits)?;
				total_size = total_size.saturating_add(size);
				check_total_size(total_size, limits)?;

				let rec_idx = records.len();
				records.push(CarRecord {
					path: path.clone(),
					size,
					compressed: Some(size),
					payload: CarPayload::Slice { offset, len },
				});
				entries.push(Entry::new(
					path,
					EntryKind::File,
					size,
					Some(size),
					Method::Bom,
					false,
					None,
					None,
					rec_idx,
				));
			}
		}

		Ok((Self { bytes, records }, entries))
	}

	/// Reads and decodes the entry at `index` under `limits`.
	pub fn read_entry(&self, index: usize, limits: Limits) -> Result<Cow<'a, [u8]>, Error> {
		let rec = self
			.records
			.get(index)
			.ok_or_else(|| Error::Malformed("invalid CAR entry index".into()))?;
		check_entry_size(rec.size, limits, &rec.path)?;
		if let Some(comp) = rec.compressed {
			check_ratio_and_size(comp, rec.size, limits, &rec.path)?;
		}

		match rec.payload {
			CarPayload::Slice { offset, len } => {
				let end = offset
					.checked_add(len)
					.ok_or_else(|| Error::Malformed("CAR slice overflow".into()))?;
				let slice = self
					.bytes
					.get(offset..end)
					.ok_or_else(|| Error::Malformed(format!("truncated CAR entry '{}'", rec.path)))?;
				Ok(Cow::Borrowed(slice))
			},
			CarPayload::BgraToPng { offset, len, width, height } => {
				let end = offset
					.checked_add(len)
					.ok_or_else(|| Error::Malformed("CAR bitmap overflow".into()))?;
				let bgra = self
					.bytes
					.get(offset..end)
					.ok_or_else(|| Error::Malformed(format!("truncated CAR bitmap '{}'", rec.path)))?;
				let png = encode_bgra_png(bgra, width, height, limits, &rec.path)?;
				Ok(Cow::Owned(png))
			},
			CarPayload::LzvnBgraToPng { offset, len, width, height } => {
				let end = offset
					.checked_add(len)
					.ok_or_else(|| Error::Malformed("CAR LZVN bitmap overflow".into()))?;
				let raw = self
					.bytes
					.get(offset..end)
					.ok_or_else(|| Error::Malformed(format!("truncated CAR bitmap '{}'", rec.path)))?;
				let expected_pixels = u64::from(width) * u64::from(height) * 4;
				check_ratio_and_size(len as u64, expected_pixels, limits, &rec.path)?;
				match decode_lzvn(raw, limits, &rec.path) {
					Ok(decoded)
						if (decoded.len() as u64) >= expected_pixels
							&& decoded.len().is_multiple_of(height as usize) =>
					{
						let png = encode_bgra_png(&decoded, width, height, limits, &rec.path)?;
						Ok(Cow::Owned(png))
					},
					Ok(decoded) => Ok(Cow::Owned(decoded)),
					Err(err @ Error::TooLarge(_)) => Err(err),
					Err(_) => Ok(Cow::Borrowed(raw)),
				}
			},
		}
	}
}

/// Parses a `KEYFORMAT` block into its ordered list of `CoreUI` attribute IDs.
fn parse_key_format(block: &[u8]) -> Vec<u32> {
	if block.len() < 12 || (&block[..4] != b"tmfk" && &block[..4] != b"kfmt") {
		return Vec::new();
	}
	let declared = u32_le(block, 8).unwrap_or(0) as usize;
	let count = declared.min((block.len() - 12) / 4);
	block[12..12 + count * 4]
		.as_chunks::<4>()
		.0
		.iter()
		.copied()
		.map(u32::from_le_bytes)
		.collect()
}

/// Walks the `FACETKEYS` B-tree and maps each facet's `Identifier` attribute
/// (`17`) to its UTF-8 facet name.
fn parse_facet_keys(
	bom: &BomView<'_>,
	tree_block_idx: u32,
	max_facets: usize,
) -> Result<HashMap<u16, String>, Error> {
	let pairs = bom.walk_tree(tree_block_idx, max_facets)?;
	let mut map = HashMap::default();
	for (key_idx, val_idx) in pairs {
		let key_bytes = bom.block(key_idx)?;
		let val_bytes = bom.block(val_idx)?;
		let facet_name = trim_nul_utf8(key_bytes);
		if facet_name.is_empty() || val_bytes.len() < 6 {
			continue;
		}
		let attr_count = usize::from(u16_le(val_bytes, 4).unwrap_or(0));
		for i in 0..attr_count {
			let off = 6 + i * 4;
			let Some(attr_id) = u16_le(val_bytes, off) else {
				break;
			};
			let Some(attr_val) = u16_le(val_bytes, off + 2) else {
				break;
			};
			if u32::from(attr_id) == ATTR_IDENTIFIER {
				map.entry(attr_val).or_insert(facet_name);
				break;
			}
		}
	}
	Ok(map)
}

/// Decodes `(identifier, scale)` from a `RENDITIONS` key using `KEYFORMAT`.
fn decode_rendition_key(key_bytes: &[u8], key_format: &[u32]) -> (Option<u16>, u32) {
	let mut identifier = None;
	let mut scale = 0u32;
	let (chunks, _) = key_bytes.as_chunks::<2>();
	for (idx, &pair) in chunks.iter().enumerate() {
		let Some(&attr_id) = key_format.get(idx) else {
			break;
		};
		let val = u16::from_le_bytes(pair);
		if attr_id == ATTR_IDENTIFIER {
			identifier = Some(val);
		} else if attr_id == ATTR_SCALE {
			scale = u32::from(val);
		}
	}
	(identifier, scale)
}

/// Classifies one `RENDITIONS` value block (`CTSI` with `RAWD` / `CELM` or raw
/// embedded data) and returns its extraction recipe.
fn classify_rendition(val: &[u8], val_offset: usize) -> ClassifiedRendition {
	if val.len() >= 180 && (val.starts_with(b"ISTC") || val.starts_with(b"CTSI")) {
		let width = u32_le(val, 12).unwrap_or(0);
		let height = u32_le(val, 16).unwrap_or(0);
		let scale_factor = u32_le(val, 20).unwrap_or(0);
		let csi_scale = if scale_factor >= 100 {
			scale_factor / 100
		} else {
			0
		};
		let pixel_format = [val[24], val[25], val[26], val[27]];
		let modtime = u32_le(val, 32).unwrap_or(0);
		let modified = (modtime != 0).then_some(i64::from(modtime));
		let csi_name = {
			let s = trim_nul_utf8(&val[40..168]);
			(!s.is_empty()).then_some(s)
		};
		let info_list_len = u32_le(val, 168).unwrap_or(0) as usize;
		let bitmap_count = u32_le(val, 172).unwrap_or(0) as usize;

		let data_start = bitmap_count
			.checked_add(1)
			.and_then(|n| n.checked_mul(4))
			.and_then(|n| 176usize.checked_add(n))
			.and_then(|n| n.checked_add(info_list_len));

		if let Some(start) = data_start
			&& bitmap_count > 0
			&& start < val.len()
		{
			let off0 = u32_le(val, 176).unwrap_or(0) as usize;
			let off1 = u32_le(val, 180).unwrap_or(0) as usize;
			let chunk_rel_start = start.saturating_add(off0);
			let chunk_rel_end =
				if off1 > off0 && start.checked_add(off1).is_some_and(|end| end <= val.len()) {
					start + off1
				} else {
					val.len()
				};

			if chunk_rel_start < chunk_rel_end {
				let chunk = &val[chunk_rel_start..chunk_rel_end];

				// RAWD: 12-byte header (4-byte tag + 4-byte flags + 4-byte length)
				// followed by raw asset bytes (PDF, SVG, PNG, JSON, plist, ...).
				if chunk.len() >= 12 && (chunk.starts_with(b"DWAR") || chunk.starts_with(b"RAWD")) {
					let raw_len = (u32_le(chunk, 8).unwrap_or(0) as usize).min(chunk.len() - 12);
					let raw_bytes = &chunk[12..12 + raw_len];
					let ext = detect_extension(raw_bytes, pixel_format, csi_name.as_deref());
					return ClassifiedRendition {
						payload: CarPayload::Slice {
							offset: val_offset + chunk_rel_start + 12,
							len:    raw_len,
						},
						ext,
						method: Method::CoreUi,
						size: raw_len as u64,
						compressed: Some(raw_len as u64),
						modified,
						csi_name,
						csi_scale,
					};
				}

				// CELM: 12-byte header (4-byte tag + 4-byte flags/compression +
				// 4-byte payload length) followed by bitmap pixel data.
				if chunk.len() >= 12 && (chunk.starts_with(b"MLEC") || chunk.starts_with(b"CELM")) {
					let flags = u32_le(chunk, 4).unwrap_or(0);
					let data_len = (u32_le(chunk, 8).unwrap_or(0) as usize).min(chunk.len() - 12);
					let abs_start = val_offset + chunk_rel_start + 12;
					let bgra_fmt = is_bgra_format(pixel_format);
					let valid_dims =
						width > 0 && height > 0 && width <= MAX_PNG_DIM && height <= MAX_PNG_DIM;

					if flags == 0 && bgra_fmt && valid_dims {
						let min_bytes = u64::from(width) * u64::from(height) * 4;
						if (data_len as u64) >= min_bytes && data_len.is_multiple_of(height as usize) {
							return ClassifiedRendition {
								payload: CarPayload::BgraToPng {
									offset: abs_start,
									len: data_len,
									width,
									height,
								},
								ext: String::from("png"),
								method: Method::CoreUi,
								size: min_bytes,
								compressed: Some(data_len as u64),
								modified,
								csi_name,
								csi_scale,
							};
						}
					}

					if flags == 3 && bgra_fmt && valid_dims {
						let expected = u64::from(width) * u64::from(height) * 4;
						return ClassifiedRendition {
							payload: CarPayload::LzvnBgraToPng {
								offset: abs_start,
								len: data_len,
								width,
								height,
							},
							ext: String::from("png"),
							method: Method::Lzvn,
							size: expected,
							compressed: Some(data_len as u64),
							modified,
							csi_name,
							csi_scale,
						};
					}

					let (method, ext) = match flags {
						3 => (Method::Lzvn, String::from("lzvn")),
						4 => (Method::Lzfse, String::from("lzfse")),
						_ => (Method::CoreUi, String::from("bin")),
					};
					return ClassifiedRendition {
						payload: CarPayload::Slice { offset: abs_start, len: data_len },
						ext,
						method,
						size: data_len as u64,
						compressed: Some(data_len as u64),
						modified,
						csi_name,
						csi_scale,
					};
				}

				// Direct embedded file inside the CTSI payload (PDF, PNG, SVG,
				// JPEG, JSON).
				if let Some(ext) = sniff_magic_extension(chunk) {
					return ClassifiedRendition {
						payload: CarPayload::Slice {
							offset: val_offset + chunk_rel_start,
							len:    chunk.len(),
						},
						ext: String::from(ext),
						method: Method::CoreUi,
						size: chunk.len() as u64,
						compressed: Some(chunk.len() as u64),
						modified,
						csi_name,
						csi_scale,
					};
				}
			}
		}

		// Fallback for CTSI records without a bitmap/raw payload (e.g. color or
		// link).
		return ClassifiedRendition {
			payload: CarPayload::Slice { offset: val_offset, len: val.len() },
			ext: String::from("csi"),
			method: Method::CoreUi,
			size: val.len() as u64,
			compressed: Some(val.len() as u64),
			modified,
			csi_name,
			csi_scale,
		};
	}

	// Non-CTSI rendition payload (direct PDF, PNG, SVG, JSON, or raw binary).
	let ext = sniff_magic_extension(val).unwrap_or("bin");
	ClassifiedRendition {
		payload:    CarPayload::Slice { offset: val_offset, len: val.len() },
		ext:        String::from(ext),
		method:     Method::Bom,
		size:       val.len() as u64,
		compressed: Some(val.len() as u64),
		modified:   None,
		csi_name:   None,
		csi_scale:  0,
	}
}

/// Returns whether a 4-byte `CoreUI` pixel format code denotes 32-bit `BGRA`
/// pixels (`'BGRA'` stored little-endian as `ARGB` or ASCII `BGRA`).
const fn is_bgra_format(pixel_format: [u8; 4]) -> bool {
	matches!(&pixel_format, b"ARGB" | b"BGRA")
}

/// Sniffs a file extension from embedded asset magic bytes.
fn sniff_magic_extension(bytes: &[u8]) -> Option<&'static str> {
	if let Some(
		ty @ (FileType::Pdf | FileType::Png | FileType::Jpeg | FileType::Svg | FileType::Xml),
	) = FileType::sniff(bytes)
	{
		return ty.extension();
	}
	let trimmed = bytes.trim_ascii_start();
	if (trimmed.starts_with(b"{") || trimmed.starts_with(b"[")) && std::str::from_utf8(bytes).is_ok()
	{
		return FileType::Json.extension();
	}
	None
}

/// Resolves the best extension for a `RAWD` payload from its bytes, `CoreUI`
/// pixel format code, and `CTSI` name.
fn detect_extension(raw: &[u8], pixel_format: [u8; 4], csi_name: Option<&str>) -> String {
	if let Some(ext) = sniff_magic_extension(raw) {
		return String::from(ext);
	}
	if &pixel_format == b" FDP" || &pixel_format == b"PDF " {
		return String::from("pdf");
	}
	if &pixel_format == b" GVS" || &pixel_format == b"SVG " {
		return String::from("svg");
	}
	if &pixel_format == b"GEPJ" || &pixel_format == b"JPEG" {
		return String::from("jpg");
	}
	if let Some(name) = csi_name
		&& let Some((_, ext)) = name.rsplit_once('.')
		&& !ext.is_empty()
		&& ext.len() <= 8
		&& ext.bytes().all(|b| b.is_ascii_alphanumeric())
	{
		return ext.to_ascii_lowercase();
	}
	String::from("bin")
}

/// Builds a normalized archive path `renditions/<name>[@<scale>x].<ext>`.
fn build_rendition_path(
	facet_name: Option<&str>,
	csi_name: Option<&str>,
	key_bytes: &[u8],
	fallback_index: usize,
	scale: u32,
	ext: &str,
) -> String {
	let raw_base = facet_name
		.filter(|s| !s.is_empty())
		.or_else(|| csi_name.filter(|s| !s.is_empty()))
		.map(sanitize_segment)
		.filter(|s| !s.is_empty())
		.unwrap_or_else(|| format_key_fallback(key_bytes, fallback_index));

	// Strip a redundant extension matching `ext` (or any known image/doc ext)
	// before inserting `@<scale>x` and `.{ext}`.
	let stem = if let Some((head, tail)) = raw_base.rsplit_once('.')
		&& !head.is_empty()
		&& (tail.eq_ignore_ascii_case(ext)
			|| matches!(
				tail.to_ascii_lowercase().as_str(),
				"png" | "pdf" | "svg" | "jpg" | "jpeg" | "json" | "bin" | "csi"
			)) {
		head
	} else {
		raw_base.as_str()
	};

	let scale_suffix = if scale > 1 {
		let tag = format!("@{scale}x");
		if stem.ends_with(&tag) {
			String::new()
		} else {
			tag
		}
	} else {
		String::new()
	};

	normalize_path(&format!("renditions/{stem}{scale_suffix}.{ext}"))
}

/// Formats a hex key fallback when neither `FACETKEYS` nor `CTSI` supplies a
/// rendition name.
fn format_key_fallback(key_bytes: &[u8], fallback_index: usize) -> String {
	if key_bytes.is_empty() || key_bytes.len() > 16 {
		return format!("rendition_{fallback_index}");
	}
	let mut out = String::with_capacity(4 + key_bytes.len() * 2);
	out.push_str("key_");
	for &b in key_bytes {
		const HEX: &[u8; 16] = b"0123456789abcdef";
		out.push(char::from(HEX[usize::from(b >> 4)]));
		out.push(char::from(HEX[usize::from(b & 0x0f)]));
	}
	out
}

/// Ensures every emitted archive path is unique by appending `_2`, `_3`, …
/// before the file extension on collision.
fn deduplicate_path(path: String, used: &mut HashSet<String>) -> String {
	if used.insert(path.clone()) {
		return path;
	}
	let (stem, ext) = match path.rsplit_once('.') {
		Some((head, tail)) if !tail.contains('/') => (head, Some(tail)),
		_ => (path.as_str(), None),
	};
	for n in 2usize.. {
		let candidate = match ext {
			Some(ext) => format!("{stem}_{n}.{ext}"),
			None => format!("{stem}_{n}"),
		};
		if used.insert(candidate.clone()) {
			return candidate;
		}
	}
	unreachable!()
}

/// Encodes uncompressed `BGRA` pixels (`width` x `height`, row stride
/// `bgra.len() / height`) into a standard 8-bit RGBA PNG image.
fn encode_bgra_png(
	bgra: &[u8],
	width: u32,
	height: u32,
	limits: Limits,
	name: &str,
) -> Result<Vec<u8>, Error> {
	let w = width as usize;
	let h = height as usize;
	let row_pixels = w
		.checked_mul(4)
		.ok_or_else(|| Error::Malformed("CAR PNG row width overflow".into()))?;
	let scanline_len = row_pixels
		.checked_add(1)
		.ok_or_else(|| Error::Malformed("CAR PNG scanline overflow".into()))?;
	let raw_len = scanline_len
		.checked_mul(h)
		.ok_or_else(|| Error::Malformed("CAR PNG buffer overflow".into()))?;
	check_entry_size(raw_len as u64, limits, name)?;

	if h == 0 || !bgra.len().is_multiple_of(h) {
		return Err(Error::Malformed("CAR BGRA buffer length does not match height".into()));
	}
	let stride = bgra.len() / h;
	if stride < row_pixels {
		return Err(Error::Malformed("CAR BGRA row stride smaller than width".into()));
	}

	let mut scanlines = Vec::with_capacity(raw_len);
	for row in bgra.chunks_exact(stride).take(h) {
		scanlines.push(0u8); // PNG filter type 0 (None).
		for &[b, g, r, a] in row[..row_pixels].as_chunks::<4>().0 {
			scanlines.extend_from_slice(&[r, g, b, a]);
		}
	}

	let idat = miniz_oxide::deflate::compress_to_vec_zlib(&scanlines, 1);
	let mut png = Vec::with_capacity(8 + 25 + 12 + idat.len() + 12);
	png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

	let mut ihdr = [0u8; 13];
	ihdr[0..4].copy_from_slice(&width.to_be_bytes());
	ihdr[4..8].copy_from_slice(&height.to_be_bytes());
	ihdr[8] = 8; // 8-bit channel depth
	ihdr[9] = 6; // RGBA color type
	write_png_chunk(&mut png, *b"IHDR", &ihdr);
	write_png_chunk(&mut png, *b"IDAT", &idat);
	write_png_chunk(&mut png, *b"IEND", &[]);

	check_entry_size(png.len() as u64, limits, name)?;
	Ok(png)
}

/// Appends one PNG chunk (`length + type + data + CRC-32`).
fn write_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
	out.extend_from_slice(&(data.len() as u32).to_be_bytes());
	let crc_start = out.len();
	out.extend_from_slice(&chunk_type);
	out.extend_from_slice(data);
	let crc = gzip::crc32(&out[crc_start..]);
	out.extend_from_slice(&crc.to_be_bytes());
}

/// Decodes an Apple `LZVN` compressed stream (optionally wrapped in a `bvxn`
/// frame) while strictly enforcing `limits`.
fn decode_lzvn(src: &[u8], limits: Limits, name: &str) -> Result<Vec<u8>, Error> {
	let stream = if src.len() >= 12 && &src[..4] == b"bvxn" {
		let declared_uncomp = u64::from(u32_le(src, 4).unwrap_or(0));
		let comp_size = u32_le(src, 8).unwrap_or(0) as usize;
		check_ratio_and_size(src.len() as u64, declared_uncomp, limits, name)?;
		let end = 12usize
			.checked_add(comp_size)
			.ok_or_else(|| Error::Malformed("LZVN bvxn length overflow".into()))?;
		src.get(12..end)
			.ok_or_else(|| Error::Malformed("truncated LZVN bvxn block".into()))?
	} else {
		src
	};

	let size_cap = limits.max_entry_size.min(limits.max_total_size);
	let cap = max_output_for(src.len() as u64, limits);
	let mut out = Vec::new();
	let mut pos = 0usize;
	let mut prev_d = 0usize;

	let check_growth = |current_len: usize, add: usize| -> Result<(), Error> {
		let next = (current_len as u64).saturating_add(add as u64);
		if next > cap {
			if next > size_cap {
				return Err(Error::TooLarge(aiden_i18n::tr!(
					"error.entry_exceeds_size_limit",
					name = name
				)));
			}
			return Err(Error::TooLarge(aiden_i18n::tr!(
				"error.entry_exceeds_ratio_limit",
				name = name
			)));
		}
		Ok(())
	};

	while pos < stream.len() {
		let op = stream[pos];
		pos += 1;

		let (lit_len, match_len, dist) = match op {
			// End of stream.
			0x06 => break,
			// No-op.
			0x0e | 0x16 => continue,
			// Large literal (`b1 + 16` literal bytes, no match).
			0xe0 => {
				let b1 = *stream
					.get(pos)
					.ok_or_else(|| Error::Malformed("truncated LZVN large literal".into()))?;
				pos += 1;
				(usize::from(b1) + 16, 0, 0)
			},
			// Small literal (`1..=15` literal bytes, no match).
			0xe1..=0xef => (usize::from(op & 0x0f), 0, 0),
			// Large match using previous distance (`b1 + 16` bytes).
			0xf0 => {
				let b1 = *stream
					.get(pos)
					.ok_or_else(|| Error::Malformed("truncated LZVN large match".into()))?;
				pos += 1;
				(0, usize::from(b1) + 16, prev_d)
			},
			// Small match using previous distance (`1..=15` bytes).
			0xf1..=0xff => (0, usize::from(op & 0x0f), prev_d),
			// Medium distance (`101LLMMM` + 2 bytes: L in 0..=3, M in 3..=34, D in
			// 0..=16383).
			0xa0..=0xbf => {
				let b1 = *stream
					.get(pos)
					.ok_or_else(|| Error::Malformed("truncated LZVN medium distance".into()))?;
				let b2 = *stream
					.get(pos + 1)
					.ok_or_else(|| Error::Malformed("truncated LZVN medium distance".into()))?;
				pos += 2;
				let l = usize::from((op >> 3) & 3);
				let m = usize::from(((op & 7) << 2) | (b1 & 3)) + 3;
				let d = usize::from(b1 >> 2) | (usize::from(b2) << 6);
				prev_d = d;
				(l, m, d)
			},
			// Undefined opcodes.
			0x70..=0x7f | 0xd0..=0xdf | 0x1e | 0x26 | 0x2e | 0x36 | 0x3e => {
				return Err(Error::Malformed(format!("invalid LZVN opcode 0x{op:02x}")));
			},
			// Small, previous, and large distance opcodes (`LLMMMDDD`).
			_ => {
				let l = usize::from((op >> 6) & 3);
				let m = usize::from((op >> 3) & 7) + 3;
				let d = match op & 7 {
					0..=5 => {
						let b1 = *stream
							.get(pos)
							.ok_or_else(|| Error::Malformed("truncated LZVN small distance".into()))?;
						pos += 1;
						let d = (usize::from(op & 7) << 8) | usize::from(b1);
						prev_d = d;
						d
					},
					6 => prev_d,
					7 => {
						let b1 = *stream
							.get(pos)
							.ok_or_else(|| Error::Malformed("truncated LZVN large distance".into()))?;
						let b2 = *stream
							.get(pos + 1)
							.ok_or_else(|| Error::Malformed("truncated LZVN large distance".into()))?;
						pos += 2;
						let d = usize::from(u16::from_le_bytes([b1, b2]));
						prev_d = d;
						d
					},
					_ => unreachable!(),
				};
				(l, m, d)
			},
		};

		if lit_len > 0 {
			let end = pos
				.checked_add(lit_len)
				.ok_or_else(|| Error::Malformed("LZVN literal overflow".into()))?;
			let lit = stream
				.get(pos..end)
				.ok_or_else(|| Error::Malformed("truncated LZVN literal bytes".into()))?;
			check_growth(out.len(), lit_len)?;
			out.extend_from_slice(lit);
			pos = end;
		}
		if match_len > 0 {
			if dist == 0 || dist > out.len() {
				return Err(Error::Malformed("invalid LZVN match distance".into()));
			}
			check_growth(out.len(), match_len)?;
			for _ in 0..match_len {
				let byte = out[out.len() - dist];
				out.push(byte);
			}
		}
	}

	Ok(out)
}

/// Decodes a NUL-terminated UTF-8 byte slice and trims whitespace.
fn trim_nul_utf8(bytes: &[u8]) -> String {
	let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
	String::from_utf8_lossy(&bytes[..end]).trim().to_owned()
}

/// Replaces path separators and control characters inside a single path
/// segment.
fn sanitize_segment(name: &str) -> String {
	name
		.trim()
		.chars()
		.map(|c| {
			if matches!(c, '/' | '\\') || c.is_control() {
				'_'
			} else {
				c
			}
		})
		.collect()
}
