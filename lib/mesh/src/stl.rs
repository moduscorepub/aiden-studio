//! STL (stereolithography): ASCII and binary.
//!
//! ASCII: `solid name`, then per facet `facet normal nx ny nz`, `outer loop`,
//! three or more `vertex x y z`, `endloop`, `endfacet`; `endsolid` closes the
//! solid and another may follow. Keywords are case-insensitive and read word
//! by word, so any whitespace and line ending works; a facet with more than
//! three vertices is a polygon (ear-clipped when concave), and exporters that
//! leave out `outer loop`, `endloop` or `endfacet` still read. Every solid of
//! a file with facets gets its own [`Material`] named as written. A streamed
//! prefix ([`Input::Partial`]) shows only facets whose `endfacet` (or the
//! next facet or solid) has arrived.
//!
//! Binary: an 80-byte header, a little-endian `u32` count and 50-byte
//! records (normal, three vertices, `u16` attribute). A file whose length is
//! exactly what its count makes is binary even when the header starts with
//! `solid`, as is one holding bytes text never has. The records the data
//! holds are read whatever the count says (as admesh does); a complete file
//! with fewer records than declared counts the missing ones in
//! [`crate::Stats::skipped`], and [`Error::Truncated`] when not one is whole.
//!
//! Colors in the attribute: Materialise Magics files (`COLOR=` and four
//! bytes RGBA in the header, the object color; optionally `MATERIAL=` and
//! diffuse, specular and ambient RGBA, the diffuse preferred over `COLOR=`)
//! give a facet its own color when bit 15 is clear, red in bits 0–4, green
//! 5–9, blue 10–14; otherwise VisCAM/SolidView facets with bit 15 set carry
//! red in bits 10–14, green 5–9, blue 0–4. Header alpha is not opacity: the
//! spec leaves it open and writers such as MeshLab fill it with text.
//!
//! STL normals are ignored, as slicers do: they are often zero or stale, so
//! facets shade flat from their winding (zero [`Mesh::normals`]). Identical
//! positions (and colors) weld into one vertex. 3D printing is Z-up: +Z
//! becomes +Y, so models stand on the build plate. Degenerate facets and
//! those with non-finite coordinates are skipped and counted.

use std::collections::hash_map::Entry;

use aiden_color::Rgba8;
use aiden_hash::HashMap;
use aiden_math::{DVec3, Vec3};

use crate::{
	Error, Input,
	mesh::{Groups, Material, Mesh, Primitive, Stats},
	polygon::Triangulator,
};

/// Bytes of the binary header before the triangle count.
const HEADER: usize = 80;
/// Where binary records start: after the header and the `u32` count.
const RECORDS: usize = 84;
/// Bytes per binary record.
const RECORD: usize = 50;
/// How much of a file the ASCII test checks for bytes text never has.
const SNIFF: usize = 1024;
/// Bit 15 of a record's attribute: "color valid" to VisCAM/SolidView,
/// "object color" to Magics.
const FLAG: u16 = 0x8000;
/// The color of uncolored vertices.
const WHITE: Rgba8 = Rgba8([255; 4]);

/// Parses STL `bytes`, ASCII or binary.
pub fn parse(bytes: &[u8], input: Input) -> Result<Mesh, Error> {
	if is_text(bytes, input) {
		Ok(ascii(bytes, input))
	} else {
		binary(bytes, input)
	}
}

/// Whether `bytes` are ASCII STL: they open with `solid` (or `facet`, from
/// exporters that drop the header line) and hold no control bytes — unless
/// their length is exactly what the binary count at byte 80 makes, which
/// settles binary however the header begins.
fn is_text(bytes: &[u8], input: Input) -> bool {
	if let Some(&[a, b, c, d]) = bytes.get(HEADER..RECORDS) {
		let count = u64::from(u32::from_le_bytes([a, b, c, d]));
		if bytes.len() as u64 == RECORDS as u64 + count * RECORD as u64 {
			return false;
		}
	}
	let text = bytes
		.strip_prefix(b"\xef\xbb\xbf")
		.unwrap_or(bytes)
		.trim_ascii_start();
	let opens = |word: &[u8]| match text.get(..word.len()) {
		Some(head) => head.eq_ignore_ascii_case(word),
		// A streamed fence that has not reached the whole keyword yet.
		None => input == Input::Partial && word[..text.len()].eq_ignore_ascii_case(text),
	};
	let control =
		|b: u8| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0b | 0x0c)) || b == 0x7f;
	(opens(b"solid") || opens(b"facet"))
		&& !bytes[..bytes.len().min(SNIFF)].iter().any(|&b| control(b))
}

