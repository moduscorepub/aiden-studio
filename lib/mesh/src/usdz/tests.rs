use aiden_archive::zip::Builder;

use super::*;
use crate::Map;

/// A PNG's signature, standing in for a texture (nothing decodes it here).
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nwood";

/// A layer with one textured triangle under `/Root` whose texture file is
/// `texture`, and Reality Composer prims a viewer ignores.
fn textured(texture: &str) -> String {
	format!(
		r#"#usda 1.0
(
	defaultPrim = "Root"
	upAxis = "Y"
)
def Xform "Root" (
	prepend apiSchemas = ["Preliminary_AnchoringAPI"]
)
{{
	def Mesh "Tri" (
		prepend apiSchemas = ["MaterialBindingAPI"]
	)
	{{
		int[] faceVertexCounts = [3]
		int[] faceVertexIndices = [0, 1, 2]
		point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]
		texCoord2f[] primvars:st = [(0, 0), (1, 0), (0, 1)] (
			interpolation = "vertex"
		)
		rel material:binding = </Root/Mat>
	}}
	def Material "Mat"
	{{
		token outputs:surface.connect = </Root/Mat/Surface.outputs:surface>
		def Shader "Surface"
		{{
			uniform token info:id = "UsdPreviewSurface"
			color3f inputs:diffuseColor.connect = </Root/Mat/Tex.outputs:rgb>
			token outputs:surface
		}}
		def Shader "Tex"
		{{
			uniform token info:id = "UsdUVTexture"
			asset inputs:file = @{texture}@
			float2 inputs:st.connect = </Root/Mat/St.outputs:result>
			float3 outputs:rgb
		}}
		def Shader "St"
		{{
			uniform token info:id = "UsdPrimvarReader_float2"
			token inputs:varname = "st"
			float2 outputs:result
		}}
	}}
	def Preliminary_Behavior "OnTap"
	{{
	}}
	def RealityKitComponent "Collider"
	{{
	}}
}}
"#
	)
}

/// A layer whose `/Root` references the default prim of `asset`.
fn referencing(asset: &str) -> String {
	format!(
		"#usda 1.0\n(\n\tdefaultPrim = \"Root\"\n)\ndef Xform \"Root\" (\n\tprepend references = \
		 @{asset}@\n)\n{{\n}}\n"
	)
}

/// The diffuse map of the first material that has one.
fn diffuse(mesh: &Mesh) -> &Map {
	mesh
		.materials
		.iter()
		.find_map(|material| material.diffuse_map.as_ref())
		.unwrap()
}

/// Asserts `map` is the encoded image `name` holding `bytes`.
fn assert_encoded(map: &Map, name: &str, bytes: &[u8]) {
	match &map.source {
		MapSource::Encoded { name: n, bytes: b } => {
			assert_eq!(n, name);
			assert_eq!(&**b, bytes);
		},
		other => panic!("not encoded: {other:?}"),
	}
}

#[test]
fn usda_root_with_texture_entry() {
	let package = Builder::new()
		.stored("scene.usda", textured("textures/wood.png").as_bytes())
		.stored("textures/wood.png", PNG)
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert_eq!(mesh.stats.skipped, 0);
	assert!(mesh.requires.is_empty());
	assert_encoded(diffuse(&mesh), "textures/wood.png", PNG);
}

#[test]
fn deflated_entries_are_tolerated() {
	let package = Builder::new()
		.deflated("scene.usda", textured("wood.png").as_bytes())
		.deflated("wood.png", PNG)
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert_encoded(diffuse(&mesh), "wood.png", PNG);
}

#[test]
fn layers_in_subfolders_anchor_their_textures() {
	let package = Builder::new()
		.stored("scene.usda", referencing("parts/part.usda").as_bytes())
		.stored("parts/part.usda", textured("../maps/wood.png").as_bytes())
		.stored("maps/wood.png", PNG)
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert_encoded(diffuse(&mesh), "maps/wood.png", PNG);
}

