//! Geomview OFF (Object File Format): `OFF`, `COFF`, `NOFF`, `STOFF`,
//! `CNOFF`, `4OFF`, `nOFF` and combined prefixes (`[ST][C][N][4][n]OFF`).
//!
//! Comments start with `#` and run to the end of the line. Vertices support
//! optional normals (`N`), RGB/RGBA colors (`C`, `0..=1` floats or `0..=255`
//! integers), texture coordinates (`ST`), 4D homogeneous coordinates (`4`) and
//! n-dimensional coordinates (`n`). Polygonal faces (triangles, quads and
//! arbitrary concave N-gons) are triangulated through [`Triangulator`], with
//! optional per-face RGB/RGBA colors splitting corners so neighboring faces
//! keep their own colors. Point-only OFF files (`n_faces == 0`) emit
//! [`Primitive::Points`].

use aiden_color::Rgba8;
use aiden_math::{DVec3, Vec2, Vec3};

use crate::{
	Error, Input,
	mesh::{Groups, Mesh, Primitive, Stats, accumulate_normals, unit},
	polygon::Triangulator,
};

/// Upper bound on declared vertices to prevent OOM on hostile headers.
const MAX_VERTICES: usize = 10_000_000;
/// Upper bound on declared faces to prevent OOM on hostile headers.
const MAX_FACES: usize = 20_000_000;
/// Upper bound on corners in a single polygonal face.
const MAX_FACE_VERTS: usize = 1_000_000;
/// Coordinate magnitude above which positions are rebased onto `mesh.origin`.
const REBASE_THRESHOLD: f64 = 1e5;

/// Attribute flags decoded from an OFF magic header (`[ST][C][N][4][n]OFF`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct HeaderFlags {
	has_st: bool,
	has_c:  bool,
	has_n:  bool,
	is_4d:  bool,
	is_nd:  bool,
}

/// Parses an OFF header keyword such as `OFF`, `COFF`, `NOFF`, `CNOFF`,
/// `STOFF`, `4OFF`, `nOFF` or any valid prefix combination.
fn parse_header_tag(word: &str) -> Option<HeaderFlags> {
	let mut rest = word.strip_suffix("OFF")?;
	let mut flags = HeaderFlags::default();
	if let Some(r) = rest.strip_prefix("ST") {
		flags.has_st = true;
		rest = r;
	}
	// Accept C and N in either order (standard `CNOFF` and occasional `NCOFF`).
	loop {
		if !flags.has_c
			&& let Some(r) = rest.strip_prefix('C')
		{
			flags.has_c = true;
			rest = r;
			continue;
		}
		if !flags.has_n
			&& let Some(r) = rest.strip_prefix('N')
		{
			flags.has_n = true;
			rest = r;
			continue;
		}
		break;
	}
	if let Some(r) = rest.strip_prefix('4') {
		flags.is_4d = true;
		rest = r;
	}
	if let Some(r) = rest.strip_prefix('n') {
		flags.is_nd = true;
		rest = r;
	}
	rest.is_empty().then_some(flags)
}

/// Returns `true` when `head` begins with an OFF magic line followed by either
/// `BINARY` or valid header counts (`n_vertices n_faces n_edges`).
pub fn is_off_header(head: &[u8]) -> bool {
	let head = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
	let text = match std::str::from_utf8(head) {
		Ok(s) => s,
		Err(e) if e.error_len().is_none() => {
			std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or("")
		},
		Err(_) => return false,
	};
	is_off_header_str(text)
}

fn is_off_header_str(text: &str) -> bool {
	let mut tokens = off_tokens(text);
	let Some(tag) = tokens.next() else {
		return false;
	};
	let Some(flags) = parse_header_tag(tag) else {
		return false;
	};
	let Some(next) = tokens.next() else {
		return false;
	};
	if next == "BINARY" {
		return true;
	}
	// `nOFF` starts with an integer dimension before `nV nF nE`.
	if flags.is_nd {
		if next.parse::<usize>().is_err() {
			return false;
		}
		let Some(nv) = tokens.next() else {
			return false;
		};
		if nv.parse::<usize>().is_err() {
			return false;
		}
	} else if next.parse::<usize>().is_err() {
		return false;
	}
	let (Some(nf), Some(ne)) = (tokens.next(), tokens.next()) else {
		return false;
	};
	nf.parse::<usize>().is_ok() && ne.parse::<usize>().is_ok()
}

