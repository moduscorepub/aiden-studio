//! `UsdShade` materials: the surface shader a `Material` outputs —
//! `UsdPreviewSurface`, or `MaterialX` `standard_surface`, `gltf_pbr`,
//! `open_pbr_surface` and `UsdPreviewSurface` node definitions — with its
//! inputs followed through connections (material interface inputs, node
//! graph outputs) to values and texture nodes: `UsdUVTexture` and `MaterialX`
//! images, their texture coordinates from `UsdPrimvarReader_float2`
//! (`varname`), `ND_texcoord`/`ND_geompropvalue` and their transforms
//! (`UsdTransform2d`, `ND_place2d`, tiled image tiling and offset).

use std::rc::Rc;

use aiden_math::{Vec2, Vec4};

use super::{
	compose::{Index, Stage, search_path},
	layer::{Name, Value},
};
use crate::{AlphaMode, Channel, Map, MapSource, Material, Pbr, Wrap, usdz::anchor};

/// A material read for the meshes bound to it.
#[derive(Clone, Debug)]
pub struct Shaded {
	/// The material.
	pub material: Material,
	/// The primvars its maps read texture coordinates from: uv set 0, then
	/// 1.
	pub uv_sets:  Vec<Box<str>>,
	/// A color primvar the diffuse reads (`UsdPrimvarReader_float3`/`4` on the
	/// diffuse color): drawn as vertex colors.
	pub color:    Option<Box<str>>,
}

/// Linear to sRGB, unclamped above 1 (emission).
pub fn srgb(c: f64) -> f32 {
	let c = c.max(0.0);
	let s = if c <= 0.003_130_8 {
		12.92 * c
	} else {
		1.055 * c.powf(1.0 / 2.4) - 0.055
	};
	s as f32
}

/// Linear RGB to sRGB.
pub fn srgb3(c: [f64; 3]) -> [f32; 3] {
	c.map(srgb)
}

/// What an input resolves to.
enum Input {
	/// Unauthored.
	None,
	/// A value.
	Value(Value),
	/// An output of a shader node.
	Node(Node),
}

/// A shader node output an input connects to.
struct Node {
	/// The shader's index.
	index:  Rc<Index>,
	/// Its `info:id`.
	id:     Box<str>,
	/// The output name (`outputs:rgb`).
	output: Box<str>,
}

/// What a shader id names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
	/// `UsdPreviewSurface` (or its `MaterialX` definition).
	Preview,
	/// `MaterialX` `standard_surface`.
	Standard,
	/// `MaterialX` `gltf_pbr`.
	Gltf,
	/// `MaterialX` `open_pbr_surface`.
	OpenPbr,
	/// `UsdUVTexture`.
	UvTexture,
	/// `MaterialX` `image` (tiled or not).
	Image(bool),
	/// `UsdPrimvarReader_*`.
	PrimvarReader,
	/// `UsdTransform2d`.
	Transform2d,
	/// `MaterialX` `texcoord`.
	TexCoord,
	/// `MaterialX` `geompropvalue`.
	GeomProp,
	/// `MaterialX` `place2d`.
	Place2d,
	/// `MaterialX` `normalmap`.
	NormalMap,
	/// Anything else.
	Other,
}