/// Reads ASCII STL.
fn ascii(bytes: &[u8], input: Input) -> Mesh {
	let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let text = match input {
		Input::Complete => bytes,
		// Whole lines only: the last one may be a number still growing.
		Input::Partial => bytes
			.iter()
			.rposition(|&b| b == b'\n' || b == b'\r')
			.map_or_default(|end| &bytes[..end]),
	};
	// An ASCII facet takes about 250 bytes.
	let mut builder = Builder::new(text.len() / 256, false);
	let mut words = Words { text, at: 0 };
	let mut facet = Facet::default();
	let mut solid = Solid::Outside;
	while let Some(word) = words.word() {
		if word.eq_ignore_ascii_case(b"vertex") {
			let corner = [words.number(), words.number(), words.number()];
			match corner {
				[Some(x), Some(y), Some(z)] => facet.corners.push(up(Vec3::new(x, y, z))),
				_ => facet.broken = true,
			}
			facet.open = true;
		} else if word.eq_ignore_ascii_case(b"facet") {
			builder.close(&mut facet, &mut solid);
			facet.open = true;
		} else if word.eq_ignore_ascii_case(b"endfacet") {
			builder.close(&mut facet, &mut solid);
		} else if word.eq_ignore_ascii_case(b"solid") {
			builder.close(&mut facet, &mut solid);
			let name = String::from_utf8_lossy(words.line());
			solid = Solid::Named(name.trim().to_owned());
		} else if word.eq_ignore_ascii_case(b"endsolid") {
			builder.close(&mut facet, &mut solid);
			words.line();
			solid = Solid::Outside;
		}
		// `normal` and its numbers, `outer`, `loop`, `endloop` and anything
		// else draw nothing.
	}
	if input == Input::Complete {
		builder.close(&mut facet, &mut solid);
	}
	builder.finish()
}

/// The words of ASCII STL text.
struct Words<'a> {
	/// The text.
	text: &'a [u8],
	/// Where the next word search starts.
	at:   usize,
}

impl<'a> Words<'a> {
	/// The next whitespace-separated word.
	fn word(&mut self) -> Option<&'a [u8]> {
		let rest = &self.text[self.at..];
		let start = self.at + rest.iter().position(|b| !b.is_ascii_whitespace())?;
		let end = self.text[start..]
			.iter()
			.position(u8::is_ascii_whitespace)
			.map_or(self.text.len(), |n| start + n);
		self.at = end;
		Some(&self.text[start..end])
	}

	/// The next word as a number (non-finite ones too), or None leaving a
	/// word that is not one for the keyword loop.
	fn number(&mut self) -> Option<f32> {
		let at = self.at;
		let value = self
			.word()
			.and_then(|word| std::str::from_utf8(word).ok()?.parse::<f32>().ok());
		if value.is_none() {
			self.at = at;
		}
		value
	}

	/// The rest of the current line (a solid's name).
	fn line(&mut self) -> &'a [u8] {
		let rest = &self.text[self.at..];
		let len = rest
			.iter()
			.position(|&b| b == b'\n' || b == b'\r')
			.unwrap_or(rest.len());
		self.at += len;
		&rest[..len]
	}
}

/// The ASCII facet being read.
#[derive(Default)]
struct Facet {
	/// Its vertices so far, Y-up.
	corners: Vec<Vec3>,
	/// A `facet` or `vertex` opened it.
	open:    bool,
	/// A vertex was not three numbers.
	broken:  bool,
}

/// The ASCII solid facets go to.
enum Solid {
	/// Before any `solid` or after `endsolid`: no material.
	Outside,
	/// Named, before its first facet makes it a material.
	Named(String),
	/// Its material.
	Material(usize),
}

/// Welds vertices and collects triangles.
struct Builder {
	/// Welded positions.
	positions:    Vec<Vec3>,
	/// One per position when `colored`.
	colors:       Vec<Rgba8>,
	/// Vertices carry colors.
	colored:      bool,
	/// Position bits and color → vertex.
	welds:        HashMap<([u32; 3], [u8; 4]), u32>,
	/// Triangles per material.
	groups:       Groups,
	/// Materials (ASCII solids, binary color conventions).
	materials:    Vec<Material>,
	/// Ear-clipping scratch for polygon facets.
	triangulator: Triangulator,
	/// A polygon's triangles, as corner positions.
	triangles:    Vec<u32>,
	/// A polygon's welded corners.
	vertices:     Vec<u32>,
	/// Faces, triangles and skips.
	stats:        Stats,
}

impl Builder {
	/// A builder sized for about `triangles` triangles (a closed mesh has
	/// half as many vertices).
	fn new(triangles: usize, colored: bool) -> Self {
		let vertices = triangles / 2 + 16;
		Self {
			positions: Vec::with_capacity(vertices),
			colors: if colored {
				Vec::with_capacity(vertices)
			} else {
				Vec::new()
			},
			colored,
			welds: HashMap::with_capacity_and_hasher(vertices, Default::default()),
			groups: Groups::default(),
			materials: Vec::new(),
			triangulator: Triangulator::default(),
			triangles: Vec::new(),
			vertices: Vec::new(),
			stats: Stats::default(),
		}
	}