/// Yields non-comment whitespace-separated tokens across lines of `text`.
fn off_tokens(text: &str) -> impl Iterator<Item = &str> {
	text.lines().flat_map(|line| {
		let line = strip_comment(line);
		line.split_ascii_whitespace()
	})
}

/// Strips a `#` comment and surrounding whitespace from one line.
fn strip_comment(line: &str) -> &str {
	let line = line.split_once('#').map_or(line, |(before, _)| before);
	line.trim()
}

/// Raw parsed color before deciding `0..=1` float vs `0..=255` integer range.
#[derive(Clone, Copy, Debug)]
struct RawColor {
	rgb:   [f32; 3],
	alpha: Option<f32>,
}

impl RawColor {
	fn to_rgba8(self, byte_scale: bool) -> Rgba8 {
		let conv = |v: f32| -> u8 {
			if byte_scale {
				v.clamp(0.0, 255.0).round() as u8
			} else {
				(v.clamp(0.0, 1.0) * 255.0).round() as u8
			}
		};
		Rgba8([conv(self.rgb[0]), conv(self.rgb[1]), conv(self.rgb[2]), self.alpha.map_or(255, conv)])
	}
}

/// Parses an OFF file from `bytes`.
pub fn parse(bytes: &[u8], input: Input) -> Result<Mesh, Error> {
	let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
	let slice = match input {
		Input::Complete => bytes,
		Input::Partial => bytes
			.iter()
			.rposition(|&b| b == b'\n' || b == b'\r')
			.map_or_default(|end| &bytes[..end]),
	};
	let text = match std::str::from_utf8(slice) {
		Ok(t) => t,
		Err(e) if input == Input::Partial && e.error_len().is_none() => {
			std::str::from_utf8(&slice[..e.valid_up_to()]).unwrap_or("")
		},
		Err(_) => return Err(Error::Malformed("OFF file is not valid UTF-8".to_owned())),
	};

	let mut lines = text
		.lines()
		.map(strip_comment)
		.filter(|line| !line.is_empty());

	let Some(first_line) = lines.next() else {
		return if input == Input::Partial {
			Ok(Mesh::default())
		} else {
			Err(Error::Empty)
		};
	};

	let mut first_parts = first_line.split_ascii_whitespace();
	let Some(tag) = first_parts.next() else {
		return Err(Error::Malformed("missing OFF header".to_owned()));
	};
	let Some(flags) = parse_header_tag(tag) else {
		return Err(Error::Malformed(format!("invalid OFF header `{tag}`")));
	};

	// Collect any trailing tokens on the header line (e.g. `OFF 8 6 0` or `OFF
	// BINARY`).
	let mut header_nums: Vec<&str> = first_parts.collect();
	if header_nums.first().copied() == Some("BINARY") {
		return Err(Error::Unsupported("binary OFF".to_owned()));
	}

	let needed_header_nums = if flags.is_nd { 4 } else { 3 };
	while header_nums.len() < needed_header_nums {
		let Some(line) = lines.next() else {
			return if input == Input::Partial {
				Ok(Mesh::default())
			} else {
				Err(Error::Truncated)
			};
		};
		for tok in line.split_ascii_whitespace() {
			if tok == "BINARY" {
				return Err(Error::Unsupported("binary OFF".to_owned()));
			}
			header_nums.push(tok);
		}
	}

	let mut h_idx = 0usize;
	let ndim = if flags.is_nd {
		let d = header_nums[h_idx]
			.parse::<usize>()
			.map_err(|_| Error::Malformed("invalid OFF space dimension".to_owned()))?;
		h_idx += 1;
		if d == 0 || d > 64 {
			return Err(Error::Malformed(format!("invalid OFF dimension {d}")));
		}
		d
	} else if flags.is_4d {
		4
	} else {
		3
	};

	let n_verts = header_nums[h_idx]
		.parse::<usize>()
		.map_err(|_| Error::Malformed("invalid OFF vertex count".to_owned()))?;
	let n_faces = header_nums[h_idx + 1]
		.parse::<usize>()
		.map_err(|_| Error::Malformed("invalid OFF face count".to_owned()))?;
	// `n_edges` is informational and ignored.
	let _ = header_nums[h_idx + 2].parse::<usize>();

	if n_verts > MAX_VERTICES {
		return Err(Error::Malformed(format!("OFF vertex count {n_verts} exceeds limit")));
	}
	if n_faces > MAX_FACES {
		return Err(Error::Malformed(format!("OFF face count {n_faces} exceeds limit")));
	}

	let cap = n_verts.min(slice.len() / 4 + 1);
	let mut raw_positions: Vec<DVec3> = Vec::with_capacity(cap);
	let mut valid: Vec<bool> = Vec::with_capacity(cap);
	let mut normals: Vec<Vec3> = if flags.has_n {
		Vec::with_capacity(cap)
	} else {
		Vec::new()
	};
	let mut raw_colors: Vec<Option<RawColor>> = if flags.has_c {
		Vec::with_capacity(cap)
	} else {
		Vec::new()
	};
	let mut uvs: Vec<Vec2> = if flags.has_st {
		Vec::with_capacity(cap)
	} else {
		Vec::new()
	};

	let mut any_color_gt_one = false;
	let mut any_vertex_color = false;
	let mut skipped = 0usize;
	let mut max_abs = 0.0_f64;
	let mut min_p = DVec3::splat(f64::INFINITY);
	let mut max_p = DVec3::splat(f64::NEG_INFINITY);

	// Read `n_verts` vertex records.
	let mut tokens: Vec<&str> = Vec::with_capacity(16);
	let mut verts_read = 0usize;
	for _ in 0..n_verts {
		let Some(line) = lines.next() else {
			break;
		};
		verts_read += 1;
		tokens.clear();
		tokens.extend(line.split_ascii_whitespace());

		let parsed_pos = parse_vertex_pos(&tokens, ndim, flags.is_4d);
		let Some((pos, mut cursor)) = parsed_pos else {
			raw_positions.push(DVec3::ZERO);
			valid.push(false);
			if flags.has_n {
				normals.push(Vec3::ZERO);
			}
			if flags.has_c {
				raw_colors.push(None);
			}
			if flags.has_st {
				uvs.push(Vec2::ZERO);
			}
			skipped += 1;
			continue;
		};

		let mut normal = Vec3::ZERO;
		if flags.has_n {
			if let Some([nx, ny, nz]) = parse_f32_3(&tokens, cursor) {
				normal = unit(Vec3::new(nx, ny, nz));
				cursor += 3;
			} else {
				skipped += 1;
			}
		}

		let st_reserve = if flags.has_st { 2 } else { 0 };
		let mut color = None;
		if flags.has_c {
			let avail = tokens.len().saturating_sub(cursor + st_reserve);
			if avail >= 4
				&& let Some([r, g, b, a]) = parse_f32_4(&tokens, cursor)
			{
				if r > 1.0 || g > 1.0 || b > 1.0 || a > 1.0 {
					any_color_gt_one = true;
				}
				color = Some(RawColor { rgb: [r, g, b], alpha: Some(a) });
				any_vertex_color = true;
				cursor += 4;
			} else if avail >= 3
				&& let Some([r, g, b]) = parse_f32_3(&tokens, cursor)
			{
				if r > 1.0 || g > 1.0 || b > 1.0 {
					any_color_gt_one = true;
				}
				color = Some(RawColor { rgb: [r, g, b], alpha: None });
				any_vertex_color = true;
				cursor += 3;
			}
		}

		let uv = if flags.has_st
			&& let Some([u, v]) = parse_f32_2(&tokens, cursor)
		{
			Vec2::new(u, v)
		} else {
			Vec2::ZERO
		};

		max_abs = max_abs.max(pos.x.abs()).max(pos.y.abs()).max(pos.z.abs());
		min_p = min_p.min(pos);
		max_p = max_p.max(pos);
		raw_positions.push(pos);
		valid.push(true);
		if flags.has_n {
			normals.push(normal);
		}
		if flags.has_c {
			raw_colors.push(color);
		}
		if flags.has_st {
			uvs.push(uv);
		}
	}

	if verts_read == 0 && n_verts > 0 {
		return if input == Input::Partial {
			Ok(Mesh::default())
		} else {
			Err(Error::Truncated)
		};
	}
	if verts_read < n_verts && input == Input::Complete {
		skipped = skipped.saturating_add(n_verts - verts_read);
	}

	let origin = if max_abs > REBASE_THRESHOLD && min_p.is_finite() && max_p.is_finite() {
		min_p.midpoint(max_p)
	} else {
		DVec3::ZERO
	};
	let mut positions: Vec<Vec3> = raw_positions
		.iter()
		.map(|&p| (p - origin).as_vec3())
		.collect();
	let base_vertex_count = positions.len();

	// Read `n_faces` polygonal faces.
	let mut groups = Groups::default();
	let mut tri = Triangulator::default();
	let mut poly_idx: Vec<u32> = Vec::new();
	let mut poly_pts: Vec<Vec3> = Vec::new();
	let mut tri_local: Vec<u32> = Vec::new();
	let mut face_colors: Vec<Option<RawColor>> = Vec::new();
	let mut split_sources: Vec<u32> = Vec::new();
	let mut faces_ok = 0usize;
	let mut triangles = 0usize;
	let mut lines_count = 0usize;
	let mut points_count = 0usize;
	let mut faces_read = 0usize;
	let mut any_face_color = false;

	for _ in 0..n_faces {
		let Some(line) = lines.next() else {
			break;
		};
		faces_read += 1;
		tokens.clear();
		tokens.extend(line.split_ascii_whitespace());
		let Some(k) = tokens.first().and_then(|t| t.parse::<usize>().ok()) else {
			skipped += 1;
			continue;
		};
		if k == 0 || k > MAX_FACE_VERTS || tokens.len() < 1 + k {
			skipped += 1;
			continue;
		}
		poly_idx.clear();
		poly_pts.clear();
		let mut ok = true;
		for tok in &tokens[1..=k] {
			let Some(vi) = tok.parse::<usize>().ok() else {
				ok = false;
				break;
			};
			if vi >= base_vertex_count || !valid[vi] {
				ok = false;
				break;
			}
			poly_idx.push(vi as u32);
			poly_pts.push(positions[vi]);
		}
		if !ok {
			skipped += 1;
			continue;
		}

		// Optional per-face RGB / RGBA color after the `k` indices.
		let extra = &tokens[1 + k..];
		let fcolor = if extra.len() >= 4
			&& let Some([r, g, b, a]) = parse_f32_4(extra, 0)
		{
			if r > 1.0 || g > 1.0 || b > 1.0 || a > 1.0 {
				any_color_gt_one = true;
			}
			any_face_color = true;
			Some(RawColor { rgb: [r, g, b], alpha: Some(a) })
		} else if extra.len() >= 3
			&& let Some([r, g, b]) = parse_f32_3(extra, 0)
		{
			if r > 1.0 || g > 1.0 || b > 1.0 {
				any_color_gt_one = true;
			}
			any_face_color = true;
			Some(RawColor { rgb: [r, g, b], alpha: None })
		} else {
			None
		};

		// When a face carries its own color, emit dedicated corners so neighbor
		// faces keep their own colors.
		if let Some(fc) = fcolor {
			let start = positions.len() as u32;
			for &vi in &poly_idx {
				let v = vi as usize;
				positions.push(positions[v]);
				if flags.has_n {
					normals.push(normals[v]);
				}
				if flags.has_st {
					uvs.push(uvs[v]);
				}
				split_sources.push(vi);
				face_colors.push(Some(fc));
			}
			for (slot, dst) in poly_idx.iter_mut().enumerate() {
				*dst = start + slot as u32;
			}
		}

		match k {
			1 => {
				groups.target(Primitive::Points, None).push(poly_idx[0]);
				points_count += 1;
			},
			2 => {
				groups
					.target(Primitive::Lines, None)
					.extend([poly_idx[0], poly_idx[1]]);
				lines_count += 1;
			},
			_ => {
				tri_local.clear();
				let count = tri.run(&poly_pts, &mut tri_local);
				if count == 0 {
					skipped += 1;
					continue;
				}
				let dst = groups.target(Primitive::Triangles, None);
				for &corner in &tri_local {
					dst.push(poly_idx[corner as usize]);
				}
				faces_ok += 1;
				triangles += count;
			},
		}
	}

	if faces_read < n_faces && input == Input::Complete {
		skipped = skipped.saturating_add(n_faces - faces_read);
	}

	// Point-only OFF files (e.g. `n_faces == 0`) render as a point cloud.
	if triangles == 0 && lines_count == 0 && points_count == 0 {
		let dst = groups.target(Primitive::Points, None);
		for (v, &ok) in valid.iter().enumerate() {
			if ok {
				dst.push(v as u32);
				points_count += 1;
			}
		}
	}

	let (indices, parts) = groups.finish();

	// Compute smooth area-weighted normals if the file did not provide them.
	let normals = if flags.has_n {
		normals
	} else {
		let mut acc = vec![Vec3::ZERO; base_vertex_count];
		if triangles > 0 {
			let lists = parts
				.iter()
				.filter(|p| p.primitive == Primitive::Triangles)
				.map(|p| &indices[p.range.start as usize..p.range.end as usize]);
			let source = |i: u32| {
				Some(match (i as usize).checked_sub(base_vertex_count) {
					Some(k) => split_sources[k],
					None => i,
				})
			};
			accumulate_normals(&positions, lists, &mut acc, source);
		}
		let mut out: Vec<Vec3> = acc.into_iter().map(unit).collect();
		for &src in &split_sources {
			out.push(out[src as usize]);
		}
		out
	};

	let colors = if any_vertex_color || any_face_color {
		let mut out = Vec::with_capacity(positions.len());
		if flags.has_c {
			for &rc in raw_colors.iter().take(base_vertex_count) {
				out.push(rc.map_or(Rgba8([255; 4]), |rc| rc.to_rgba8(any_color_gt_one)));
			}
		} else {
			out.resize(base_vertex_count, Rgba8([255; 4]));
		}
		for fc in face_colors {
			out.push(fc.map_or(Rgba8([255; 4]), |rc| rc.to_rgba8(any_color_gt_one)));
		}
		Some(out)
	} else {
		None
	};

	let uvs = flags.has_st.then_some(uvs);

	Ok(Mesh {
		positions,
		normals,
		colors,
		uvs,
		indices,
		parts,
		origin,
		stats: Stats {
			vertices: base_vertex_count,
			faces: faces_ok,
			triangles,
			lines: lines_count,
			points: points_count,
			skipped,
		},
		..Mesh::default()
	})
}