/// The kind of shader `id` names.
fn kind(id: &str) -> Kind {
	let nd = id.strip_prefix("ND_");
	let is = |prefix: &str| id == prefix || nd.is_some_and(|n| n.starts_with(prefix));
	if is("UsdPreviewSurface") {
		Kind::Preview
	} else if is("standard_surface") {
		Kind::Standard
	} else if is("gltf_pbr") {
		Kind::Gltf
	} else if is("open_pbr_surface") {
		Kind::OpenPbr
	} else if is("UsdUVTexture") {
		Kind::UvTexture
	} else if nd.is_some_and(|n| n.starts_with("tiledimage")) {
		Kind::Image(true)
	} else if nd.is_some_and(|n| n.starts_with("image") || n.starts_with("gltf_image")) {
		Kind::Image(false)
	} else if id.starts_with("UsdPrimvarReader")
		|| nd.is_some_and(|n| n.starts_with("UsdPrimvarReader"))
	{
		Kind::PrimvarReader
	} else if is("UsdTransform2d") {
		Kind::Transform2d
	} else if nd.is_some_and(|n| n.starts_with("texcoord")) {
		Kind::TexCoord
	} else if nd.is_some_and(|n| n.starts_with("geompropvalue")) {
		Kind::GeomProp
	} else if nd.is_some_and(|n| n.starts_with("place2d")) {
		Kind::Place2d
	} else if nd.is_some_and(|n| n.starts_with("normalmap")) {
		Kind::NormalMap
	} else {
		Kind::Other
	}
}

/// Texture coordinates a texture reads: the primvar and the transform.
#[derive(Clone, Debug)]
struct Uv {
	/// The primvar (None: the default `st`).
	var:      Option<Box<str>>,
	/// Scale, rotation (radians), offset.
	scale:    Vec2,
	rotation: f32,
	offset:   Vec2,
}

impl Default for Uv {
	fn default() -> Self {
		Self { var: None, scale: Vec2::ONE, rotation: 0.0, offset: Vec2::ZERO }
	}
}

/// A texture an input reads.
struct Tex {
	/// The map (source, wrap, transform, channel, uv set).
	map:   Map,
	/// `inputs:scale` (`UsdUVTexture`), RGBA.
	scale: Vec4,
	/// `inputs:bias`.
	bias:  Vec4,
}

/// Reads materials off a stage.
pub struct Shader<'s, 'r, 'a> {
	/// The stage.
	pub stage: &'s mut Stage<'r, 'a>,
	/// Primvars the maps read, in uv-set order.
	uv_sets:   Vec<Box<str>>,
}

/// Fallbacks of `UsdPreviewSurface` inputs that are colors.
const PREVIEW_DIFFUSE: [f64; 3] = [0.18; 3];

impl<'s, 'r, 'a> Shader<'s, 'r, 'a> {
	/// A reader over `stage`.
	pub const fn new(stage: &'s mut Stage<'r, 'a>) -> Self {
		Self { stage, uv_sets: Vec::new() }
	}

	/// The material at `path`, or None when it has no surface this reads
	/// (the gprim then shows its display color).
	pub fn material(&mut self, path: &[Name]) -> Option<Shaded> {
		self.uv_sets.clear();
		let index = self.stage.prim_at(path)?;
		let name = path
			.last()
			.map_or_default(|&n| self.stage.names.text(n))
			.to_owned();
		let mut outputs = vec!["outputs:surface".to_owned(), "outputs:mtlx:surface".to_owned()];
		for prop in self.stage.property_names(&index) {
			if prop.starts_with("outputs:")
				&& prop.ends_with(":surface")
				&& !outputs.iter().any(|o| o == prop)
			{
				outputs.push(prop.to_owned());
			}
		}
		for output in outputs {
			let Input::Node(node) = self.follow(&index, &output) else {
				continue;
			};
			let mut material = Material::defined(name.clone());
			let mut color = None;
			let read = match kind(&node.id) {
				Kind::Preview => {
					self.preview(&node.index, &mut material, &mut color);
					true
				},
				Kind::Standard => {
					self.standard(&node.index, &mut material, &mut color);
					true
				},
				Kind::Gltf => {
					self.gltf(&node.index, &mut material, &mut color);
					true
				},
				Kind::OpenPbr => {
					self.open_pbr(&node.index, &mut material, &mut color);
					true
				},
				_ => false,
			};
			if read {
				return Some(Shaded { material, uv_sets: std::mem::take(&mut self.uv_sets), color });
			}
		}
		None
	}

