use std::fmt::Write;

use super::*;

/// A Z-up corner in the file.
type Corner = Vec3;

/// The unit cube's 12 triangles in file (Z-up) space, wound outward.
fn cube() -> Vec<[Corner; 3]> {
	const fn p(x: f32, y: f32, z: f32) -> Corner {
		Vec3::new(x, y, z)
	}
	let quads: [[Corner; 4]; 6] = [
		[p(0.0, 0.0, 0.0), p(0.0, 1.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 0.0, 0.0)],
		[p(0.0, 0.0, 1.0), p(1.0, 0.0, 1.0), p(1.0, 1.0, 1.0), p(0.0, 1.0, 1.0)],
		[p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0), p(0.0, 0.0, 1.0)],
		[p(0.0, 1.0, 0.0), p(0.0, 1.0, 1.0), p(1.0, 1.0, 1.0), p(1.0, 1.0, 0.0)],
		[p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0), p(0.0, 1.0, 1.0), p(0.0, 1.0, 0.0)],
		[p(1.0, 0.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 1.0, 1.0), p(1.0, 0.0, 1.0)],
	];
	quads
		.iter()
		.flat_map(|[a, b, c, d]| [[*a, *b, *c], [*a, *c, *d]])
		.collect()
}

/// ASCII STL of one solid `name` with `triangles`.
fn ascii_text(name: &str, triangles: &[[Corner; 3]]) -> String {
	let mut out = format!("solid {name}\n");
	for t in triangles {
		out.push_str("  facet normal 0 0 0\n    outer loop\n");
		for p in t {
			writeln!(out, "      vertex {:e} {:e} {:e}", p.x, p.y, p.z).expect("writes");
		}
		out.push_str("    endloop\n  endfacet\n");
	}
	writeln!(out, "endsolid {name}").expect("writes");
	out
}

/// Binary STL: `header` padded with spaces, `declared` (default: the facet
/// count) and the records.
fn binary_bytes(header: &[u8], declared: Option<u32>, facets: &[([Corner; 3], u16)]) -> Vec<u8> {
	let mut out = vec![b' '; 80];
	out[..header.len()].copy_from_slice(header);
	out.extend(declared.unwrap_or(facets.len() as u32).to_le_bytes());
	for (corners, attribute) in facets {
		out.extend([0; 12]);
		for v in corners.iter().flat_map(|p| p.to_array()) {
			out.extend(v.to_le_bytes());
		}
		out.extend(attribute.to_le_bytes());
	}
	out
}

/// Plain binary facets.
fn plain(triangles: &[[Corner; 3]]) -> Vec<([Corner; 3], u16)> {
	triangles.iter().map(|t| (*t, 0)).collect()
}

fn complete(bytes: &[u8]) -> Mesh {
	parse(bytes, Input::Complete).expect("parses")
}

/// Every triangle's corners, in index order.
fn triangles(mesh: &Mesh) -> Vec<[Corner; 3]> {
	mesh
		.indices
		.as_chunks::<3>()
		.0
		.iter()
		.map(|t| t.map(|i| mesh.positions[i as usize]))
		.collect()
}

/// Each triangle's first corner color.
fn facet_colors(mesh: &Mesh) -> Vec<Rgba8> {
	let colors = mesh.colors.as_ref().expect("colored");
	mesh
		.indices
		.iter()
		.step_by(3)
		.map(|&i| colors[i as usize])
		.collect()
}

/// The unit cube welds to 8 flat-shaded vertices, every face wound outward
/// about its Y-up center.
fn assert_cube(mesh: &Mesh) {
	assert_eq!(mesh.stats.triangles, 12);
	assert_eq!(mesh.stats.faces, 12);
	assert_eq!(mesh.stats.skipped, 0);
	assert_eq!(mesh.positions.len(), 8);
	assert_eq!(mesh.stats.vertices, 8);
	assert!(mesh.normals.iter().all(|n| *n == Vec3::ZERO));
	let center = Vec3::new(0.5, 0.5, -0.5);
	for [a, b, c] in triangles(mesh) {
		let n = (b - a).cross(c - a);
		let out: f32 = (0..3)
			.map(|i| n[i] * (((a[i] + b[i] + c[i]) / 3.0) - center[i]))
			.sum();
		assert!(out > 0.0, "inward triangle {a:?} {b:?} {c:?}");
	}
}

