//! Wavefront OBJ and MTL statements.
//!
//! Lines are split at the byte level (`\n`, `\r\n`, `\` continuations,
//! comments from a `#` at the start of a word outside double quotes); numbers
//! parse from slices, so a line costs no allocation. ZBrush `#MRGB` polypaint
//! records are read before comments are dropped. Faces triangulate with
//! [`Triangulator`] (concave ones ear-clipped). Corners de-index into
//! vertices keyed by (v, vt, vn, smoothing group when there is no vn). MTL
//! statements are read by one [`MtlReader`] both inline (a fence carrying
//! its own colors) and for [`crate::Mesh::apply_library`].

use aiden_color::Rgba8;
use aiden_hash::HashMap;
use aiden_math::{Vec2, Vec3};

use crate::{
	Input,
	mesh::{Groups, Map, Material, Mesh, Primitive, Wrap, accumulate_normals, unit},
	polygon::Triangulator,
};

/// The UTF-8 byte order mark some exporters write first.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Opaque white: vertices without a color.
const WHITE: Rgba8 = Rgba8::new(255, 255, 255, 255);

/// "No such attribute" in a corner key.
const NONE: u32 = u32::MAX;

/// OBJ statements that carry nothing this crate draws (groups, object names,
/// free-form geometry); read silently rather than counted as skipped.
const IGNORED: &[&[u8]] = &[
	b"o",
	b"g",
	b"vp",
	b"mg",
	b"lod",
	b"usemap",
	b"maplib",
	b"shadow_obj",
	b"trace_obj",
	b"ctech",
	b"stech",
	b"bevel",
	b"c_interp",
	b"d_interp",
	b"cstype",
	b"deg",
	b"bmat",
	b"step",
	b"curv",
	b"curv2",
	b"surf",
	b"parm",
	b"trim",
	b"hole",
	b"scrv",
	b"sp",
	b"end",
	b"con",
	b"call",
	b"csh",
];

/// Keywords an open `newmtl` block accepts: the MTL statements, read or
/// recognized as carrying nothing this crate draws. Anything else is counted
/// as skipped like in plain OBJ.
const MTL_KEYWORDS: &[&[u8]] = &[
	b"Ka",
	b"Kd",
	b"Ks",
	b"Ke",
	b"Km",
	b"Tf",
	b"Ns",
	b"Ni",
	b"d",
	b"Tr",
	b"illum",
	b"sharpness",
	b"map_Ka",
	b"map_Kd",
	b"map_Ks",
	b"map_Ns",
	b"map_d",
	b"map_Tr",
	b"map_Ke",
	b"map_aat",
	b"map_bump",
	b"map_Bump",
	b"bump",
	b"disp",
	b"decal",
	b"refl",
	b"norm",
	b"map_norm",
	b"Pr",
	b"Pm",
	b"Ps",
	b"Pc",
	b"Pcr",
	b"aniso",
	b"anisor",
	b"map_Pr",
	b"map_Pm",
	b"map_Ps",
	b"map_Pc",
	b"map_RMA",
	b"map_ORM",
];

/// Parses OBJ `bytes`; a partial input ignores its unterminated last line.
pub fn parse(bytes: &[u8], input: Input) -> Mesh {
	let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
	let body = match input {
		Input::Complete => bytes,
		Input::Partial => match bytes.iter().rposition(|&b| b == b'\n') {
			Some(end) => &bytes[..=end],
			None => &[],
		},
	};
	let mut parser = Parser::default();
	for_each_line(body, input == Input::Partial, |line| parser.statement(line));
	parser.finish()
}

/// The material definitions in MTL `bytes`, first definition of a name only.
pub fn read_library(bytes: &[u8]) -> Vec<Material> {
	let bytes = bytes.strip_prefix(BOM).unwrap_or(bytes);
	let mut reader = MtlReader::default();
	for_each_line(bytes, false, |line| {
		let line = uncomment(line);
		let (keyword, rest) = split_token(line);
		if !keyword.is_empty() {
			reader.statement(keyword, rest);
		}
	});
	reader.finish()
}

/// Calls `f` with every logical line of `bytes`: `\r\n` ends a line like
/// `\n`, and a line ending in `\` continues on the next. A continuation still
/// open at the end is dropped when `drop_open` (a partial input), else read.
fn for_each_line(bytes: &[u8], drop_open: bool, mut f: impl FnMut(&[u8])) {
	let mut joined: Vec<u8> = Vec::new();
	let mut rest = bytes;
	while !rest.is_empty() {
		let (line, next) = match rest.iter().position(|&b| b == b'\n') {
			Some(i) => (&rest[..i], &rest[i + 1..]),
			None => (rest, &[][..]),
		};
		rest = next;
		let line = line.strip_suffix(b"\r").unwrap_or(line);
		if let Some(head) = line.strip_suffix(b"\\") {
			joined.extend_from_slice(head);
			joined.push(b' ');
			continue;
		}
		if joined.is_empty() {
			f(line);
		} else {
			joined.extend_from_slice(line);
			f(&joined);
			joined.clear();
		}
	}
	if !joined.is_empty() && !drop_open {
		f(&joined);
	}
}

/// `line` without its comment: from a `#` that starts a word outside double
/// quotes (so a `#` inside a name or quoted path stays).
fn uncomment(line: &[u8]) -> &[u8] {
	let mut prev_space = true;
	let mut quoted = false;
	for (i, &b) in line.iter().enumerate() {
		if b == b'"' {
			quoted = !quoted;
		} else if b == b'#' && prev_space && !quoted {
			return &line[..i];
		}
		prev_space = b.is_ascii_whitespace();
	}
	line
}

/// A double-quoted string at the start of `s` (leading whitespace skipped):
/// its inside and what follows the closing quote; an unterminated quote
/// takes the rest. None when `s` does not start with a quote. Backslashes
/// are not escapes (Windows paths).
fn quoted(s: &[u8]) -> Option<(&[u8], &[u8])> {
	let s = s.trim_ascii_start().strip_prefix(b"\"")?;
	Some(match s.iter().position(|&b| b == b'"') {
		Some(end) => (&s[..end], &s[end + 1..]),
		None => (s, &[][..]),
	})
}

/// A path argument: the quoted string when `s` starts with a quote, else
/// the trimmed rest (spaces kept).
fn path(s: &[u8]) -> &[u8] {
	quoted(s).map_or_else(|| s.trim_ascii(), |(inside, _)| inside)
}

/// The first whitespace-separated word of `s` and what follows it.
pub fn split_token(s: &[u8]) -> (&[u8], &[u8]) {
	let s = s.trim_ascii_start();
	let end = s
		.iter()
		.position(u8::is_ascii_whitespace)
		.unwrap_or(s.len());
	s.split_at(end)
}

/// The whitespace-separated words of `s`.
fn tokens(s: &[u8]) -> impl Iterator<Item = &[u8]> {
	s.split(u8::is_ascii_whitespace).filter(|t| !t.is_empty())
}

/// A finite float, or None.
fn float(token: &[u8]) -> Option<f32> {
	let value: f32 = std::str::from_utf8(token).ok()?.parse().ok()?;
	value.is_finite().then_some(value)
}