	/// Follows the connections of `name` on the prim `index` to a shader
	/// output or a value (through material and node-graph interfaces).
	fn follow(&mut self, index: &Rc<Index>, name: &str) -> Input {
		let mut index = Rc::clone(index);
		let mut name = name.to_owned();
		for _ in 0..32 {
			let targets = self.stage.targets(&index, &name, true);
			let Some(target) = targets.into_iter().next() else {
				return match self.stage.attr(&index, &name) {
					Some(attr) => Input::Value(attr.value.into_owned()),
					None => Input::None,
				};
			};
			let Some(source) = self.stage.prim_at(&target.prim) else {
				return Input::None;
			};
			let output = target.prop.unwrap_or_else(|| "outputs:out".into());
			if self.stage.type_name(&source) == "Shader" {
				let id = self
					.stage
					.attr(&source, "info:id")
					.and_then(|a| a.value.text().map(Into::into))
					.unwrap_or_default();
				return Input::Node(Node { index: source, id, output });
			}
			index = source;
			name = output.into();
		}
		Input::None
	}

	/// The value of input `name` of a shader (connections followed); None
	/// when it connects to a node or is unauthored.
	fn value(&mut self, index: &Rc<Index>, name: &str) -> Option<Value> {
		match self.follow(index, name) {
			Input::Value(v) => Some(v),
			_ => None,
		}
	}

	/// A real input.
	fn real(&mut self, index: &Rc<Index>, name: &str, fallback: f64) -> f64 {
		self
			.value(index, name)
			.and_then(|v| v.real())
			.unwrap_or(fallback)
	}

	/// A color input (linear RGB); a scalar spreads.
	fn color(&mut self, index: &Rc<Index>, name: &str, fallback: [f64; 3]) -> [f64; 3] {
		match self
			.value(index, name)
			.and_then(|v| v.doubles().map(|d| d.into_owned()))
		{
			Some(c) if c.len() >= 3 => [c[0], c[1], c[2]],
			Some(c) if c.len() == 1 => [c[0]; 3],
			_ => fallback,
		}
	}

	/// The texture input `name` reads, if it connects to one.
	fn texture(&mut self, index: &Rc<Index>, name: &str) -> Option<Tex> {
		let Input::Node(node) = self.follow(index, name) else {
			return None;
		};
		self.texture_node(&node)
	}

	/// The texture a node output is (a normal-map node passes its input
	/// through).
	fn texture_node(&mut self, node: &Node) -> Option<Tex> {
		let k = kind(&node.id);
		if k == Kind::NormalMap {
			let Input::Node(inner) = self.follow(&node.index, "inputs:in") else {
				return None;
			};
			if kind(&inner.id) == Kind::NormalMap {
				return None;
			}
			return self.texture_node(&inner);
		}
		let (Kind::UvTexture | Kind::Image(_)) = k else {
			return None;
		};
		let file = self.stage.attr(&node.index, "inputs:file")?;
		let Value::Asset(path) = &*file.value else {
			return None;
		};
		let layer_id = &self.stage.layers[file.layer as usize].id;
		let candidates = candidates(layer_id, &self.stage.layers[0].id, path);
		if candidates.is_empty() {
			return None;
		}
		let mut map = Map::new(MapSource::Files(candidates));
		let (s, t) = if k == Kind::UvTexture {
			("inputs:wrapS", "inputs:wrapT")
		} else {
			("inputs:uaddressmode", "inputs:vaddressmode")
		};
		map.wrap = [self.wrap(&node.index, s), self.wrap(&node.index, t)];
		map.channel = match node.output.rsplit(':').next() {
			Some("r") => Some(Channel::R),
			Some("g") => Some(Channel::G),
			Some("b") => Some(Channel::B),
			Some("a") => Some(Channel::A),
			_ if node.id.contains("_float") => Some(Channel::R),
			_ => None,
		};
		let uv = if k == Kind::UvTexture {
			self.uv(&node.index, "inputs:st", 0)
		} else {
			let mut uv = self.uv(&node.index, "inputs:texcoord", 0);
			if k == Kind::Image(true) {
				let tiling = self.pair(&node.index, "inputs:uvtiling", Vec2::ONE);
				let offset = self.pair(&node.index, "inputs:uvoffset", Vec2::ZERO);
				uv.scale *= tiling;
				uv.offset += offset;
			}
			uv
		};
		map.scale = uv.scale;
		map.rotation = uv.rotation;
		map.offset = uv.offset;
		map.uv_set = self.uv_set(uv.var.as_deref());
		let four = |v: Option<Value>, fallback: f32| -> Vec4 {
			match v.and_then(|v| v.floats().map(|f| f.into_owned())) {
				Some(f) if f.len() >= 4 => Vec4::new(f[0], f[1], f[2], f[3]),
				Some(f) if f.len() == 3 => Vec4::new(f[0], f[1], f[2], fallback),
				Some(f) if f.len() == 1 => Vec4::splat(f[0]),
				_ => Vec4::splat(fallback),
			}
		};
		let scale = four(self.value(&node.index, "inputs:scale"), 1.0);
		let bias = four(self.value(&node.index, "inputs:bias"), 0.0);
		Some(Tex { map, scale, bias })
	}