#[test]
fn ascii_cube_welds_flat_and_stands_y_up() {
	let mesh = complete(ascii_text("cube", &cube()).as_bytes());
	assert_cube(&mesh);
	assert_eq!(mesh.materials.len(), 1);
	assert_eq!(mesh.materials[0].name, "cube");
	let bounds = mesh.bounds().expect("bounds");
	assert_eq!((bounds.min.to_array(), bounds.max.to_array()), ([0.0, 0.0, -1.0], [1.0, 1.0, 0.0]));
}

#[test]
fn z_up_becomes_y_up() {
	let text = "solid\nfacet normal 0 0 1\nouter loop\nvertex 0 0 5\nvertex 1 0 5\nvertex 0 2 \
	            5\nendloop\nendfacet\nendsolid\n";
	let mesh = complete(text.as_bytes());
	assert_eq!(triangles(&mesh), [[
		Vec3::new(0.0, 5.0, 0.0),
		Vec3::new(1.0, 5.0, 0.0),
		Vec3::new(0.0, 5.0, -2.0)
	]]);
	assert!(
		mesh
			.positions
			.iter()
			.flat_map(|p| p.to_array())
			.all(|c| c.to_bits() != (-0.0f32).to_bits())
	);
}

#[test]
fn ascii_tolerates_case_whitespace_crlf_and_missing_statements() {
	let text = "\u{feff}SOLID\r\n\tFACET NORMAL 0.0E+00 0 1\r\n  OUTER LOOP\r\nVERTEX 0 0 \
	            0\r\nVertex 1.0e0 0 0\r\nvertex 0 1E0 0\r\n ENDLOOP\r\nENDFACET\r\nfacet normal 0 \
	            0 1 vertex 1 0 0 vertex 1 1 0 vertex 0 1 0 endfacet\r\nfacet normal 0 0 \
	            1\r\nvertex 2 0 0\r\nvertex 3 0 0\r\nvertex 2 1 0\r\nfacet normal nan nan \
	            nan\r\nouter loop\r\nvertex 5 0 0\r\nvertex 6 0 0\r\nvertex 5 1 \
	            0\r\nendloop\r\nendfacet\r\nENDSOLID";
	let mesh = complete(text.as_bytes());
	assert_eq!(mesh.stats.triangles, 4);
	assert_eq!(mesh.stats.skipped, 0);
	assert_eq!(mesh.materials[0].name, "");
}

#[test]
fn ascii_without_solid_line_reads_without_material() {
	let text = "facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 \
	            0\nendloop\nendfacet\n";
	let mesh = complete(text.as_bytes());
	assert_eq!(mesh.stats.triangles, 1);
	assert!(mesh.materials.is_empty());
	assert_eq!(mesh.parts[0].material, None);
}

#[test]
fn every_solid_is_its_own_named_material() {
	let tri = [[Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)]];
	let far = [[Vec3::new(5.0, 0.0, 0.0), Vec3::new(6.0, 0.0, 0.0), Vec3::new(5.0, 1.0, 0.0)]];
	let text = format!(
		"{}solid empty\nendsolid empty\n{}{}",
		ascii_text("Red Part", &tri),
		ascii_text("blue", &far),
		ascii_text("blue", &tri)
	);
	let mesh = complete(text.as_bytes());
	let names: Vec<&str> = mesh.materials.iter().map(|m| m.name.as_str()).collect();
	assert_eq!(names, ["Red Part", "blue", "blue"]);
	let materials: Vec<Option<usize>> = mesh.parts.iter().map(|p| p.material).collect();
	assert_eq!(materials, [Some(0), Some(1), Some(2)]);
	assert_eq!(mesh.stats.triangles, 3);
}