/// A decimal integer with an optional sign.
fn int(token: &[u8]) -> Option<i64> {
	let (negative, digits) = match token.split_first() {
		Some((b'-', rest)) => (true, rest),
		Some((b'+', rest)) => (false, rest),
		_ => (false, token),
	};
	if digits.is_empty() || digits.len() > 18 {
		return None;
	}
	let mut value: i64 = 0;
	for &d in digits {
		if !d.is_ascii_digit() {
			return None;
		}
		value = value * 10 + i64::from(d - b'0');
	}
	Some(if negative { -value } else { value })
}

/// The 0-based element an OBJ index names among `count` defined so far:
/// 1-based when positive, relative to the end when negative.
fn resolve(token: &[u8], count: usize) -> Option<u32> {
	let i = int(token)?;
	let index = match i.cmp(&0) {
		std::cmp::Ordering::Greater => usize::try_from(i - 1).ok()?,
		std::cmp::Ordering::Less => count.checked_sub(usize::try_from(-i).ok()?)?,
		std::cmp::Ordering::Equal => return None,
	};
	(index < count).then(|| u32::try_from(index).ok()).flatten()
}

/// Up to `N` floats from `rest`; None when a word is not a number.
fn floats<const N: usize>(rest: &[u8]) -> Option<([f32; N], usize)> {
	let mut out = [0.0; N];
	let mut n = 0;
	for token in tokens(rest) {
		if n == N {
			break;
		}
		out[n] = float(token)?;
		n += 1;
	}
	Some((out, n))
}

/// Two hex digits (already checked) as a byte.
fn hex(pair: &[u8]) -> u8 {
	pair.iter().fold(0, |byte, &digit| {
		let nibble = match digit {
			b'0'..=b'9' => digit - b'0',
			b'a'..=b'f' => digit - b'a' + 10,
			b'A'..=b'F' => digit - b'A' + 10,
			_ => 0,
		};
		(byte << 4) | nibble
	})
}