	/// A float2 input.
	fn pair(&mut self, index: &Rc<Index>, name: &str, fallback: Vec2) -> Vec2 {
		match self
			.value(index, name)
			.and_then(|v| v.floats().map(|f| f.into_owned()))
		{
			Some(f) if f.len() >= 2 => Vec2::new(f[0], f[1]),
			Some(f) if f.len() == 1 => Vec2::splat(f[0]),
			_ => fallback,
		}
	}

	/// A wrap mode input.
	fn wrap(&mut self, index: &Rc<Index>, name: &str) -> Wrap {
		match self.value(index, name).as_ref().and_then(Value::text) {
			Some("mirror") => Wrap::Mirror,
			Some("clamp") => Wrap::Clamp,
			Some("black" | "constant") => Wrap::Once,
			_ => Wrap::Repeat,
		}
	}

	/// The uv set primvar `var` gets in this material (first come, first
	/// numbered; past the second, the first set). Unconnected coordinates
	/// read the first set.
	fn uv_set(&mut self, var: Option<&str>) -> u8 {
		let Some(var) = var else {
			return 0;
		};
		let var: Box<str> = var.into();
		if let Some(at) = self.uv_sets.iter().position(|v| *v == var) {
			return at.min(1) as u8;
		}
		if self.uv_sets.len() < 2 {
			self.uv_sets.push(var);
			return (self.uv_sets.len() - 1) as u8;
		}
		0
	}

	/// The coordinates input `name` of a texture reads.
	fn uv(&mut self, index: &Rc<Index>, name: &str, depth: usize) -> Uv {
		if depth > 8 {
			return Uv::default();
		}
		let Input::Node(node) = self.follow(index, name) else {
			return Uv::default();
		};
		match kind(&node.id) {
			Kind::PrimvarReader => {
				let var = self
					.value(&node.index, "inputs:varname")
					.and_then(|v| v.text().map(Into::into));
				Uv { var, ..Uv::default() }
			},
			Kind::GeomProp => {
				let var = self
					.value(&node.index, "inputs:geomprop")
					.and_then(|v| v.text().map(Into::into));
				Uv { var, ..Uv::default() }
			},
			Kind::TexCoord => {
				let set = self.real(&node.index, "inputs:index", 0.0);
				let var = (set >= 1.0).then(|| "st1".into());
				Uv { var, ..Uv::default() }
			},
			Kind::Transform2d => {
				let inner = self.uv(&node.index, "inputs:in", depth + 1);
				let scale = self.pair(&node.index, "inputs:scale", Vec2::ONE);
				let rotation = self.real(&node.index, "inputs:rotation", 0.0).to_radians() as f32;
				let offset = self.pair(&node.index, "inputs:translation", Vec2::ZERO);
				compose_uv(&inner, scale, rotation, offset)
			},
			Kind::Place2d => {
				let inner = self.uv(&node.index, "inputs:texcoord", depth + 1);
				let scale = self.pair(&node.index, "inputs:scale", Vec2::ONE);
				let rotation = self.real(&node.index, "inputs:rotate", 0.0).to_radians() as f32;
				let offset = self.pair(&node.index, "inputs:offset", Vec2::ZERO);
				// place2d: (uv - offset) / scale, rotated (MaterialX applies
				// the inverse placement).
				let inv = Vec2::new(1.0 / nonzero(scale.x), 1.0 / nonzero(scale.y));
				let off = -(offset * inv);
				compose_uv(&inner, inv, -rotation, off)
			},
			_ => Uv::default(),
		}
	}

