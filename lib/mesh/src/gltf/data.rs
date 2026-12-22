//! Buffers, buffer views and accessors: the GLB binary chunk, `data:` URIs
//! and external files ([`Files`]) loaded on first use, meshopt-compressed
//! views decoded on first use, and accessors read into floats or indices
//! with strides, matrix column padding, normalization and sparse
//! substitution. Every range is checked against the bytes there are.

use std::{
	borrow::Cow,
	cell::{Cell, OnceCell, RefCell},
};

use aiden_encoding::{
	data_url::{DataUrl, strip_scheme},
	percent,
};

use super::{
	json::{Accessor, Root},
	meshopt,
};
use crate::{Files, Lookup, resolve};

/// Elements of an accessor read as floats: `width` components each,
/// normalized integers mapped onto 0..=1 or −1..=1.
#[derive(Debug, Default)]
pub struct Values {
	/// The components, element after element.
	pub data:  Vec<f32>,
	/// Components per element.
	pub width: usize,
}

impl Values {
	/// How many elements there are.
	pub fn len(&self) -> usize {
		self.data.len().checked_div(self.width).unwrap_or(0)
	}

	/// Element `i`'s first `N` components; the ones it lacks (and every
	/// one of an element past the end) from `fill`.
	#[inline]
	pub fn get<const N: usize>(&self, i: usize, fill: [f32; N]) -> [f32; N] {
		let mut out = fill;
		if let Some(e) = self.data.get(i * self.width..(i + 1) * self.width) {
			let n = N.min(self.width);
			out[..n].copy_from_slice(&e[..n]);
		}
		out
	}
}

/// The document's binary data, loaded as accessors need it.
pub struct Data<'a> {
	/// The document.
	root:     &'a Root,
	/// The GLB binary chunk.
	bin:      Option<&'a [u8]>,
	/// Files beside the model.
	files:    &'a Files,
	/// Each buffer's bytes once loaded (None: unavailable).
	buffers:  Vec<OnceCell<Option<Cow<'a, [u8]>>>>,
	/// Each meshopt-compressed view's decoded bytes once decoded.
	decoded:  Vec<OnceCell<Option<Vec<u8>>>>,
	/// Files the document needs that `files` does not know yet.
	requires: RefCell<Vec<String>>,
	/// Data that could not be read (missing files, broken ranges).
	skipped:  Cell<usize>,
	/// Most elements an accessor without a buffer view may have: such
	/// accessors cost no bytes, so their size is capped by the input's.
	limit:    usize,
}

impl<'a> Data<'a> {
	/// The data of `root`, with the GLB `bin` chunk and the `files` beside
	/// it; `input` is the size of everything read, for the caps.
	pub fn new(root: &'a Root, bin: Option<&'a [u8]>, files: &'a Files, input: usize) -> Self {
		Self {
			root,
			bin,
			files,
			buffers: root.buffers.iter().map(|_| OnceCell::new()).collect(),
			decoded: root.buffer_views.iter().map(|_| OnceCell::new()).collect(),
			requires: RefCell::new(Vec::new()),
			skipped: Cell::new(0),
			limit: input.saturating_mul(64).max(1 << 16),
		}
	}

	/// The files needed and not known, and how much could not be read.
	pub fn finish(self) -> (Vec<String>, usize) {
		(self.requires.into_inner(), self.skipped.get())
	}

	/// Counts data that could not be read.
	pub fn skip(&self) {
		self.skipped.update(|n| n + 1);
	}