/// A 0..=1 color channel as a byte.
fn channel(v: f32) -> u8 {
	(v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// The words of a statement's argument as one name (`usemtl`, `newmtl`,
/// `mtllib`): the rest of the line, trimmed, decoded leniently.
fn name(rest: &[u8]) -> std::borrow::Cow<'_, str> {
	String::from_utf8_lossy(rest.trim_ascii())
}

/// OBJ parse state: the indexed attribute pools, the de-indexed output
/// vertices and the current statement context.
#[derive(Default)]
struct Parser {
	/// `v` positions; a malformed `v` keeps its slot as NaN so later indices
	/// stay right, and primitives naming it are skipped.
	positions:    Vec<Vec3>,
	/// Colors by position index (`v x y z r g b` or `#MRGB`), empty until the
	/// first; positions past its end are white.
	colors:       Vec<Rgba8>,
	/// The position the next `#MRGB` color belongs to.
	painted:      usize,
	/// `vt` coordinates.
	texcoords:    Vec<Vec2>,
	/// `vn` normals, unit length (or zero).
	normals:      Vec<Vec3>,
	/// Output vertex per corner key [v, vt, vn, smoothing group].
	corners:      HashMap<[u32; 4], u32>,
	/// Output positions.
	out_pos:      Vec<Vec3>,
	/// Output normals.
	out_normal:   Vec<Vec3>,
	/// Output colors (white where the position has none).
	out_color:    Vec<Rgba8>,
	/// Output uvs (zero where the corner has none).
	out_uv:       Vec<Vec2>,
	/// Per output vertex: its slot in the smoothing accumulator, or [`NONE`].
	out_smooth:   Vec<u32>,
	/// Whether any output vertex has a `vt`.
	any_uv:       bool,
	/// Smoothing accumulator slot per (v, group).
	smooth_ids:   HashMap<[u32; 2], u32>,
	/// The current smoothing group (0: off).
	smoothing:    u32,
	/// Index runs per (primitive, material).
	groups:       Groups,
	/// Materials in first-use order.
	materials:    Vec<Material>,
	/// Material index by name.
	material_id:  HashMap<String, usize>,
	/// The material `usemtl` selected.
	material:     Option<usize>,
	/// `mtllib` names.
	libraries:    Vec<String>,
	/// Inline `newmtl` blocks.
	mtl:          MtlReader,
	/// Resolved corners of the statement being read: [v, vt, vn].
	scratch:      Vec<[u32; 3]>,
	/// Output vertices of `scratch`.
	ids:          Vec<u32>,
	/// Positions of the face being triangulated.
	polygon:      Vec<Vec3>,
	/// Its triangles, as corner positions.
	triangles_of: Vec<u32>,
	/// Face triangulation scratch.
	triangulator: Triangulator,
	/// The synthetic white material a bare `usemtl` selects, once used.
	white:        Option<usize>,
	/// Faces read.
	faces:        usize,
	/// Triangles emitted.
	triangles:    usize,
	/// Segments emitted.
	lines:        usize,
	/// Points emitted.
	points:       usize,
	/// Statements skipped.
	skipped:      usize,
}

impl Parser {
	/// Reads one logical line.
	fn statement(&mut self, line: &[u8]) {
		if let Some(record) = line.trim_ascii_start().strip_prefix(b"#MRGB") {
			if !self.polypaint(record) {
				self.skipped += 1;
			}
			return;
		}
		let line = uncomment(line);
		let (keyword, rest) = split_token(line);
		let ok = match keyword {
			b"" => true,
			b"v" => self.vertex(rest),
			b"vt" => self.texcoord(rest),
			b"vn" => self.normal(rest),
			b"f" | b"fo" => self.face(rest),
			b"l" => self.polyline(rest),
			b"p" => self.point(rest),
			b"s" => self.smoothing(rest),
			b"usemtl" => self.use_material(rest),
			b"mtllib" => self.library(rest),
			_ if IGNORED.contains(&keyword) => true,
			_ => self.mtl.statement(keyword, rest),
		};
		if !ok {
			self.skipped += 1;
		}
	}

	/// `v x y z [w]` or `v x y z r g b`. A malformed or non-finite position
	/// still takes its index (marked invalid) so later faces keep naming the
	/// right vertices; a malformed color part keeps the position.
	fn vertex(&mut self, rest: &[u8]) -> bool {
		let index = self.positions.len();
		let mut tail = rest;
		let mut xyz = [0.0; 3];
		for c in &mut xyz {
			let (word, after) = split_token(tail);
			tail = after;
			let Some(value) = float(word) else {
				self.positions.push(Vec3::splat(f32::NAN));
				return false;
			};
			*c = value;
		}
		self.positions.push(Vec3::from(xyz));
		let Some(([r, g, b, _], n)) = floats::<4>(tail) else {
			return false;
		};
		if n >= 3 {
			self.set_color(index, Rgba8::new(channel(r), channel(g), channel(b), 255));
		}
		true
	}

	/// Colors position `index`.
	fn set_color(&mut self, index: usize, color: Rgba8) {
		if self.colors.len() <= index {
			self.colors.resize(index + 1, WHITE);
		}
		self.colors[index] = color;
	}

	/// A ZBrush polypaint record `#MRGB MMRRGGBB…`: colors for the next
	/// positions in order (the mask byte is not alpha). False (nothing
	/// colored) when a group is malformed.
	fn polypaint(&mut self, record: &[u8]) -> bool {
		let well_formed =
			tokens(record).all(|t| t.len().is_multiple_of(8) && t.iter().all(u8::is_ascii_hexdigit));
		if !well_formed || tokens(record).next().is_none() {
			return false;
		}
		for group in tokens(record).flat_map(|t| t.as_chunks::<8>().0) {
			let color = Rgba8::new(hex(&group[2..4]), hex(&group[4..6]), hex(&group[6..8]), 255);
			self.set_color(self.painted, color);
			self.painted += 1;
		}
		true
	}

	/// `vt u [v [w]]`.
	fn texcoord(&mut self, rest: &[u8]) -> bool {
		let parsed = floats::<2>(rest).filter(|&(_, n)| n >= 1);
		self
			.texcoords
			.push(parsed.map_or_default(|(uv, _)| Vec2::from(uv)));
		parsed.is_some()
	}

	/// `vn x y z`.
	fn normal(&mut self, rest: &[u8]) -> bool {
		let parsed = floats::<3>(rest).filter(|&(_, n)| n == 3);
		self
			.normals
			.push(parsed.map_or_default(|(n, _)| unit(Vec3::from(n))));
		parsed.is_some()
	}

	/// `s 1` / `s off` / `s 0`.
	fn smoothing(&mut self, rest: &[u8]) -> bool {
		let (token, _) = split_token(rest);
		if token.eq_ignore_ascii_case(b"off") {
			self.smoothing = 0;
			return true;
		}
		match int(token).and_then(|g| u32::try_from(g).ok()) {
			Some(group) if group != NONE => {
				self.smoothing = group;
				true
			},
			_ => false,
		}
	}

	/// Resolves every corner word of `rest` into `scratch`; false when one
	/// names something not defined (yet), an invalid position, or is
	/// malformed. `allow_normal`: faces take `v/vt/vn`, lines and points
	/// `v/vt`.
	fn resolve_corners(&mut self, rest: &[u8], allow_normal: bool) -> bool {
		self.scratch.clear();
		for token in tokens(rest) {
			let mut parts = token.split(|&b| b == b'/');
			let Some(v) = parts.next().and_then(|t| resolve(t, self.positions.len())) else {
				return false;
			};
			if self.positions[v as usize][0].is_nan() {
				return false;
			}
			let vt = match parts.next() {
				None | Some(b"") => NONE,
				Some(t) => match resolve(t, self.texcoords.len()) {
					Some(i) => i,
					None => return false,
				},
			};
			let vn = match parts.next() {
				None | Some(b"") => NONE,
				Some(_) if !allow_normal => return false,
				Some(t) => match resolve(t, self.normals.len()) {
					Some(i) => i,
					None => return false,
				},
			};
			if parts.next().is_some() {
				return false;
			}
			self.scratch.push([v, vt, vn]);
		}
		true
	}

	/// The output vertex of a corner, created on first use. `group` is the
	/// smoothing group (only meaningful without a normal).
	fn corner(&mut self, [v, vt, vn]: [u32; 3], group: u32) -> u32 {
		let group = if vn == NONE { group } else { 0 };
		let next = self.out_pos.len() as u32;
		let id = *self.corners.entry([v, vt, vn, group]).or_insert(next);
		if id != next {
			return id;
		}
		self.out_pos.push(self.positions[v as usize]);
		self.out_normal.push(if vn == NONE {
			Vec3::ZERO
		} else {
			self.normals[vn as usize]
		});
		self
			.out_color
			.push(self.colors.get(v as usize).copied().unwrap_or(WHITE));
		if vt == NONE {
			self.out_uv.push(Vec2::ZERO);
		} else {
			self.any_uv = true;
			self.out_uv.push(self.texcoords[vt as usize]);
		}
		let slot = if vn == NONE && group != 0 {
			let fresh = self.smooth_ids.len() as u32;
			*self.smooth_ids.entry([v, group]).or_insert(fresh)
		} else {
			NONE
		};
		self.out_smooth.push(slot);
		id
	}

	/// The output vertices of the corners in `scratch`, into `ids`.
	fn emit_corners(&mut self, group: u32) {
		let scratch = std::mem::take(&mut self.scratch);
		let mut ids = std::mem::take(&mut self.ids);
		ids.clear();
		for &c in &scratch {
			ids.push(self.corner(c, group));
		}
		self.scratch = scratch;
		self.ids = ids;
	}

	/// Whether the corners in `scratch` all carry a `vt` (true) or none does
	/// (false); None when they mix (malformed).
	fn mapped(&self) -> Option<bool> {
		let with = self.scratch.iter().filter(|c| c[1] != NONE).count();
		match with {
			0 => Some(false),
			n if n == self.scratch.len() => Some(true),
			_ => None,
		}
	}

	/// The index list of `primitive` in the current material, mapped or not.
	fn target(&mut self, primitive: Primitive, mapped: bool) -> &mut Vec<u32> {
		if mapped {
			self.groups.target(primitive, self.material)
		} else {
			self.groups.target_unmapped(primitive, self.material)
		}
	}

	/// `f a b c …`: triangulated (concave polygons ear-clipped); a face
	/// without area is skipped.
	fn face(&mut self, rest: &[u8]) -> bool {
		if !self.resolve_corners(rest, true) || self.scratch.len() < 3 {
			return false;
		}
		let Some(mapped) = self.mapped() else {
			return false;
		};
		self.polygon.clear();
		for c in &self.scratch {
			self.polygon.push(self.positions[c[0] as usize]);
		}
		let mut triangles = std::mem::take(&mut self.triangles_of);
		triangles.clear();
		let count = self.triangulator.run(&self.polygon, &mut triangles);
		if count > 0 {
			self.emit_corners(self.smoothing);
			let ids = std::mem::take(&mut self.ids);
			let target = self.target(Primitive::Triangles, mapped);
			target.extend(triangles.iter().map(|&k| ids[k as usize]));
			self.ids = ids;
			self.faces += 1;
			self.triangles += count;
		}
		self.triangles_of = triangles;
		count > 0
	}

	/// `l a b c …`: a polyline as segments.
	fn polyline(&mut self, rest: &[u8]) -> bool {
		if !self.resolve_corners(rest, false) || self.scratch.len() < 2 {
			return false;
		}
		let Some(mapped) = self.mapped() else {
			return false;
		};
		self.emit_corners(0);
		let ids = std::mem::take(&mut self.ids);
		let target = self.target(Primitive::Lines, mapped);
		for pair in ids.array_windows::<2>() {
			target.extend_from_slice(pair);
		}
		self.lines += ids.len() - 1;
		self.ids = ids;
		true
	}

	/// `p a b …`.
	fn point(&mut self, rest: &[u8]) -> bool {
		if !self.resolve_corners(rest, false) || self.scratch.is_empty() {
			return false;
		}
		let Some(mapped) = self.mapped() else {
			return false;
		};
		self.emit_corners(0);
		let ids = std::mem::take(&mut self.ids);
		self
			.target(Primitive::Points, mapped)
			.extend_from_slice(&ids);
		self.points += ids.len();
		self.ids = ids;
		true
	}

	/// `usemtl name`: the current material, named on first use. A bare
	/// `usemtl` selects white (the OBJ default material).
	fn use_material(&mut self, rest: &[u8]) -> bool {
		let name = name(rest);
		if name.is_empty() {
			let id = *self.white.get_or_insert_with(|| {
				let mut white = Material::named(String::new());
				white.defined = true;
				white.diffuse = Some([1.0; 3]);
				self.materials.push(white);
				self.materials.len() - 1
			});
			self.material = Some(id);
			return true;
		}
		let id = if let Some(&id) = self.material_id.get(name.as_ref()) {
			id
		} else {
			let id = self.materials.len();
			self.materials.push(Material::named(name.to_string()));
			self.material_id.insert(name.into_owned(), id);
			id
		};
		self.material = Some(id);
		true
	}

	/// `mtllib name …`. With double quotes, each quoted string is a name
	/// (spaces and `#` kept) and every unquoted word another. Otherwise the
	/// rest of the line is one name (names may contain spaces) unless it has
	/// several words that all end in `.mtl`: then each word is a library.
	fn library(&mut self, rest: &[u8]) -> bool {
		let whole = rest.trim_ascii();
		let mut added = false;
		let mut add = |bytes: &[u8]| {
			let name = name(bytes);
			if name.is_empty() {
				return;
			}
			added = true;
			if !self.libraries.iter().any(|l| *l == name) {
				self.libraries.push(name.into_owned());
			}
		};
		if whole.contains(&b'"') {
			let mut s = whole;
			while !s.trim_ascii_start().is_empty() {
				if let Some((inside, after)) = quoted(s) {
					add(inside);
					s = after;
				} else {
					let (word, after) = split_token(s);
					add(word);
					s = after;
				}
			}
		} else {
			let several = tokens(whole).count() > 1
				&& tokens(whole).all(|t| t.len() > 4 && t[t.len() - 4..].eq_ignore_ascii_case(b".mtl"));
			if several {
				tokens(whole).for_each(&mut add);
			} else {
				add(whole);
			}
		}
		added
	}

	/// The mesh: smooth normals resolved, parts merged, inline materials
	/// applied.
	fn finish(mut self) -> Mesh {
		if !self.smooth_ids.is_empty() {
			let mut acc = vec![Vec3::ZERO; self.smooth_ids.len()];
			let slots = &self.out_smooth;
			accumulate_normals(&self.out_pos, self.groups.triangles(), &mut acc, |i| {
				let slot = slots[i as usize];
				(slot != NONE).then_some(slot)
			});
			for (normal, &slot) in self.out_normal.iter_mut().zip(&self.out_smooth) {
				if slot != NONE {
					*normal = unit(acc[slot as usize]);
				}
			}
		}
		let (indices, parts) = self.groups.finish();
		let vertices = self.out_pos.len();
		let mut mesh = Mesh {
			positions: self.out_pos,
			normals: self.out_normal,
			colors: (!self.colors.is_empty()).then_some(self.out_color),
			uvs: self.any_uv.then_some(self.out_uv),
			indices,
			parts,
			materials: self.materials,
			libraries: self.libraries,
			stats: crate::Stats {
				vertices,
				faces: self.faces,
				triangles: self.triangles,
				lines: self.lines,
				points: self.points,
				skipped: self.skipped,
			},
			..Mesh::default()
		};
		mesh.apply_definitions(&self.mtl.finish());
		mesh
	}
}

/// MTL statements: `newmtl` blocks with `Kd`, `Ks`, `Ke`, `Ns`, `d`, `Tr`,
/// `illum` (0: unlit, 1: no highlights), `map_Kd`; the other MTL keywords
/// are read silently, unknown ones rejected.
#[derive(Default)]
pub struct MtlReader {
	/// Definitions in file order, first of a name only.
	defs:    Vec<Material>,
	/// Definition index by name.
	names:   HashMap<String, usize>,
	/// Per definition: its `illum` model has no highlights (1), so its
	/// specular is zeroed when reading finishes, whatever the order.
	dull:    Vec<bool>,
	/// The definition statements apply to; None inside a repeated block.
	current: Option<usize>,
	/// Whether a `newmtl` was seen (so other MTL statements are expected).
	open:    bool,
	/// Whether the current block has a `d` (which wins over `Tr`).
	has_d:   bool,
}

impl MtlReader {
	/// Reads one statement; false when it is not an MTL statement (or a
	/// malformed one).
	pub fn statement(&mut self, keyword: &[u8], rest: &[u8]) -> bool {
		if keyword == b"newmtl" {
			let name = name(rest);
			if name.is_empty() {
				return false;
			}
			self.open = true;
			self.has_d = false;
			self.current = if self.names.contains_key(name.as_ref()) {
				None
			} else {
				let id = self.defs.len();
				let mut def = Material::named(name.into_owned());
				def.defined = true;
				self.names.insert(def.name.clone(), id);
				self.defs.push(def);
				self.dull.push(false);
				Some(id)
			};
			return true;
		}
		if !self.open || !MTL_KEYWORDS.contains(&keyword) {
			return false;
		}
		let Some(id) = self.current else {
			return true;
		};
		let def = &mut self.defs[id];
		match keyword {
			b"Kd" => rgb(rest).map(|c| def.diffuse = Some(c)).is_some(),
			b"Ks" => rgb(rest).map(|c| def.specular = Some(c)).is_some(),
			b"Ke" => rgb(rest)
				.map(|c| def.emissive = (c != [0.0; 3]).then_some(c))
				.is_some(),
			b"illum" => match int(split_token(rest).0) {
				Some(model) => {
					def.unlit = model == 0;
					self.dull[id] = model != 0 && model < 2;
					true
				},
				None => false,
			},
			b"Ns" => floats::<1>(rest)
				.filter(|&(_, n)| n == 1)
				.map(|([ns], _)| def.shininess = Some(ns.max(0.0)))
				.is_some(),
			b"d" => match tokens(rest).find(|t| *t != b"-halo").and_then(float) {
				Some(d) => {
					def.opacity = d.clamp(0.0, 1.0);
					self.has_d = true;
					true
				},
				None => false,
			},
			b"Tr" => match tokens(rest).next().and_then(float) {
				Some(tr) => {
					if !self.has_d {
						def.opacity = (1.0 - tr).clamp(0.0, 1.0);
					}
					true
				},
				None => false,
			},
			b"map_Kd" => texture(rest)
				.map(|map| def.diffuse_map = Some(map))
				.is_some(),
			_ => true,
		}
	}

	/// The definitions read, first of a name only, `illum 1` ones without
	/// highlights.
	pub fn finish(mut self) -> Vec<Material> {
		for (def, &dull) in self.defs.iter_mut().zip(&self.dull) {
			if dull {
				def.specular = Some([0.0; 3]);
			}
		}
		self.defs
	}
}

/// `r [g b]` (one value is a gray) or `xyz x [y z]` (CIE XYZ, one value for
/// all three), as gamma-encoded sRGB clamped to 0..=1; None for the
/// `spectral` form or malformed values.
fn rgb(rest: &[u8]) -> Option<[f32; 3]> {
	let (first, after) = split_token(rest);
	let xyz = first == b"xyz";
	let ([r, g, b], n) = floats::<3>(if xyz { after } else { rest })?;
	let c = match n {
		1 => [r, r, r],
		3 => [r, g, b],
		_ => return None,
	};
	if xyz {
		return Some(xyz_to_srgb(c));
	}
	Some(c.map(|v| v.clamp(0.0, 1.0)))
}

/// CIE XYZ (D65) as gamma-encoded sRGB, clamped to 0..=1.
fn xyz_to_srgb([x, y, z]: [f32; 3]) -> [f32; 3] {
	let linear = [
		3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
		-0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z,
		0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
	];
	linear.map(|c| {
		let c = c.clamp(0.0, 1.0);
		if c <= 0.003_130_8 {
			12.92 * c
		} else {
			1.055 * c.powf(1.0 / 2.4) - 0.055
		}
	})
}

/// A texture statement (`map_Kd [options] path`) as a map: `-s` scales and
/// `-o` offsets the texture coordinates (missing v: 1 and 0), `-clamp on`
/// shows one copy; other options (`-bm 0.5`, `-mm 0 1` …) are skipped. The
/// path may be double-quoted, else it is the rest of the line (spaces
/// kept). None without a path.
fn texture(rest: &[u8]) -> Option<Map> {
	let mut s = rest.trim_ascii();
	let mut scale = Vec2::ONE;
	let mut offset = Vec2::ZERO;
	let mut wrap = Wrap::Repeat;
	loop {
		let (option, after) = split_token(s);
		// (required arguments, at most): `-o`/`-s`/`-t` take 1 to 3 numbers.
		let (required, most) = match option {
			b"-blendu" | b"-blendv" | b"-bm" | b"-boost" | b"-cc" | b"-clamp" | b"-imfchan"
			| b"-texres" | b"-type" => (1, 1),
			b"-mm" => (2, 2),
			b"-o" | b"-s" | b"-t" => (1, 3),
			_ => break,
		};
		s = after.trim_ascii_start();
		let mut args = [b"".as_slice(); 3];
		for (n, slot) in args.iter_mut().take(most).enumerate() {
			let (arg, after) = split_token(s);
			if arg.is_empty() || (n >= required && float(arg).is_none()) {
				break;
			}
			*slot = arg;
			s = after.trim_ascii_start();
		}
		let u = float(args[0]);
		let v = float(args[1]);
		match option {
			b"-s" => {
				if let Some(u) = u {
					scale = Vec2::new(u, v.unwrap_or(1.0));
				}
			},
			b"-o" => {
				if let Some(u) = u {
					offset = Vec2::new(u, v.unwrap_or(0.0));
				}
			},
			b"-clamp" => {
				wrap = if args[0].eq_ignore_ascii_case(b"on") {
					Wrap::Once
				} else {
					Wrap::Repeat
				};
			},
			_ => {},
		}
	}
	let path = path(s);
	if path.is_empty() {
		return None;
	}
	let mut map = Map::file(name(path).into_owned());
	map.scale = scale;
	map.offset = offset;
	map.wrap = [wrap; 2];
	Some(map)
}

#[cfg(test)]
mod tests {
	use std::fmt::Write as _;

	use super::*;
	use crate::{Files, Format, MapSource, Part, parse as parse_any};

	fn obj(text: &str) -> Mesh {
		parse_any(Format::Obj, text.as_bytes(), Input::Complete, &Files::default()).unwrap()
	}

	/// The image file `m`'s diffuse map names.
	fn map_path(m: &Material) -> Option<&str> {
		match &m.diffuse_map.as_ref()?.source {
			MapSource::Files(paths) => paths.first().map(String::as_str),
			MapSource::Pixels(_) | MapSource::Encoded { .. } => None,
		}
	}

	#[test]
	fn quad_becomes_two_triangles() {
		let mesh = obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n");
		assert_eq!(mesh.indices, [0, 1, 2, 0, 2, 3]);
		assert_eq!(mesh.stats.faces, 1);
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.vertices, 4);
		assert_eq!(mesh.parts, [Part {
			primitive: Primitive::Triangles,
			range:     0..6,
			material:  None,
			mapped:    false,
			scope:     0,
		}]);
		assert!(mesh.colors.is_none());
		assert!(mesh.uvs.is_none());
	}

	#[test]
	fn deindexes_per_attribute_combination() {
		// Two faces share position 1 and 3 but with different uvs on one of
		// them: those corners split, the shared one with equal uv is reused.
		let mesh = obj(concat!(
			"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\n",
			"vt 0 0\nvt 1 0\nvt 0 1\nvt 1 1\nvt 0.5 0.5\n",
			"vn 0 0 2\n",
			"f 1/1/1 2/2/1 3/3/1\n",
			"f 2/2/1 4/4/1 3/5/1\n",
		));
		assert_eq!(mesh.positions.len(), 5);
		assert_eq!(mesh.indices, [0, 1, 2, 1, 3, 4]);
		assert_eq!(mesh.positions[4], Vec3::new(0.0, 1.0, 0.0));
		let uvs = mesh.uvs.as_ref().unwrap();
		assert_eq!(uvs[4], Vec2::splat(0.5));
		assert_eq!(mesh.normals[0], Vec3::new(0.0, 0.0, 1.0), "vn normalized");
	}

	#[test]
	fn flat_versus_smooth_normals() {
		// A roof: two triangles meeting at the ridge (1, 2) at a right angle.
		let roof = "v 0 0 0\nv 0 0 1\nv 1 1 0\nv -1 1 0\n";
		let faces = "f 1 2 3\nf 2 1 4\n";
		for s in ["", "s off\n", "s 0\n"] {
			let mesh = obj(&format!("{roof}{s}{faces}"));
			assert!(mesh.normals.iter().all(|n| *n == Vec3::ZERO), "flat with {s:?}");
			assert_eq!(mesh.positions.len(), 4);
		}
		let mesh = obj(&format!("{roof}s 1\n{faces}"));
		assert_eq!(mesh.positions.len(), 4);
		// The ridge vertices average both faces; the outer ones keep their own.
		let ridge = mesh.normals[mesh.indices[0] as usize];
		assert!((ridge[0]).abs() < 1e-6 && ridge[1].abs() > 0.99, "{ridge:?}");
		let outer = mesh.normals[mesh.indices[2] as usize];
		let len = (outer[0] * outer[0] + outer[1] * outer[1] + outer[2] * outer[2]).sqrt();
		assert!((len - 1.0).abs() < 1e-5 && outer[0].abs() > 0.5);
		// Different groups don't share: the ridge splits.
		let mesh = obj(&format!("{roof}s 1\nf 1 2 3\ns 2\nf 2 1 4\n"));
		assert_eq!(mesh.positions.len(), 6);
	}

	#[test]
	fn negative_indices_are_relative() {
		let mesh = obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nf -3 -2 -1\nv 5 5 5\nf -4 -3 -1\n");
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.positions[mesh.indices[5] as usize], Vec3::splat(5.0));
		assert_eq!(mesh.positions[mesh.indices[3] as usize], Vec3::ZERO);
	}

	#[test]
	fn faces_naming_missing_vertices_are_skipped() {
		let mesh = obj("v 0 0 0\nv 1 0 0\nf 1 2 3\nv 0 1 0\nf 1 2 3\nf 1 2 0\nf 1 2\n");
		assert_eq!(mesh.stats.triangles, 1);
		assert_eq!(mesh.stats.skipped, 3);
	}

	#[test]
	fn partial_ignores_the_cut_last_line() {
		let text = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\nv 0 0 1\nf 1 2 4\nf 1 2";
		let mesh = parse(text, Input::Partial);
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.stats.skipped, 0);
		// Cut inside a number: "v 0 0 1" must not read as "v 0 0".
		let mesh = parse(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1", Input::Partial);
		assert_eq!(mesh.stats.skipped, 0);
		let mesh = parse(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\nf 1 2 \\\n", Input::Partial);
		assert_eq!(mesh.stats.triangles, 1, "open continuation dropped");
		// Complete reads the unterminated line.
		let mesh = parse(b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3", Input::Complete);
		assert_eq!(mesh.stats.triangles, 1);
		assert!(parse(b"v 0 0", Input::Partial).positions.is_empty());
	}

	#[test]
	fn crlf_continuations_and_comments() {
		let mesh = obj(
			"# header\r\nv 0 0 0 # origin\r\nv 1 0 \\\r\n 0\r\nv 0 1 0\r\nf 1 \\\n2 3\r\nfrobnicate \
			 1\n",
		);
		assert_eq!(mesh.positions[1], Vec3::X);
		assert_eq!(mesh.stats.triangles, 1);
		assert_eq!(mesh.stats.skipped, 1, "unknown statement counted");
	}

	#[test]
	fn vertex_colors() {
		let mesh = obj("v 0 0 0\nv 1 0 0 1 0 0\nv 0 1 0 0 0.5 1\nf 1 2 3\n");
		let colors = mesh.colors.unwrap();
		assert_eq!(colors[0], WHITE);
		assert_eq!(colors[1], Rgba8::new(255, 0, 0, 255));
		assert_eq!(colors[2], Rgba8::new(0, 128, 255, 255));
		let mesh = obj("v 0 0 0 1\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
		assert!(mesh.colors.is_none(), "w is not a color");
	}

	#[test]
	fn lines_and_points() {
		let mesh = obj("v 0 0 0\nv 1 0 0\nv 0 1 0\nl 1 2 3\np 1 3\n");
		assert_eq!(mesh.indices, [0, 1, 1, 2, 0, 2]);
		assert_eq!(mesh.stats.lines, 2);
		assert_eq!(mesh.stats.points, 2);
		assert_eq!(mesh.parts[0].primitive, Primitive::Lines);
		assert_eq!(mesh.parts[1], Part {
			primitive: Primitive::Points,
			range:     4..6,
			material:  None,
			mapped:    false,
			scope:     0,
		});
	}

	#[test]
	fn inline_materials_and_part_merging() {
		let mesh = obj(concat!(
			"newmtl red\nKd 1 0 0\nKa 0 0 0\nillum 2\nd 0.5\nTr 0.9\n",
			"newmtl blue\nKd 0 0 1\nKs 0.5\nNs 32\nTr 0.25\n",
			"newmtl red\nKd 0 1 0\n",
			"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\n",
			"usemtl red\nf 1 2 3\nusemtl blue\nf 2 4 3\n",
			"usemtl red\nf 1 2 4\nusemtl blue\nf 1 3 4\n",
			"usemtl plain\nl 1 2\n",
		));
		assert_eq!(mesh.stats.skipped, 0);
		assert_eq!(mesh.parts.len(), 3);
		assert_eq!(mesh.parts[0], Part {
			primitive: Primitive::Triangles,
			range:     0..6,
			material:  Some(0),
			mapped:    false,
			scope:     0,
		});
		assert_eq!(mesh.parts[1].range, 6..12);
		assert_eq!(mesh.parts[1].material, Some(1));
		assert_eq!(mesh.parts[2].primitive, Primitive::Lines);
		let [red, blue, plain] = &mesh.materials[..] else {
			panic!("{:?}", mesh.materials)
		};
		assert_eq!(red.name, "red");
		assert!(red.defined);
		assert_eq!(red.diffuse, Some([1.0, 0.0, 0.0]), "first definition wins");
		assert_eq!(red.opacity, 0.5, "d wins over Tr");
		assert_eq!(blue.specular, Some([0.5; 3]));
		assert_eq!(blue.shininess, Some(32.0));
		assert_eq!(blue.opacity, 0.75);
		assert!(!plain.defined);
		assert_eq!(plain.opacity, 1.0);
		assert_eq!(red.emissive, None);
		assert!(!red.unlit, "illum 2 is lit");
	}

	#[test]
	fn emissive_and_unlit() {
		let mut mesh = obj(concat!(
			"newmtl glow\nKd 0 0 0\nKe 1 0.5 0\nillum 0\n",
			"newmtl dark\nKe 0 0 0\nillum 1\n",
			"v 0 0 0\nv 1 0 0\nv 0 1 0\n",
			"usemtl glow\nf 1 2 3\nusemtl dark\nf 1 3 2\nusemtl lib\nf 2 1 3\n",
		));
		mesh.apply_library("newmtl lib\nKe 0.25\nillum 0\n");
		let [glow, dark, lib] = &mesh.materials[..] else {
			panic!("{:?}", mesh.materials)
		};
		assert_eq!(glow.emissive, Some([1.0, 0.5, 0.0]));
		assert!(glow.unlit);
		assert_eq!(dark.emissive, None, "black is no emission");
		assert!(!dark.unlit);
		assert_eq!(lib.emissive, Some([0.25; 3]));
		assert!(lib.unlit);
		assert_eq!(mesh.stats.skipped, 0);
	}

	#[test]
	fn apply_library_strips_map_options() {
		let mut mesh = obj(concat!(
			"mtllib my materials.mtl\nmtllib a.mtl b.mtl\nmtllib a.mtl\n",
			"v 0 0 0\nv 1 0 0\nv 0 1 0\n",
			"usemtl wood\nf 1 2 3\nusemtl metal\nf 1 3 2\nusemtl brick\nf 2 1 3\n",
		));
		assert_eq!(mesh.libraries, ["my materials.mtl", "a.mtl", "b.mtl"]);
		mesh.apply_library(concat!(
			"# a library\nnewmtl wood\nKd 0.5 0.25 0\n",
			"map_Kd -s 1 1 1 -o 0.5 -bm 1 -clamp on -blendu off textures/oak grain.png\n",
			"newmtl metal\r\nKs 1 1 1\r\nmap_Kd -mm 0 1 -t 1 2 metal.jpg\r\n",
			"newmtl unused\nKd 1 1 1\n",
		));
		mesh.apply_library("newmtl wood\nKd 1 1 1\nnewmtl brick\nmap_Kd brick.png\n");
		let [wood, metal, brick] = &mesh.materials[..] else {
			panic!("{:?}", mesh.materials)
		};
		assert_eq!(wood.diffuse, Some([0.5, 0.25, 0.0]), "first library wins");
		assert_eq!(map_path(wood), Some("textures/oak grain.png"));
		let map = wood.diffuse_map.as_ref().unwrap();
		assert_eq!((map.scale, map.offset), (Vec2::ONE, Vec2::new(0.5, 0.0)));
		assert_eq!(map.wrap, [Wrap::Once; 2]);
		assert_eq!(map_path(metal), Some("metal.jpg"));
		assert_eq!(metal.specular, Some([1.0; 3]));
		assert!(brick.defined);
		assert_eq!(map_path(brick), Some("brick.png"));
		assert_eq!(mesh.materials.len(), 3);
	}

	#[test]
	fn map_option_edges() {
		let path = |s: &str| texture(s.as_bytes()).map(|m| map_path_of(&m).to_owned());
		assert_eq!(path("  tex.png  ").as_deref(), Some("tex.png"));
		assert_eq!(path("-s 2 tex.png").as_deref(), Some("tex.png"));
		assert_eq!(path("-o 1 2 3 4.png").as_deref(), Some("4.png"));
		assert_eq!(path("-imfchan r -texres 512 a b.png").as_deref(), Some("a b.png"));
		assert_eq!(path("-weird x.png").as_deref(), Some("-weird x.png"));
		assert_eq!(path("-bm"), None);
		assert_eq!(
			path(r#"-s 2 "C:\maps\oak #1.png" trailing"#).as_deref(),
			Some(r"C:\maps\oak #1.png")
		);
		assert_eq!(path(r#""unterminated name.png"#).as_deref(), Some("unterminated name.png"));
		let map = texture(b"-s 2 -o -0.25 0.5 1 -clamp off tex.png").unwrap();
		assert_eq!((map.scale, map.offset), (Vec2::new(2.0, 1.0), Vec2::new(-0.25, 0.5)));
		assert_eq!(map.wrap, [Wrap::Repeat; 2]);
		let map = texture(b"-clamp on -s 3 4 tex.png").unwrap();
		assert_eq!((map.scale, map.wrap), (Vec2::new(3.0, 4.0), [Wrap::Once; 2]));
	}

	fn map_path_of(map: &Map) -> &str {
		match &map.source {
			MapSource::Files(paths) => &paths[0],
			MapSource::Pixels(_) | MapSource::Encoded { .. } => "",
		}
	}

	/// Twice the area of triangle `t` of `mesh`, signed by its z winding.
	fn area2(mesh: &Mesh, t: &[u32]) -> f32 {
		let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
		let (u, v) = (b.truncate() - a.truncate(), c.truncate() - a.truncate());
		u.perp_dot(v)
	}

	#[test]
	fn concave_face_fills_only_its_inside() {
		// A U: the notch (1..2, 1..3) is outside; a fan from corner 0 covers it.
		let u = "v 0 0 0\nv 3 0 0\nv 3 3 0\nv 2 3 0\nv 2 1 0\nv 1 1 0\nv 1 3 0\nv 0 3 0\n";
		for face in ["f 1 2 3 4 5 6 7 8\n", "f 8 7 6 5 4 3 2 1\n"] {
			let mesh = obj(&format!("{u}{face}"));
			assert_eq!(mesh.stats.faces, 1);
			assert_eq!(mesh.stats.triangles, 6);
			assert_eq!(mesh.indices.len(), 18);
			let areas: Vec<f32> = mesh.indices.chunks(3).map(|t| area2(&mesh, t)).collect();
			// U area 7 (9 minus the 1×2 notch), every triangle wound alike.
			let total: f32 = areas.iter().sum();
			assert!((total.abs() - 14.0).abs() < 1e-4, "{face}: {total}");
			assert!(areas.iter().all(|a| a.signum() == total.signum()), "{face}");
			// No triangle contains the notch's center (1.5, 2).
			for t in mesh.indices.chunks(3) {
				let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[t[k] as usize]);
				let side = |p: Vec3, q: Vec3| (q.x - p.x) * (2.0 - p.y) - (q.y - p.y) * (1.5 - p.x);
				let s = [side(a, b), side(b, c), side(c, a)];
				assert!(!(s.iter().all(|&v| v > 0.0) || s.iter().all(|&v| v < 0.0)), "{t:?}");
			}
		}
	}

	#[test]
	fn degenerate_faces_are_skipped() {
		let mesh = obj("v 0 0 0\nv 1 0 0\nv 2 0 0\nv 0 1 0\nf 1 2 3\nf 1 1 1\nf 1 2 4\n");
		assert_eq!(mesh.stats.faces, 1);
		assert_eq!(mesh.stats.triangles, 1);
		assert_eq!(mesh.stats.skipped, 2);
		assert_eq!(mesh.stats.vertices, 3, "no vertices for skipped faces");
	}

	#[test]
	fn zbrush_polypaint() {
		// 70 vertices: the colors come in two records (64 + 6).
		let mut text = String::new();
		for i in 0..70 {
			writeln!(text, "v {i} {} 0", i * i).unwrap();
		}
		let mut record = String::from("#MRGB ");
		for i in 0..70u8 {
			if i == 64 {
				record.push_str("\n#MRGB ");
			}
			write!(record, "ff{i:02x}80{:02X}", 255 - i).unwrap();
		}
		text.push_str(&record);
		text.push_str("\n#MRGB 00zz0000\n#MRGB 00ff000\nf 1 2 3\nf 65 69 70\n");
		let mesh = obj(&text);
		assert_eq!(mesh.stats.skipped, 2, "malformed records counted");
		let colors = mesh.colors.as_ref().unwrap();
		let at = |k: usize| colors[mesh.indices[k] as usize];
		assert_eq!(at(1), Rgba8::new(1, 0x80, 254, 255), "mask is not alpha");
		assert_eq!(at(3), Rgba8::new(64, 0x80, 191, 255));
		assert_eq!(at(5), Rgba8::new(69, 0x80, 186, 255));
		// Fewer colors than positions: the rest stay white.
		let mesh = obj("v 0 0 0\nv 1 0 0\nv 0 1 0\n#MRGB ff102030\nf 1 2 3\n");
		let colors = mesh.colors.unwrap();
		assert_eq!(colors[0], Rgba8::new(0x10, 0x20, 0x30, 255));
		assert_eq!(colors[1..], [WHITE, WHITE]);
	}

	#[test]
	fn quoted_paths() {
		let text = concat!(
			"mtllib \"my mats #1.mtl\" \"b.mtl\" c.mtl # comment\n",
			"mtllib \"C:\\models\\x.mtl\"\n",
			"mtllib \"\"\n",
		);
		let mesh = parse(text.as_bytes(), Input::Complete);
		assert_eq!(mesh.libraries, ["my mats #1.mtl", "b.mtl", "c.mtl", "C:\\models\\x.mtl"]);
		assert_eq!(mesh.stats.skipped, 1, "empty quoted name");
		let defs = read_library(b"newmtl a\nmap_Kd -s 2 \"oak #2 grain.png\" # note\n");
		assert_eq!(map_path(&defs[0]), Some("oak #2 grain.png"));
		assert_eq!(defs[0].diffuse_map.as_ref().unwrap().scale, Vec2::new(2.0, 1.0));
		// Complete: an unterminated quote takes the rest.
		let mesh = parse(b"mtllib \"open name.mtl", Input::Complete);
		assert_eq!(mesh.libraries, ["open name.mtl"]);
		let mesh = parse(b"v 0 0 0\nmtllib \"open name", Input::Partial);
		assert!(mesh.libraries.is_empty(), "unfinished line dropped");
	}

	#[test]
	fn faces_without_texcoords_draw_unmapped() {
		let mesh = obj(concat!(
			"newmtl wood\nmap_Kd oak.png\n",
			"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\n",
			"usemtl wood\nf 1/1 2/2 3/3\nf 1 3 2\nf 1/1 2 3\nl 1 2\n",
		));
		assert_eq!(mesh.stats.skipped, 1, "mixed corners are malformed");
		let tris: Vec<_> = mesh.parts.iter().map(|p| (p.primitive, p.mapped)).collect();
		assert_eq!(tris, [
			(Primitive::Triangles, true),
			(Primitive::Triangles, false),
			(Primitive::Lines, false),
		]);
		assert!(mesh.parts.iter().all(|p| p.material == Some(0)));
		assert_eq!(map_path(&mesh.materials[0]), Some("oak.png"));
	}

	#[test]
	fn illum_1_has_no_highlights() {
		let defs = read_library(
			concat!(
				"newmtl before\nKs 1 1 1\nillum 1\n",
				"newmtl after\nillum 1\nKs 1 1 1\n",
				"newmtl shiny\nillum 2\nKs 1 1 1\n",
				"newmtl flat\nKs 1 1 1\nillum 0\n",
			)
			.as_bytes(),
		);
		assert_eq!(defs[0].specular, Some([0.0; 3]));
		assert_eq!(defs[1].specular, Some([0.0; 3]));
		assert_eq!(defs[2].specular, Some([1.0; 3]));
		assert!(defs[3].unlit);
		// Inline blocks too.
		let mesh = obj("newmtl m\nillum 1\nKs 1\nv 0 0 0\nv 1 0 0\nv 0 1 0\nusemtl m\nf 1 2 3\n");
		assert_eq!(mesh.materials[0].specular, Some([0.0; 3]));
	}

	#[test]
	fn invalid_vertices_keep_their_slot() {
		let mesh = obj(concat!(
			"v 0 0 0\nv nan 0 0\nv 1 0 0\nv 0 inf 0\nv 0 1 0\nv 1 1 0 1 x 0\nv 1e40 0 0\n",
			"f 1 3 5\nf 1 2 3\nf 3 4 5\nf -2 -3 -7\nl 1 2\np 4\nf 1 3 7\n",
		));
		// Malformed: v 2, v 4, v 7 and the color of v 6; the five primitives
		// naming 2, 4 or 7. `-2 -3 -7` still names v 6, v 5 and v 1.
		assert_eq!(mesh.stats.skipped, 4 + 5);
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.positions.len(), 4);
		assert!(mesh.positions.iter().all(|p| p.is_finite()));
		assert_eq!(mesh.positions[mesh.indices[3] as usize], Vec3::new(1.0, 1.0, 0.0));
		assert_eq!(mesh.positions[mesh.indices[5] as usize], Vec3::ZERO);
	}

	#[test]
	fn byte_order_mark() {
		let mesh = obj("\u{feff}v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n");
		assert_eq!(mesh.stats.triangles, 1);
		assert_eq!(mesh.stats.skipped, 0);
		let defs = read_library("\u{feff}newmtl red\nKd 1 0 0\n".as_bytes());
		assert_eq!(defs[0].diffuse, Some([1.0, 0.0, 0.0]));
		let defs = read_library("\u{feff}# lib\nnewmtl red\n".as_bytes());
		assert_eq!(defs.len(), 1);
		assert!(parse(b"\xEF\xBB", Input::Partial).positions.is_empty());
		assert_eq!(parse(b"\xEF\xBB", Input::Partial).stats.skipped, 0);
	}

	#[test]
	fn xyz_colors() {
		let defs = read_library(
			concat!(
				"newmtl white\nKd xyz 0.95047 1.0 1.08883\n",
				"newmtl red\nKs xyz 0.4124 0.2126 0.0193\n",
				"newmtl gray\nKd xyz 0.2\n",
				"newmtl bad\nKd spectral sky.rfl\nKd xyz\n",
			)
			.as_bytes(),
		);
		let near = |c: [f32; 3], e: [f32; 3]| c.iter().zip(e).all(|(a, b)| (a - b).abs() < 2e-3);
		assert!(near(defs[0].diffuse.unwrap(), [1.0; 3]), "{:?}", defs[0].diffuse);
		assert!(near(defs[1].specular.unwrap(), [1.0, 0.0, 0.0]), "{:?}", defs[1].specular);
		// Y 0.2 is linear luminance: X=Y=Z is slightly pink, mid-gray-ish.
		let gray = defs[2].diffuse.unwrap();
		assert!(gray.iter().all(|&c| (0.4..0.6).contains(&c)), "{gray:?}");
		assert_eq!(defs[3].diffuse, None);
	}

	#[test]
	fn bare_usemtl_is_white() {
		let mesh = obj(concat!(
			"newmtl red\nKd 1 0 0\nd 0.5\nmap_Kd r.png\n",
			"v 0 0 0\nv 1 0 0\nv 0 1 0\n",
			"usemtl red\nf 1 2 3\nusemtl\nf 1 3 2\nusemtl\nl 1 2\n",
		));
		assert_eq!(mesh.stats.skipped, 0);
		let white = mesh.parts[1].material.map(|m| &mesh.materials[m]).unwrap();
		assert_eq!(mesh.parts[2].material, mesh.parts[1].material, "one shared white");
		assert!(white.defined);
		assert_eq!(white.diffuse, Some([1.0; 3]));
		assert_eq!(white.opacity, 1.0);
		assert!(white.diffuse_map.is_none());
	}

	#[test]
	fn unknown_keywords_inside_a_material_block() {
		let text = "frobnicate 1\nnewmtl a\nKa 0 0 0\nNi 1.5\nmap_Bump n.png\nfrobnicate 1\n";
		let mesh = parse(text.as_bytes(), Input::Complete);
		assert_eq!(mesh.stats.skipped, 2);
		let defs = read_library(b"newmtl a\nPr 0.5\nnewmtl a\nfrobnicate\n");
		assert_eq!(defs.len(), 1);
	}
}