	/// The diffuse input: a value, a texture or a color primvar reader.
	fn base_color(
		&mut self,
		index: &Rc<Index>,
		name: &str,
		fallback: [f64; 3],
		weight: f64,
		material: &mut Material,
		color: &mut Option<Box<str>>,
	) {
		match self.follow(index, name) {
			Input::Node(node) if kind(&node.id) == Kind::PrimvarReader => {
				*color = self
					.value(&node.index, "inputs:varname")
					.and_then(|v| v.text().map(Into::into));
				material.diffuse = Some(srgb3([weight; 3]));
			},
			Input::Node(node) => match self.texture_node(&node) {
				Some(tex) => {
					let s = tex.scale;
					material.diffuse = Some(srgb3([
						f64::from(s[0]) * weight,
						f64::from(s[1]) * weight,
						f64::from(s[2]) * weight,
					]));
					material.diffuse_map = Some(tex.map);
				},
				None => material.diffuse = Some(srgb3(fallback.map(|c| c * weight))),
			},
			Input::Value(v) => {
				let c = match v.doubles() {
					Some(d) if d.len() >= 3 => [d[0], d[1], d[2]],
					_ => fallback,
				};
				material.diffuse = Some(srgb3(c.map(|c| c * weight)));
			},
			Input::None => material.diffuse = Some(srgb3(fallback.map(|c| c * weight))),
		}
	}

	/// A scalar PBR input that may be a texture: sets `slot`'s map and
	/// returns the factor (the texture's scale, else the value).
	fn scalar_map(
		&mut self,
		index: &Rc<Index>,
		name: &str,
		fallback: f64,
		slot: &mut Option<Map>,
	) -> f64 {
		if let Some(tex) = self.texture(index, name) {
			let channel = tex.map.channel;
			let k = match channel {
				Some(Channel::G) => 1,
				Some(Channel::B) => 2,
				Some(Channel::A) => 3,
				_ => 0,
			};
			*slot = Some(tex.map);
			return f64::from(tex.scale[k]);
		}
		self.real(index, name, fallback)
	}

	/// An emission input: color and map.
	fn emission(&mut self, index: &Rc<Index>, name: &str, weight: f64, material: &mut Material) {
		if let Some(tex) = self.texture(index, name) {
			let s = tex.scale;
			let c = [f64::from(s[0]), f64::from(s[1]), f64::from(s[2])].map(|c| c * weight);
			material.emissive = (c != [1.0; 3]).then(|| srgb3(c));
			material.emissive_map = Some(tex.map);
			return;
		}
		let c = self.color(index, name, [0.0; 3]).map(|c| c * weight);
		material.emissive = (c.iter().any(|&c| c > 0.0)).then(|| srgb3(c));
	}

	/// A normal map input (`UsdUVTexture` scale/bias decode, `MaterialX`
	/// normalmap scale).
	fn normal(&mut self, index: &Rc<Index>, name: &str, material: &mut Material) {
		let Input::Node(node) = self.follow(index, name) else {
			return;
		};
		let strength = if kind(&node.id) == Kind::NormalMap {
			self.real(&node.index, "inputs:scale", 1.0) as f32
		} else {
			1.0
		};
		if let Some(tex) = self.texture_node(&node) {
			material.normal_scale = Vec2::new(
				strength * normal_axis(tex.scale.x, tex.bias.x),
				strength * normal_axis(tex.scale.y, tex.bias.y),
			);
			material.normal_map = Some(tex.map);
		}
	}