/// Parses a vertex position (`x y z`, 4D homogeneous `x y z w`, or `ndim`
/// coordinates) from the start of `tokens`, returning `(position, next_index)`.
fn parse_vertex_pos(tokens: &[&str], ndim: usize, is_4d: bool) -> Option<(DVec3, usize)> {
	if tokens.len() < ndim {
		return None;
	}
	let x = tokens[0].parse::<f64>().ok()?;
	let y = if ndim >= 2 {
		tokens[1].parse::<f64>().ok()?
	} else {
		0.0
	};
	let z = if ndim >= 3 {
		tokens[2].parse::<f64>().ok()?
	} else {
		0.0
	};
	let mut pos = DVec3::new(x, y, z);
	if is_4d {
		let w = tokens[3].parse::<f64>().ok()?;
		if !w.is_finite() || w == 0.0 {
			return None;
		}
		pos /= w;
	}
	pos.is_finite().then_some((pos, ndim))
}

fn parse_f32_2(tokens: &[&str], at: usize) -> Option<[f32; 2]> {
	let a = tokens.get(at)?.parse::<f32>().ok()?;
	let b = tokens.get(at + 1)?.parse::<f32>().ok()?;
	(a.is_finite() && b.is_finite()).then_some([a, b])
}

fn parse_f32_3(tokens: &[&str], at: usize) -> Option<[f32; 3]> {
	let a = tokens.get(at)?.parse::<f32>().ok()?;
	let b = tokens.get(at + 1)?.parse::<f32>().ok()?;
	let c = tokens.get(at + 2)?.parse::<f32>().ok()?;
	(a.is_finite() && b.is_finite() && c.is_finite()).then_some([a, b, c])
}