	/// The vertex at `p` with `color`, welded with an identical one; None
	/// past `u32` indices.
	fn vertex(&mut self, p: Vec3, color: Rgba8) -> Option<u32> {
		match self.welds.entry((p.to_array().map(f32::to_bits), color.0)) {
			Entry::Occupied(e) => Some(*e.get()),
			Entry::Vacant(e) => {
				let at = u32::try_from(self.positions.len()).ok()?;
				e.insert(at);
				self.positions.push(p);
				if self.colored {
					self.colors.push(color);
				}
				Some(at)
			},
		}
	}

	/// Adds a triangle facet; skips and counts it when it is degenerate or
	/// not finite.
	fn triangle(&mut self, corners: [Vec3; 3], color: Rgba8, material: Option<usize>) {
		if degenerate(corners) {
			self.stats.skipped += 1;
			return;
		}
		let mut triangle = [0; 3];
		for (slot, corner) in triangle.iter_mut().zip(corners) {
			let Some(at) = self.vertex(corner, color) else {
				self.stats.skipped += 1;
				return;
			};
			*slot = at;
		}
		self
			.groups
			.target_unmapped(Primitive::Triangles, material)
			.extend(triangle);
		self.stats.faces += 1;
		self.stats.triangles += 1;
	}

	/// Adds the ASCII facet read (skipping and counting a broken one) and
	/// starts the next.
	fn close(&mut self, facet: &mut Facet, solid: &mut Solid) {
		if !facet.open {
			return;
		}
		if facet.broken {
			self.stats.skipped += 1;
		} else {
			let material = match solid {
				Solid::Outside => None,
				Solid::Material(at) => Some(*at),
				Solid::Named(name) => {
					let at = self.materials.len();
					self.materials.push(Material::named(std::mem::take(name)));
					*solid = Solid::Material(at);
					Some(at)
				},
			};
			match *facet.corners.as_slice() {
				[a, b, c] => self.triangle([a, b, c], WHITE, material),
				_ => self.polygon(&facet.corners, material),
			}
		}
		facet.corners.clear();
		facet.open = false;
		facet.broken = false;
	}

	/// Adds a facet of any number of corners; skips and counts it when it
	/// has no area or fewer than three corners.
	fn polygon(&mut self, corners: &[Vec3], material: Option<usize>) {
		self.triangles.clear();
		let count = self.triangulator.run(corners, &mut self.triangles);
		if count == 0 {
			self.stats.skipped += 1;
			return;
		}
		self.vertices.clear();
		for &corner in corners {
			let Some(at) = self.vertex(corner, WHITE) else {
				self.stats.skipped += 1;
				return;
			};
			self.vertices.push(at);
		}
		let vertices = &self.vertices;
		self
			.groups
			.target_unmapped(Primitive::Triangles, material)
			.extend(self.triangles.iter().map(|&k| vertices[k as usize]));
		self.stats.faces += 1;
		self.stats.triangles += count;
	}

	/// The mesh: flat shaded (zero normals).
	fn finish(self) -> Mesh {
		let (indices, parts) = self.groups.finish();
		let vertices = self.positions.len();
		Mesh {
			positions: self.positions,
			normals: vec![Vec3::ZERO; vertices],
			colors: self.colored.then_some(self.colors),
			indices,
			parts,
			materials: self.materials,
			stats: Stats { vertices, ..self.stats },
			..Mesh::default()
		}
	}
}

/// Whether the triangle has a non-finite corner or no area.
fn degenerate(corners: [Vec3; 3]) -> bool {
	if corners.iter().any(|c| !c.is_finite()) {
		return true;
	}
	let [a, b, c] = corners.map(DVec3::from);
	(b - a).cross(c - a) == DVec3::ZERO
}

/// A Z-up file point in Y-up model space (+Z → +Y, +Y → −Z: a rotation, so
/// windings keep), negative zeros made positive so equal points weld.
fn up(p: Vec3) -> Vec3 {
	Vec3::new(p.x + 0.0, p.z + 0.0, -p.y + 0.0)
}