#[test]
fn usdc_root_composes() {
	let package = Builder::new()
		.stored("model.usdc", &crate::usd::tests::crate_triangle())
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert_eq!(mesh.positions.len(), 3);
}

#[test]
fn usdc_default_layer_opens() {
	let inner = Builder::new()
		.stored("scene.usdc", b"PXR-USDC\x00\x08")
		.stored("tex.png", PNG)
		.finish(b"");
	let mut files = Files::default();
	files.insert("ar/model.usdz", Arc::from(inner));
	let resolver = Resolver::new(&files);
	match resolver.fetch("ar/model.usdz") {
		Asset::Found { id, bytes } => {
			assert_eq!(id, "ar/model.usdz[scene.usdc]");
			assert!(bytes.starts_with(b"PXR-USDC"));
			assert_eq!(anchor(&id, "tex.png"), "ar/model.usdz[tex.png]");
		},
		_ => panic!("the package's default layer is not found"),
	}
	assert!(matches!(resolver.fetch("ar/model.usdz[tex.png]"), Asset::Found { .. }));
}

#[test]
fn nested_package_composes_with_its_own_textures() {
	let inner = Builder::new()
		.stored("inner.usda", textured("tex/wood.png").as_bytes())
		.stored("tex/wood.png", PNG)
		.finish(b"");
	let outer = Builder::new()
		.stored("scene.usda", referencing("assets/chair.usdz").as_bytes())
		.stored("assets/chair.usdz", &inner)
		.finish(b"");
	let mesh = parse(&outer, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert_encoded(diffuse(&mesh), "tex/wood.png", PNG);
}

#[test]
fn package_relative_asset_paths() {
	let images = Builder::new().stored("images/a.png", PNG).finish(b"");
	let package = Builder::new()
		.stored("scene.usda", textured("images.usdz[images/a.png]").as_bytes())
		.stored("images.usdz", &images)
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_encoded(diffuse(&mesh), "images/a.png", PNG);
}

#[test]
fn external_files_come_through_the_outer_files() {
	let package = Builder::new()
		.stored("scene.usda", referencing("../shared/chair.usda").as_bytes())
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	// The package is a folder of its own: `..` leaves it for the model's.
	assert_eq!(mesh.requires, ["shared/chair.usda"]);
	let mut files = Files::default();
	files.insert("shared/chair.usda", Arc::from(textured("wood.png").into_bytes()));
	let mesh = parse(&package, Input::Complete, &files).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	// Beside the external layer, not in the package: the viewer loads it.
	match &diffuse(&mesh).source {
		MapSource::Files(candidates) => assert_eq!(candidates[0], "shared/wood.png"),
		other => panic!("not a file: {other:?}"),
	}
}

#[test]
fn packages_outside_are_required_then_embedded() {
	let images = Builder::new().stored("a.png", PNG).finish(b"");
	let package = Builder::new()
		.stored("scene.usda", textured("../lib/images.usdz[a.png]").as_bytes())
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.requires, ["lib/images.usdz"]);
	let mut files = Files::default();
	files.insert("lib/images.usdz", Arc::from(images));
	let mesh = parse(&package, Input::Complete, &files).unwrap();
	assert!(mesh.requires.is_empty());
	assert_encoded(diffuse(&mesh), "a.png", PNG);
}

#[test]
fn missing_entry_drops_the_map() {
	let package = Builder::new()
		.stored("scene.usda", textured("gone.png").as_bytes())
		.finish(b"");
	let mesh = parse(&package, Input::Complete, &Files::default()).unwrap();
	assert_eq!(mesh.stats.triangles, 1);
	assert!(mesh.materials.iter().all(|m| m.diffuse_map.is_none()));
	assert!(mesh.requires.is_empty());
}