#[test]
fn polygon_facets_triangulate() {
	let quad = "solid\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 1 1 \
	            0\nvertex 0 1 0\nendloop\nendfacet\n";
	let l = "facet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 2 1 0\nvertex 1 1 \
	         0\nvertex 1 2 0\nvertex 0 2 0\nendloop\nendfacet\nendsolid\n";
	let mesh = complete(format!("{quad}{l}").as_bytes());
	assert_eq!(mesh.stats.faces, 2);
	assert_eq!(mesh.stats.triangles, 6);
	// The L's notch (1.5, 1.5) stays empty: its triangles cover 3 units.
	let area: f32 = triangles(&mesh)[2..]
		.iter()
		.map(|[a, b, c]| ((b[0] - a[0]) * (c[2] - a[2]) - (b[2] - a[2]) * (c[0] - a[0])).abs() / 2.0)
		.sum();
	assert_eq!(area, 3.0);
}

#[test]
fn ascii_broken_degenerate_and_short_facets_are_skipped() {
	let text = "solid s\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 \
	            0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 1 \
	            1\nvertex 2 2 2\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 \
	            0\nvertex 1 0 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter loop\nvertex 0 0 \
	            nan\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nfacet normal 0 0 1\nouter \
	            loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid s\n";
	let mesh = complete(text.as_bytes());
	assert_eq!(mesh.stats.triangles, 1);
	assert_eq!(mesh.stats.skipped, 4);
	assert_eq!(mesh.positions.len(), 3);
}

#[test]
fn partial_input_never_yields_a_cut_facet() {
	let mut tris = cube();
	tris.truncate(3);
	tris[1][2] = Vec3::new(1.25e-3, 1.0, 0.5);
	let text = ascii_text("part", &tris).replace('\n', "\r\n");
	let full = triangles(&complete(text.as_bytes()));
	assert_eq!(full.len(), 3);
	let mut seen = 0;
	for cut in 0..=text.len() {
		let mesh = parse(&text.as_bytes()[..cut], Input::Partial).expect("partial parses");
		let got = triangles(&mesh);
		assert_eq!(got, full[..got.len()], "cut at {cut}");
		assert!(got.len() >= seen, "cut at {cut} lost facets");
		assert_eq!(mesh.stats.skipped, 0, "cut at {cut}");
		seen = got.len();
	}
	assert_eq!(seen, 3);
}

#[test]
fn binary_cube() {
	let bytes = binary_bytes(b"binary cube", None, &plain(&cube()));
	let mesh = complete(&bytes);
	assert_cube(&mesh);
	assert!(mesh.colors.is_none());
	assert!(mesh.materials.is_empty());
}

#[test]
fn solid_prefixed_binary_is_binary() {
	let bytes = binary_bytes(b"solid cube exported by a CAD tool", None, &plain(&cube()));
	assert_cube(&complete(&bytes));
	// Wrong size, but the records hold bytes text never has.
	let mut longer = bytes;
	longer.push(b'\n');
	assert_cube(&complete(&longer));
}

#[test]
fn record_count_follows_the_data() {
	let records = plain(&cube());
	assert_cube(&complete(&binary_bytes(b"", Some(0), &records)));
	assert_cube(&complete(&binary_bytes(b"", Some(5), &records)));
}

#[test]
fn truncated_binary_keeps_whole_triangles() {
	let bytes = binary_bytes(b"", None, &plain(&cube()));
	let cut = &bytes[..84 + 5 * 50 + 20];
	let mesh = complete(cut);
	assert_eq!(mesh.stats.triangles, 5);
	assert_eq!(mesh.stats.skipped, 7);
	let partial = parse(cut, Input::Partial).expect("partial parses");
	assert_eq!(partial.stats.triangles, 5);
	assert_eq!(partial.stats.skipped, 0);
	assert!(matches!(parse(&bytes[..84 + 30], Input::Complete), Err(Error::Truncated)));
	assert!(matches!(parse(&bytes[..40], Input::Complete), Err(Error::Truncated)));
	assert!(
		parse(&bytes[..84 + 30], Input::Partial)
			.expect("partial")
			.is_empty()
	);
	assert!(
		parse(&bytes[..40], Input::Partial)
			.expect("partial")
			.is_empty()
	);
	assert!(complete(&binary_bytes(b"", None, &[])).is_empty());
}