/// Reads binary STL.
fn binary(bytes: &[u8], input: Input) -> Result<Mesh, Error> {
	if bytes.is_empty() {
		return Ok(Mesh::default());
	}
	let (Some(header), Some(&[a, b, c, d])) = (bytes.get(..HEADER), bytes.get(HEADER..RECORDS))
	else {
		return match input {
			Input::Complete => Err(Error::Truncated),
			Input::Partial => Ok(Mesh::default()),
		};
	};
	let declared = u32::from_le_bytes([a, b, c, d]) as usize;
	let (records, _) = bytes[RECORDS..].as_chunks::<RECORD>();
	if input == Input::Complete && records.is_empty() && declared > 0 {
		return Err(Error::Truncated);
	}
	let palette = Palette::read(header, records);
	let mut builder = Builder::new(records.len(), palette.colored());
	if let Some(material) = palette.material() {
		builder.materials.push(material);
	}
	for record in records {
		let corners = [12, 24, 36].map(|at| up(point(record, at)));
		let (color, material) = palette.facet(attribute(record));
		builder.triangle(corners, color, material);
	}
	if input == Input::Complete {
		builder.stats.skipped += declared.saturating_sub(records.len());
	}
	Ok(builder.finish())
}

/// The three little-endian floats of `record` at byte `at`.
fn point(record: &[u8; RECORD], at: usize) -> Vec3 {
	let float =
		|o: usize| f32::from_le_bytes([record[o], record[o + 1], record[o + 2], record[o + 3]]);
	Vec3::new(float(at), float(at + 4), float(at + 8))
}

/// A record's attribute.
const fn attribute(record: &[u8; RECORD]) -> u16 {
	u16::from_le_bytes([record[48], record[49]])
}

/// How a binary file colors its facets.
enum Palette {
	/// No colors.
	Plain,
	/// VisCAM/SolidView: facets with bit 15 set carry RGB555, red highest.
	VisCam,
	/// Materialise Magics.
	Magics {
		/// The object color: `MATERIAL=` diffuse, else `COLOR=`.
		object:   [u8; 3],
		/// `MATERIAL=` specular.
		specular: Option<[u8; 3]>,
		/// Some facet has its own color (bit 15 clear).
		own:      bool,
	},
}

impl Palette {
	/// The convention `header` and the records' attributes show.
	fn read(header: &[u8], records: &[[u8; RECORD]]) -> Self {
		let after = |key: &[u8], len: usize| {
			let at = header.windows(key.len()).position(|w| w == key)? + key.len();
			header.get(at..at + len)
		};
		if let Some(color) = after(b"COLOR=", 4) {
			let material = after(b"MATERIAL=", 12);
			let rgb = |b: &[u8]| [b[0], b[1], b[2]];
			Self::Magics {
				object:   rgb(material.unwrap_or(color)),
				specular: material.map(|m| rgb(&m[4..8])),
				own:      records.iter().any(|r| attribute(r) & FLAG == 0),
			}
		} else if records.iter().any(|r| attribute(r) & FLAG != 0) {
			Self::VisCam
		} else {
			Self::Plain
		}
	}

	/// Whether vertices carry colors.
	const fn colored(&self) -> bool {
		matches!(self, Self::VisCam | Self::Magics { own: true, .. })
	}

	/// The material colored facets use (the only one).
	fn material(&self) -> Option<Material> {
		let unit = |c: [u8; 3]| c.map(|v| f32::from(v) / 255.0);
		match *self {
			Self::Plain => None,
			Self::VisCam => {
				let mut m = Material::named(String::from("VisCAM"));
				m.diffuse = Some([1.0; 3]);
				Some(m)
			},
			Self::Magics { object, specular, own } => {
				let name = String::from("Magics");
				let mut m = match specular {
					Some(specular) => {
						let mut m = Material::defined(name);
						m.specular = Some(unit(specular));
						m
					},
					None => Material::named(name),
				};
				m.diffuse = Some(if own { [1.0; 3] } else { unit(object) });
				Some(m)
			},
		}
	}

	/// The vertex color and material of a facet with `attribute`.
	fn facet(&self, attribute: u16) -> (Rgba8, Option<usize>) {
		let five = |v: u16| {
			let v = (v & 31) as u8;
			(v << 3) | (v >> 2)
		};
		match *self {
			Self::Plain => (WHITE, None),
			Self::VisCam if attribute & FLAG != 0 => {
				let rgb = [five(attribute >> 10), five(attribute >> 5), five(attribute)];
				(Rgba8([rgb[0], rgb[1], rgb[2], 255]), Some(0))
			},
			Self::VisCam => (WHITE, None),
			Self::Magics { own: false, .. } => (WHITE, Some(0)),
			Self::Magics { object, .. } if attribute & FLAG != 0 => {
				(Rgba8([object[0], object[1], object[2], 255]), Some(0))
			},
			Self::Magics { .. } => {
				let rgb = [five(attribute), five(attribute >> 5), five(attribute >> 10)];
				(Rgba8([rgb[0], rgb[1], rgb[2], 255]), Some(0))
			},
		}
	}
}

#[cfg(test)]
mod tests;