#[test]
fn broken_packages_are_malformed() {
	let package = Builder::new()
		.stored("scene.usda", textured("wood.png").as_bytes())
		.finish(b"");
	let malformed = |bytes: &[u8]| {
		matches!(parse(bytes, Input::Complete, &Files::default()), Err(Error::Malformed(_)))
	};
	assert!(malformed(&package[..package.len() / 2]));
	assert!(malformed(&package[..package.len() - 3]));
	assert!(malformed(b"PK\x03\x04"));
	let mut crc = package.clone();
	crc[40] ^= 0x20;
	assert!(malformed(&crc));
	let empty = Builder::new().finish(b"");
	assert!(malformed(&empty));
	let texture_first = Builder::new()
		.stored("wood.png", PNG)
		.stored("scene.usda", textured("wood.png").as_bytes())
		.finish(b"");
	assert!(malformed(&texture_first));
	let partial = parse(&package[..package.len() / 2], Input::Partial, &Files::default());
	assert!(partial.unwrap().is_empty());
}

#[test]
fn anchoring() {
	assert_eq!(anchor("", "tex.png"), "tex.png");
	assert_eq!(anchor("models/a.usda", "./tex/b.png"), "models/tex/b.png");
	assert_eq!(anchor("models/a.usda", "/abs/b.png"), "/abs/b.png");
	assert_eq!(anchor("[scene.usda]", "tex.png"), "[tex.png]");
	assert_eq!(anchor("[sub/a.usda]", "../tex.png"), "[tex.png]");
	assert_eq!(anchor("[sub/a.usda]", "../../tex.png"), "tex.png");
	assert_eq!(anchor("[a.usda]", "../../tex.png"), "../tex.png");
	assert_eq!(anchor("dir/p.usdz[a.usda]", "../x.usda"), "dir/x.usda");
	assert_eq!(anchor("[a.usda]", "in.usdz[img/b.png]"), "[in.usdz[img/b.png]]");
	assert_eq!(anchor("dir/p.usdz[q.usdz[s/c.usda]]", "d.png"), "dir/p.usdz[q.usdz[s/d.png]]");
	assert_eq!(anchor("p.usdz[q.usdz[c.usda]]", "../d.png"), "p.usdz[d.png]");
	assert_eq!(anchor("[a.usda]", "C:\\tex\\b.png"), "C:/tex/b.png");
	assert_eq!(anchor("[a.usda]", "  "), "");
	let deep = format!("{}x{}", "a.usdz[".repeat(40), "]".repeat(40));
	assert_eq!(anchor(&deep, "y.png"), "");
	assert!(matches!(Resolver::new(&Files::default()).fetch(&deep), Asset::Absent));
}

#[test]
fn fetch_answers() {
	let inner = Builder::new().stored("c.usda", b"#usda 1.0\n").finish(b"");
	let outer = Builder::new()
		.stored("a.usda", b"#usda 1.0\n")
		.stored("b.usdz", &inner)
		.finish(b"");
	let mut files = Files::default();
	files.insert("p.usdz", Arc::from(outer));
	files.mark_absent("gone.usdz");
	let resolver = Resolver::new(&files);
	let found = |id: &str| match resolver.fetch(id) {
		Asset::Found { id, .. } => Some(id),
		_ => None,
	};
	assert_eq!(found("p.usdz").as_deref(), Some("p.usdz[a.usda]"));
	assert_eq!(found("p.usdz[b.usdz]").as_deref(), Some("p.usdz[b.usdz[c.usda]]"));
	assert_eq!(found("p.usdz[b.usdz[c.usda]]").as_deref(), Some("p.usdz[b.usdz[c.usda]]"));
	assert!(matches!(resolver.fetch("p.usdz[missing.usda]"), Asset::Absent));
	assert!(matches!(resolver.fetch("gone.usdz[x.usda]"), Asset::Absent));
	assert!(matches!(resolver.fetch("[x.usda]"), Asset::Absent));
	assert!(
		matches!(resolver.fetch("other.usdz[x.usda]"), Asset::Unknown(path) if path == "other.usdz")
	);
}