	/// `UsdPreviewSurface`.
	fn preview(&mut self, s: &Rc<Index>, m: &mut Material, color: &mut Option<Box<str>>) {
		let mut pbr = Pbr { metallic: 0.0, roughness: 0.5, ..Pbr::default() };
		self.base_color(s, "inputs:diffuseColor", PREVIEW_DIFFUSE, 1.0, m, color);
		self.emission(s, "inputs:emissiveColor", 1.0, m);
		let specular_workflow = self.real(s, "inputs:useSpecularWorkflow", 0.0) != 0.0;
		if specular_workflow {
			pbr.metallic = 0.0;
			if let Some(tex) = self.texture(s, "inputs:specularColor") {
				pbr.specular_color = srgb3([0, 1, 2].map(|k| f64::from(tex.scale[k])));
				m.specular_map = Some(tex.map);
			} else {
				pbr.specular_color = srgb3(self.color(s, "inputs:specularColor", [0.0; 3]));
			}
		} else {
			pbr.metallic = self.scalar_map(s, "inputs:metallic", 0.0, &mut m.metallic_map) as f32;
		}
		pbr.roughness = self.scalar_map(s, "inputs:roughness", 0.5, &mut m.roughness_map) as f32;
		pbr.clearcoat = self.real(s, "inputs:clearcoat", 0.0) as f32;
		pbr.clearcoat_roughness = self.real(s, "inputs:clearcoatRoughness", 0.01) as f32;
		pbr.ior = self.real(s, "inputs:ior", 1.5) as f32;
		m.opacity = self.scalar_map(s, "inputs:opacity", 1.0, &mut m.opacity_map) as f32;
		let threshold = self.real(s, "inputs:opacityThreshold", 0.0) as f32;
		self.normal(s, "inputs:normal", m);
		if let Some(tex) = self.texture(s, "inputs:occlusion") {
			m.occlusion_map = Some(Map { channel: tex.map.channel.or(Some(Channel::R)), ..tex.map });
		}
		m.alpha_mode = alpha(threshold, m);
		m.pbr = Some(pbr);
	}

	/// `MaterialX` `standard_surface`.
	fn standard(&mut self, s: &Rc<Index>, m: &mut Material, color: &mut Option<Box<str>>) {
		let mut pbr = Pbr::default();
		let base = self.real(s, "inputs:base", 1.0);
		self.base_color(s, "inputs:base_color", [0.8; 3], base, m, color);
		pbr.metallic = self.scalar_map(s, "inputs:metalness", 0.0, &mut m.metallic_map) as f32;
		pbr.roughness =
			self.scalar_map(s, "inputs:specular_roughness", 0.2, &mut m.roughness_map) as f32;
		pbr.ior = self.real(s, "inputs:specular_IOR", 1.5) as f32;
		pbr.specular = self.real(s, "inputs:specular", 1.0) as f32;
		pbr.specular_color = srgb3(self.color(s, "inputs:specular_color", [1.0; 3]));
		pbr.clearcoat = self.real(s, "inputs:coat", 0.0) as f32;
		pbr.clearcoat_roughness = self.real(s, "inputs:coat_roughness", 0.1) as f32;
		pbr.transmission = self.real(s, "inputs:transmission", 0.0) as f32;
		let sheen = self.real(s, "inputs:sheen", 0.0);
		pbr.sheen_color = srgb3(
			self
				.color(s, "inputs:sheen_color", [1.0; 3])
				.map(|c| c * sheen),
		);
		pbr.sheen_roughness = self.real(s, "inputs:sheen_roughness", 0.3) as f32;
		let emission = self.real(s, "inputs:emission", 0.0);
		if emission > 0.0 {
			self.emission(s, "inputs:emission_color", emission, m);
		}
		let opacity = self.color(s, "inputs:opacity", [1.0; 3]);
		m.opacity = ((opacity[0] + opacity[1] + opacity[2]) / 3.0) as f32;
		self.normal(s, "inputs:normal", m);
		m.alpha_mode = alpha(0.0, m);
		m.pbr = Some(pbr);
	}