	/// The file `path` (resolved), or None: listed in the requires when
	/// unknown, counted as skipped when absent.
	pub fn file(&self, path: &str) -> Option<&'a [u8]> {
		match self.files.get(path) {
			Lookup::Found(bytes) => Some(bytes),
			Lookup::Absent => {
				self.skip();
				None
			},
			Lookup::Unknown => {
				let mut requires = self.requires.borrow_mut();
				if !requires.iter().any(|p| p == path) {
					requires.push(path.to_owned());
				}
				None
			},
		}
	}

	/// Buffer `index`'s bytes.
	fn buffer(&self, index: usize) -> Option<&[u8]> {
		self
			.buffers
			.get(index)?
			.get_or_init(|| self.load_buffer(index))
			.as_deref()
	}

	/// Loads buffer `index`: the GLB chunk, a data URI or a file.
	fn load_buffer(&self, index: usize) -> Option<Cow<'a, [u8]>> {
		let buffer = self.root.buffers.get(index)?;
		match &buffer.uri {
			// No URI: the GLB chunk for the first buffer; otherwise a
			// placeholder (meshopt fallback) with nothing in it.
			None => (index == 0)
				.then_some(self.bin)
				.flatten()
				.map(Cow::Borrowed),
			Some(uri) => match Uri::new(uri) {
				Uri::Data { bytes, .. } => Some(Cow::Owned(bytes)),
				Uri::Broken => {
					self.skip();
					None
				},
				Uri::Path(path) => self.file(&path).map(Cow::Borrowed),
			},
		}
	}

	/// Buffer view `index`'s bytes (decoded when meshopt-compressed).
	pub fn view(&self, index: usize) -> Option<&[u8]> {
		let view = self.root.buffer_views.get(index)?;
		let compressed = view
			.extensions
			.khr_meshopt
			.as_ref()
			.or(view.extensions.ext_meshopt.as_ref());
		if let Some(meshopt) = compressed {
			let decoded = self.decoded[index].get_or_init(|| {
				let source = self.buffer(meshopt.buffer)?;
				let end = meshopt.byte_offset.checked_add(meshopt.byte_length)?;
				let data = source.get(meshopt.byte_offset..end)?;
				let decoded = decode_meshopt(data, meshopt);
				if decoded.is_none() {
					tracing::debug!(view = index, "glTF meshopt buffer view does not decode");
					self.skip();
				}
				decoded
			});
			if let Some(decoded) = decoded {
				return Some(decoded);
			}
		}
		let buffer = self.buffer(view.buffer)?;
		let end = view.byte_offset.checked_add(view.byte_length)?;
		let bytes = buffer.get(view.byte_offset..end);
		if bytes.is_none() {
			self.skip();
		}
		bytes
	}

	/// Accessor `index` as floats.
	pub fn floats(&self, index: usize) -> Option<Values> {
		let accessor = self.root.accessors.get(index)?;
		let normalized = accessor.normalized;
		let (data, width) = match accessor.component_type {
			5120 => self.read(accessor, |b| {
				let v = f32::from(b[0] as i8);
				if normalized { (v / 127.0).max(-1.0) } else { v }
			}),
			5121 => self.read(accessor, |b| {
				let v = f32::from(b[0]);
				if normalized { v / 255.0 } else { v }
			}),
			5122 => self.read(accessor, |b| {
				let v = f32::from(i16::from_le_bytes([b[0], b[1]]));
				if normalized {
					(v / 32767.0).max(-1.0)
				} else {
					v
				}
			}),
			5123 => self.read(accessor, |b| {
				let v = f32::from(u16::from_le_bytes([b[0], b[1]]));
				if normalized { v / 65535.0 } else { v }
			}),
			5125 => self.read(accessor, |b| {
				let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
				if normalized {
					(f64::from(v) / f64::from(u32::MAX)) as f32
				} else {
					v as f32
				}
			}),
			5126 => self.read(accessor, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])),
			_ => None,
		}?;
		Some(Values { data, width })
	}

	/// Accessor `index` as unsigned integers (indices), one per component.
	pub fn integers(&self, index: usize) -> Option<Vec<u32>> {
		let accessor = self.root.accessors.get(index)?;
		let (data, _) = match accessor.component_type {
			5120 | 5121 => self.read(accessor, |b| u32::from(b[0])),
			5122 | 5123 => self.read(accessor, |b| u32::from(u16::from_le_bytes([b[0], b[1]]))),
			5125 => self.read(accessor, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])),
			5126 => self.read(accessor, |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u32),
			_ => None,
		}?;
		Some(data)
	}

	/// Reads `accessor`'s elements with `convert` per component: the dense
	/// elements its view holds (zeros without one), then the sparse ones.
	fn read<T: Copy + Default>(
		&self,
		accessor: &Accessor,
		convert: impl Fn(&[u8]) -> T,
	) -> Option<(Vec<T>, usize)> {
		let layout = Layout::new(accessor.component_type, &accessor.kind)?;
		let width = layout.width;
		let dense = match accessor.buffer_view {
			Some(view) => {
				let bytes = self.view(view)?;
				let stride = self
					.root
					.buffer_views
					.get(view)
					.and_then(|v| v.byte_stride)
					.filter(|&s| s >= layout.size)
					.unwrap_or(layout.size);
				let bytes = bytes.get(accessor.byte_offset..).unwrap_or_default();
				let fits = if bytes.len() < layout.size {
					0
				} else {
					(bytes.len() - layout.size) / stride + 1
				};
				if fits < accessor.count {
					tracing::debug!(fits, count = accessor.count, "glTF accessor runs past its view");
					self.skip();
				}
				Some((bytes, stride, fits.min(accessor.count)))
			},
			None => None,
		};
		let count = dense.map_or_else(|| accessor.count.min(self.limit), |(_, _, n)| n);
		let mut out = vec![T::default(); count * width];
		if let Some((bytes, stride, n)) = dense {
			let offsets = &layout.offsets[..width];
			let size = layout.component;
			for (e, element) in out.chunks_exact_mut(width).take(n).enumerate() {
				let base = e * stride;
				for (slot, &offset) in element.iter_mut().zip(offsets) {
					let at = base + offset;
					*slot = convert(&bytes[at..at + size]);
				}
			}
		}
		if let Some(sparse) = &accessor.sparse {
			self.sparse(sparse, &layout, &mut out, &convert);
		}
		Some((out, width))
	}

	/// Substitutes `sparse`'s values into `out`.
	fn sparse<T: Copy>(
		&self,
		sparse: &super::json::Sparse,
		layout: &Layout,
		out: &mut [T],
		convert: &impl Fn(&[u8]) -> T,
	) {
		let width = layout.width;
		let count = out.len() / width.max(1);
		let indices = self
			.view(sparse.indices.buffer_view)
			.and_then(|bytes| bytes.get(sparse.indices.byte_offset..));
		let values = self
			.view(sparse.values.buffer_view)
			.and_then(|bytes| bytes.get(sparse.values.byte_offset..));
		let (Some(indices), Some(values)) = (indices, values) else {
			self.skip();
			return;
		};
		let index_size = match sparse.indices.component_type {
			5121 => 1,
			5123 => 2,
			5125 => 4,
			_ => {
				self.skip();
				return;
			},
		};
		for k in 0..sparse.count {
			let Some(index) = indices.get(k * index_size..(k + 1) * index_size) else {
				self.skip();
				return;
			};
			let index = match *index {
				[a] => usize::from(a),
				[a, b] => usize::from(u16::from_le_bytes([a, b])),
				[a, b, c, d] => u32::from_le_bytes([a, b, c, d]) as usize,
				_ => return,
			};
			let Some(value) = values.get(k * layout.size..(k + 1) * layout.size) else {
				self.skip();
				return;
			};
			if index >= count {
				self.skip();
				continue;
			}
			for (j, &offset) in layout.offsets[..width].iter().enumerate() {
				out[index * width + j] = convert(&value[offset..offset + layout.component]);
			}
		}
	}
}