#[test]
fn binary_degenerate_and_non_finite_facets_are_skipped() {
	let good = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
	let facets = [
		(good, 0),
		([Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0), Vec3::new(3.0, 3.0, 3.0)], 0),
		([Vec3::ZERO, Vec3::ZERO, Vec3::new(0.0, 1.0, 0.0)], 0),
		([Vec3::new(f32::NAN, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)], 0),
		([Vec3::ZERO, Vec3::new(f32::INFINITY, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)], 0),
	];
	let mesh = complete(&binary_bytes(b"", None, &facets));
	assert_eq!(mesh.stats.triangles, 1);
	assert_eq!(mesh.stats.skipped, 4);
	assert_eq!(mesh.positions.len(), 3);
}

#[test]
fn viscam_colors_color_facets_with_bit_15() {
	let tris = cube();
	let red = FLAG | (31 << 10);
	let teal = FLAG | (16 << 5) | 31;
	let facets = [(tris[0], red), (tris[1], 0), (tris[2], teal)];
	let mesh = complete(&binary_bytes(b"VisCAM", None, &facets));
	assert_eq!(mesh.parts.len(), 2);
	assert_eq!(mesh.parts[0].material, Some(0));
	assert_eq!(mesh.parts[1].material, None);
	assert_eq!(mesh.materials[0].diffuse, Some([1.0; 3]));
	// Parts group the colored facets first.
	assert_eq!(facet_colors(&mesh), [Rgba8([255, 0, 0, 255]), Rgba8([0, 132, 255, 255]), WHITE]);
}

#[test]
fn magics_colors_use_the_header_color_unless_bit_15_is_clear() {
	let tris = cube();
	let mut header = b"COLOR=".to_vec();
	header.extend([0, 0, 255, 255]);
	let facets = [(tris[0], FLAG), (tris[1], 31), (tris[2], 31 << 10)];
	let mesh = complete(&binary_bytes(&header, None, &facets));
	assert_eq!(mesh.materials.len(), 1);
	assert_eq!(mesh.materials[0].diffuse, Some([1.0; 3]));
	assert!(mesh.parts.iter().all(|p| p.material == Some(0)));
	assert_eq!(facet_colors(&mesh), [
		Rgba8([0, 0, 255, 255]),
		Rgba8([255, 0, 0, 255]),
		Rgba8([0, 0, 255, 255])
	]);
	// Every facet takes the object color: the material carries it.
	let all = [(tris[0], FLAG), (tris[1], FLAG | 31)];
	let mesh = complete(&binary_bytes(&header, None, &all));
	assert!(mesh.colors.is_none());
	assert_eq!(mesh.materials[0].diffuse, Some([0.0, 0.0, 1.0]));
	assert_eq!(mesh.materials[0].specular, None);
}

#[test]
fn magics_material_diffuse_beats_color_and_sets_specular() {
	let tris = cube();
	let mut header = b"solid x COLOR=".to_vec();
	header.extend([255, 0, 0, 255]);
	header.extend(b",MATERIAL=");
	header.extend([0, 255, 0, 255, 255, 255, 255, 255, 10, 10, 10, 255]);
	let facets = [(tris[0], FLAG), (tris[1], FLAG)];
	let mesh = complete(&binary_bytes(&header, None, &facets));
	let m = &mesh.materials[0];
	assert_eq!(m.diffuse, Some([0.0, 1.0, 0.0]));
	assert_eq!(m.specular, Some([1.0; 3]));
	assert_eq!(mesh.stats.triangles, 2);
}

#[test]
fn large_binary_parses_every_facet_and_shares_positions() {
	const N: usize = 224;
	let mut facets = Vec::with_capacity(N * N * 2);
	for i in 0..N {
		for j in 0..N {
			let (x, y) = (i as f32, j as f32);
			let (a, b) = (Vec3::new(x, y, 0.0), Vec3::new(x + 1.0, y, 0.0));
			let (c, d) = (Vec3::new(x + 1.0, y + 1.0, 0.0), Vec3::new(x, y + 1.0, 0.0));
			facets.push(([a, b, c], 0));
			facets.push(([a, c, d], 0));
		}
	}
	let bytes = binary_bytes(b"grid", None, &facets);
	let mesh = complete(&bytes);
	assert_eq!(mesh.stats.triangles, 100_352);
	assert_eq!(mesh.positions.len(), (N + 1) * (N + 1));
}