	/// `MaterialX` `gltf_pbr`.
	fn gltf(&mut self, s: &Rc<Index>, m: &mut Material, color: &mut Option<Box<str>>) {
		let mut pbr = Pbr::default();
		self.base_color(s, "inputs:base_color", [1.0; 3], 1.0, m, color);
		pbr.metallic = self.scalar_map(s, "inputs:metallic", 1.0, &mut m.metallic_map) as f32;
		pbr.roughness = self.scalar_map(s, "inputs:roughness", 1.0, &mut m.roughness_map) as f32;
		pbr.ior = self.real(s, "inputs:ior", 1.5) as f32;
		pbr.specular = self.real(s, "inputs:specular", 1.0) as f32;
		pbr.specular_color = srgb3(self.color(s, "inputs:specular_color", [1.0; 3]));
		pbr.clearcoat = self.real(s, "inputs:clearcoat", 0.0) as f32;
		pbr.clearcoat_roughness = self.real(s, "inputs:clearcoat_roughness", 0.0) as f32;
		pbr.transmission = self.real(s, "inputs:transmission", 0.0) as f32;
		pbr.sheen_color = srgb3(self.color(s, "inputs:sheen_color", [0.0; 3]));
		pbr.sheen_roughness = self.real(s, "inputs:sheen_roughness", 0.0) as f32;
		let strength = self.real(s, "inputs:emissive_strength", 1.0);
		self.emission(s, "inputs:emissive", strength, m);
		m.opacity = self.scalar_map(s, "inputs:alpha", 1.0, &mut m.opacity_map) as f32;
		self.normal(s, "inputs:normal", m);
		if let Some(tex) = self.texture(s, "inputs:occlusion") {
			m.occlusion_map = Some(Map { channel: tex.map.channel.or(Some(Channel::R)), ..tex.map });
		}
		let cutoff = self.real(s, "inputs:alpha_cutoff", 0.5) as f32;
		m.alpha_mode = match self.real(s, "inputs:alpha_mode", 0.0) as i32 {
			1 => AlphaMode::Mask(cutoff),
			2 => AlphaMode::Blend,
			_ => AlphaMode::Opaque,
		};
		m.pbr = Some(pbr);
	}

	/// `MaterialX` `open_pbr_surface`.
	fn open_pbr(&mut self, s: &Rc<Index>, m: &mut Material, color: &mut Option<Box<str>>) {
		let mut pbr = Pbr::default();
		let base = self.real(s, "inputs:base_weight", 1.0);
		self.base_color(s, "inputs:base_color", [0.8; 3], base, m, color);
		pbr.metallic = self.scalar_map(s, "inputs:base_metalness", 0.0, &mut m.metallic_map) as f32;
		pbr.roughness =
			self.scalar_map(s, "inputs:specular_roughness", 0.3, &mut m.roughness_map) as f32;
		pbr.ior = self.real(s, "inputs:specular_ior", 1.5) as f32;
		pbr.specular = self.real(s, "inputs:specular_weight", 1.0) as f32;
		pbr.specular_color = srgb3(self.color(s, "inputs:specular_color", [1.0; 3]));
		pbr.clearcoat = self.real(s, "inputs:coat_weight", 0.0) as f32;
		pbr.clearcoat_roughness = self.real(s, "inputs:coat_roughness", 0.0) as f32;
		pbr.transmission = self.real(s, "inputs:transmission_weight", 0.0) as f32;
		let fuzz = self.real(s, "inputs:fuzz_weight", 0.0);
		pbr.sheen_color = srgb3(
			self
				.color(s, "inputs:fuzz_color", [1.0; 3])
				.map(|c| c * fuzz),
		);
		pbr.sheen_roughness = self.real(s, "inputs:fuzz_roughness", 0.5) as f32;
		// Luminance is in nits; 1000 nits shows the color at full strength.
		let luminance = self.real(s, "inputs:emission_luminance", 0.0);
		if luminance > 0.0 {
			self.emission(s, "inputs:emission_color", (luminance / 1000.0).clamp(0.05, 1.0), m);
		}
		m.opacity = self.scalar_map(s, "inputs:geometry_opacity", 1.0, &mut m.opacity_map) as f32;
		self.normal(s, "inputs:geometry_normal", m);
		m.alpha_mode = alpha(0.0, m);
		m.pbr = Some(pbr);
	}
}