fn parse_f32_4(tokens: &[&str], at: usize) -> Option<[f32; 4]> {
	let a = tokens.get(at)?.parse::<f32>().ok()?;
	let b = tokens.get(at + 1)?.parse::<f32>().ok()?;
	let c = tokens.get(at + 2)?.parse::<f32>().ok()?;
	let d = tokens.get(at + 3)?.parse::<f32>().ok()?;
	(a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite()).then_some([a, b, c, d])
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Files, Format, parse as parse_any};

	#[test]
	fn plain_off_quad_triangulates() {
		let src = b"OFF\n# unit square\n4 1 0\n0 0 0\n1 0 0\n1 1 0\n0 1 0\n4 0 1 2 3\n";
		assert!(is_off_header(src));
		let mesh = parse_any(Format::Off, src, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.vertices, 4);
		assert_eq!(mesh.stats.faces, 1);
		assert_eq!(mesh.stats.triangles, 2);
		assert_eq!(mesh.parts[0].primitive, Primitive::Triangles);
	}

	#[test]
	fn coff_noff_cnoff_and_stoff_headers() {
		// COFF with 0..255 vertex colors
		let coff = b"COFF\n3 1 0\n0 0 0 255 0 0 255\n1 0 0 0 255 0 255\n0 1 0 0 0 255 255\n3 0 1 2\n";
		assert!(is_off_header(coff));
		let mesh = parse_any(Format::Off, coff, Input::Complete, &Files::default()).unwrap();
		let colors = mesh.colors.as_ref().expect("vertex colors");
		assert_eq!(colors[0], Rgba8([255, 0, 0, 255]));
		assert_eq!(colors[1], Rgba8([0, 255, 0, 255]));
		assert_eq!(colors[2], Rgba8([0, 0, 255, 255]));

		// NOFF with vertex normals
		let noff = b"NOFF\n3 1 0\n0 0 0 0 0 2\n1 0 0 0 0 2\n0 1 0 0 0 2\n3 0 1 2\n";
		let mesh = parse_any(Format::Off, noff, Input::Complete, &Files::default()).unwrap();
		assert!((mesh.normals[0].z - 1.0).abs() < 1e-5);

		// CNOFF with normals + float colors
		let cnoff =
			b"CNOFF\n3 1 0\n0 0 0 0 0 1 1.0 0.5 0.0\n1 0 0 0 0 1 0.0 1.0 0.0\n0 1 0 0 0 1 0.0 0.0 1.0\n3 0 1 2\n";
		let mesh = parse_any(Format::Off, cnoff, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.colors.as_ref().unwrap()[0], Rgba8([255, 128, 0, 255]));
		assert!((mesh.normals[0].z - 1.0).abs() < 1e-5);

		// STOFF with texture coordinates
		let stoff = b"STOFF\n3 1 0\n0 0 0 0.0 0.0\n1 0 0 1.0 0.0\n0 1 0 0.5 1.0\n3 0 1 2\n";
		let mesh = parse_any(Format::Off, stoff, Input::Complete, &Files::default()).unwrap();
		let uvs = mesh.uvs.as_ref().expect("uvs");
		assert_eq!(uvs[2], Vec2::new(0.5, 1.0));
	}

	#[test]
	fn per_face_colors_and_concave_ngon() {
		// Concave L-shape (6 vertices -> 4 triangles) with per-face color.
		let src =
			b"OFF\n6 1 0\n0 0 0\n2 0 0\n2 1 0\n1 1 0\n1 2 0\n0 2 0\n6 0 1 2 3 4 5 0.0 1.0 0.5\n";
		let mesh = parse_any(Format::Off, src, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 4);
		let colors = mesh.colors.as_ref().expect("face colors");
		assert_eq!(*colors.last().unwrap(), Rgba8([0, 255, 128, 255]));
	}

	#[test]
	fn four_off_homogeneous_and_point_only() {
		let src = b"4OFF\n2 0 0\n2 4 6 2\n4 8 12 4\n";
		assert!(is_off_header(src));
		let mesh = parse_any(Format::Off, src, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.points, 2);
		assert_eq!(mesh.parts[0].primitive, Primitive::Points);
		assert_eq!(mesh.positions[0], Vec3::new(1.0, 2.0, 3.0));
	}

	#[test]
	fn truncated_corrupt_and_empty_off() {
		assert!(!is_off_header(b"OFF duty today\n"));
		assert!(matches!(
			parse_any(Format::Off, b"", Input::Complete, &Files::default()),
			Err(Error::Empty)
		));
		assert!(matches!(
			parse_any(Format::Off, b"NOTOFF\n3 1 0\n", Input::Complete, &Files::default()),
			Err(Error::Malformed(_))
		));
		assert!(matches!(
			parse_any(Format::Off, b"OFF\n10 5 0\n", Input::Complete, &Files::default()),
			Err(Error::Truncated)
		));
		assert!(matches!(
			parse_any(Format::Off, b"OFF\n-1 0 0\n", Input::Complete, &Files::default()),
			Err(Error::Malformed(_))
		));
		assert!(matches!(
			parse_any(Format::Off, b"OFF BINARY\n", Input::Complete, &Files::default()),
			Err(Error::Unsupported(_))
		));
		// OOM guard on absurd vertex count
		assert!(matches!(
			parse_any(Format::Off, b"OFF\n999999999 0 0\n", Input::Complete, &Files::default()),
			Err(Error::Malformed(_))
		));
	}
}