/// Where each component of an element sits.
struct Layout {
	/// Bytes per component.
	component: usize,
	/// Components per element.
	width:     usize,
	/// Bytes per element (matrix columns padded to 4 bytes).
	size:      usize,
	/// Byte offset of each component in the element (column-major for
	/// matrices).
	offsets:   [usize; 16],
}

impl Layout {
	/// The layout of `kind` elements of `component_type`; None for unknown
	/// ones.
	fn new(component_type: u32, kind: &str) -> Option<Self> {
		let component: usize = match component_type {
			5120 | 5121 => 1,
			5122 | 5123 => 2,
			5125 | 5126 => 4,
			_ => return None,
		};
		let (rows, columns): (usize, usize) = match kind {
			"SCALAR" => (1, 1),
			"VEC2" => (2, 1),
			"VEC3" => (3, 1),
			"VEC4" => (4, 1),
			"MAT2" => (2, 2),
			"MAT3" => (3, 3),
			"MAT4" => (4, 4),
			_ => return None,
		};
		// Matrix columns start on 4-byte boundaries.
		let column = if columns > 1 {
			(rows * component).next_multiple_of(4)
		} else {
			rows * component
		};
		let mut offsets = [0; 16];
		for c in 0..columns {
			for r in 0..rows {
				offsets[c * rows + r] = c * column + r * component;
			}
		}
		Some(Self { component, width: rows * columns, size: columns * column, offsets })
	}
}

/// Decodes a meshopt-compressed view's `data` into its uncompressed bytes.
fn decode_meshopt(data: &[u8], meshopt: &super::json::Meshopt) -> Option<Vec<u8>> {
	let (count, stride) = (meshopt.count, meshopt.byte_stride);
	match meshopt.mode.as_str() {
		"ATTRIBUTES" => {
			let mut out = meshopt::attributes(data, count, stride)?;
			match meshopt.filter.as_deref().unwrap_or("NONE") {
				"NONE" => {},
				name => {
					if !meshopt::Filter::from_name(name)?.apply(&mut out, stride) {
						return None;
					}
				},
			}
			Some(out)
		},
		mode @ ("TRIANGLES" | "INDICES") => {
			let indices = if mode == "TRIANGLES" {
				meshopt::triangles(data, count)?
			} else {
				meshopt::indices(data, count)?
			};
			match stride {
				2 => Some(
					indices
						.iter()
						.flat_map(|&i| (i as u16).to_le_bytes())
						.collect(),
				),
				4 => Some(indices.iter().flat_map(|&i| i.to_le_bytes()).collect()),
				_ => None,
			}
		},
		_ => None,
	}
}

/// What a buffer or image `uri` names.
pub enum Uri {
	/// A `data:` URI's media type and bytes.
	Data {
		/// The media type (`image/png`); `text/plain` if the URL omits it.
		media: String,
		/// The decoded payload.
		bytes: Vec<u8>,
	},
	/// A `data:` URI that does not decode.
	Broken,
	/// A file: the path relative to the model's folder, percent-decoded
	/// and [`resolve`]d.
	Path(String),
}

impl Uri {
	/// What `uri` names.
	pub fn new(uri: &str) -> Self {
		if strip_scheme(uri).is_none() {
			return Self::Path(resolve("", &percent::decode_str_lossy(uri)));
		}
		let Some(data) = DataUrl::parse(uri) else {
			return Self::Broken;
		};
		match data.decode() {
			Ok(bytes) => Self::Data { media: data.media_type().to_owned(), bytes: bytes.into_owned() },
			Err(_) => Self::Broken,
		}
	}
}