/// How a normal map's tangent-space axis decoded as `texel · scale + bias`
/// relates to the standard `2 · texel − 1`: a centered decoding
/// (`bias = −scale / 2`) multiplies it by `scale / 2` (negative: the axis
/// is flipped); any other (exporters leaving the default 1 and 0) reads
/// the map as standard, keeping the scale's sign.
fn normal_axis(scale: f32, bias: f32) -> f32 {
	let half = scale / 2.0;
	if half != 0.0 && (bias + half).abs() <= 0.01 * half.abs() {
		half
	} else if scale < 0.0 {
		-1.0
	} else {
		1.0
	}
}

/// The alpha mode of a material: masked by a threshold, blended when it is
/// partly transparent, else opaque (`UsdPreviewSurface` ignores the diffuse
/// map's alpha).
fn alpha(threshold: f32, m: &Material) -> AlphaMode {
	if threshold > 0.0 {
		AlphaMode::Mask(threshold)
	} else if m.opacity < 1.0 || m.opacity_map.is_some() {
		AlphaMode::Blend
	} else {
		AlphaMode::Opaque
	}
}

/// `x`, or 1 when zero.
fn nonzero(x: f32) -> f32 {
	if x == 0.0 { 1.0 } else { x }
}

/// The transform `uv' = R(rotation)·(uv∘scale) + offset` applied after
/// `inner`'s.
fn compose_uv(inner: &Uv, scale: Vec2, rotation: f32, offset: Vec2) -> Uv {
	// outer(inner(uv)): inner = R_i·(S_i·uv) + o_i; outer = R·(S·x) + o.
	// Exact when the scales are uniform or no rotation is involved.
	let (sin, cos) = rotation.sin_cos();
	let x = inner.offset * scale;
	let rotated = x.rotate(Vec2::new(cos, sin));
	Uv {
		var:      inner.var.clone(),
		scale:    inner.scale * scale,
		rotation: inner.rotation + rotation,
		offset:   rotated + offset,
	}
}

/// Texture file candidates for asset `path` written in layer `layer`: the
/// anchored path (UDIM `<UDIM>` and `<UVTILE>` tiles at 1001), a search
/// path anchored to the `root` layer, then the bare file name beside the
/// layer.
pub fn candidates(layer: &str, root: &str, path: &str) -> Vec<String> {
	let path = path.trim();
	if path.is_empty() {
		return Vec::new();
	}
	let tiled = path
		.replace("<UDIM>", "1001")
		.replace("<UVTILE0>", "u0_v0")
		.replace("<UVTILE1>", "u1_v1");
	let mut out = vec![anchor(layer, &tiled)];
	let mut add = |candidate: String| {
		if !candidate.is_empty() && !out.contains(&candidate) {
			out.push(candidate);
		}
	};
	if search_path(&tiled) {
		add(anchor(root, &tiled));
	}
	let bare = tiled.rsplit(['/', '\\']).next().unwrap_or(&tiled);
	if bare != tiled {
		add(anchor(layer, bare));
	}
	out.retain(|c| !c.is_empty());
	out
}
