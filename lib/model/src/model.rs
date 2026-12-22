//! 3D models for [`ModelNode`](crate::ModelNode): vertices, indexed
//! triangle/line/point parts and their materials, validated once so the GPU
//! never reads out of bounds, plus how a draw sees them ([`ModelView`]) and
//! what changes between draws without re-uploading it ([`ModelState`]).
//!
//! Vertices hang from nodes ([`ModelVertex::node`]): frames a state moves or
//! hides per draw ([`ModelState::nodes`]). Materials shade Blinn-Phong or
//! metallic-roughness ([`ModelPbr`]) under a studio rig, or the VRML97
//! lighting model with the state's lights ([`ModelLighting::Vrml`]), with up
//! to one texture per [`ModelSlot`]; a state also brings fog ([`ModelFog`])
//! and a backdrop ([`ModelBackground`]). [`Model::new`] builds every
//! texture's mip chain once (off the render thread when the model is built
//! on a worker); renderers upload each image once however many models share
//! it.

use std::{
	ops::Range,
	sync::{
		Arc, LazyLock, Weak,
		atomic::{AtomicU64, Ordering},
	},
};

use aiden_color::{Rgba, Rgba8};
use aiden_gfx::{ImageData, ImageFormat};
use aiden_math::{Affine2, Mat3, Mat4, Vec2, Vec3};

/// Source of [`Model::id`]s, unique per process.
static NEXT_MODEL: AtomicU64 = AtomicU64::new(1);

/// One vertex of a [`Model`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ModelVertex {
	/// Object-space position.
	pub position: Vec3,
	/// Unit normal, or zero: the fragment takes its face's normal (flat
	/// shading); unlit for points and lines.
	pub normal:   Vec3,
	/// First texture coordinates; each [`ModelMap::transform`] turns them
	/// (or `uv1`) into the coordinates its texture is sampled at.
	pub uv:       Vec2,
	/// Second texture coordinates, for maps with [`ModelMap::uv_set`] 1.
	pub uv1:      Vec2,
	/// Unit tangent along +u of the normal map's texture coordinates (as
	/// the vertex holds them, +v pointing up the image), w ±1: the
	/// bitangent is `w · normal × tangent`. Zero: the fragment derives the
	/// frame from its texture coordinates' screen-space derivatives.
	pub tangent:  [f32; 4],
	/// Straight sRGB, multiplied into the material's diffuse (unless the
	/// material ignores vertex colors); alpha below 255 blends the part.
	pub color:    Rgba8,
	/// The node whose frame `position`, `normal` and `tangent` are in: an
	/// index into [`ModelState::nodes`]; 0 is the model frame.
	pub node:     u32,
}

/// The primitive a [`ModelPart`]'s indices form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Topology {
	/// Every three indices are a triangle.
	Triangles,
	/// Every two indices are a 1 device px line segment.
	Lines,
	/// Every index is a camera-facing square splat.
	Points,
}

impl Topology {
	/// Indices per primitive.
	const fn arity(self) -> usize {
		match self {
			Self::Triangles => 3,
			Self::Lines => 2,
			Self::Points => 1,
		}
	}
}

/// A run of a [`Model`]'s indices drawn as one primitive with one material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelPart {
	/// What the indices form.
	pub topology: Topology,
	/// Range of the model's indices.
	pub range:    Range<u32>,
	/// Index into the model's materials.
	pub material: u32,
}

/// How a map is addressed outside 0..=1 along one axis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ModelWrap {
	/// The image tiles.
	#[default]
	Repeat,
	/// The edge texels stretch out.
	Clamp,
	/// One copy: outside 0..=1 the surface shows as if the material had no
	/// map in that slot.
	Once,
	/// The image tiles, every other copy mirrored.
	Mirror,
}

/// Which texture of a [`ModelMaterial`] a [`ModelMap`] is; indexes
/// [`ModelMaterial::maps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelSlot {
	/// Base color (RGBA, sRGB) multiplied into the diffuse.
	Diffuse,
	/// Tangent-space normal (RGB, +y up the image), scaled by
	/// [`ModelMaterial::normal_scale`].
	Normal,
	/// Height (one channel) perturbing the normal by its slope,
	/// [`ModelMaterial::bump_scale`] high.
	Bump,
	/// Emission (RGB, sRGB, or one channel) multiplied into the emissive.
	Emissive,
	/// Ambient occlusion (one channel), [`ModelMaterial::occlusion_strength`]
	/// of it applied to ambient light.
	Occlusion,
	/// Metalness (one channel) multiplied into [`ModelPbr::metallic`].
	Metallic,
	/// Roughness (one channel) multiplied into [`ModelPbr::roughness`].
	Roughness,
	/// Specular color (RGB, sRGB) multiplied into the specular color, or
	/// with a channel a strength multiplied into the specular strength
	/// ([`ModelPbr::specular`]; Blinn-Phong: the specular color).
	Specular,
	/// Opacity (one channel) multiplied into the alpha.
	Opacity,
}

impl ModelSlot {
	/// Every slot, in [`ModelMaterial::maps`] order.
	pub const ALL: [Self; 9] = [
		Self::Diffuse,
		Self::Normal,
		Self::Bump,
		Self::Emissive,
		Self::Occlusion,
		Self::Metallic,
		Self::Roughness,
		Self::Specular,
		Self::Opacity,
	];

	/// Its index in [`ModelMaterial::maps`].
	pub const fn index(self) -> usize {
		self as usize
	}

	/// Whether its texels are sRGB colors (filtered in linear light) rather
	/// than data, when it reads all of them (`channel` None).
	const fn color(self) -> bool {
		matches!(self, Self::Diffuse | Self::Emissive | Self::Specular)
	}
}

/// One channel of a texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ModelChannel {
	/// Red.
	R,
	/// Green.
	G,
	/// Blue.
	B,
	/// Alpha.
	A,
	/// Luminance of the (straight) color.
	Luminance,
}

/// A texture of a [`ModelMaterial`] and how it lies on the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelMap {
	/// Index into the model's textures.
	pub texture:   u32,
	/// Affine map from the vertex's texture coordinates (`uv_set`) to where
	/// the texture is sampled (origin top-left, 0..=1 across the image).
	pub transform: Affine2,
	/// Which vertex coordinates it reads: 0 [`ModelVertex::uv`], 1
	/// [`ModelVertex::uv1`].
	pub uv_set:    u8,
	/// Addressing outside 0..=1 along u and v.
	pub wrap:      [ModelWrap; 2],
	/// The channel it reads. Diffuse, normal, emissive and specular maps
	/// read their color when None (with a channel, a gray of it); the
	/// one-channel slots read red when None.
	pub channel:   Option<ModelChannel>,
}

impl ModelMap {
	/// The identity transform: vertex coordinates are texture coordinates.
	pub const IDENTITY: Affine2 = Affine2::IDENTITY;

	/// `texture` over the first texture coordinates as they are, repeating,
	/// its slot's default channel.
	pub const fn new(texture: u32) -> Self {
		Self {
			texture,
			transform: Affine2::IDENTITY,
			uv_set: 0,
			wrap: [ModelWrap::Repeat; 2],
			channel: None,
		}
	}
}

/// How alpha decides what of a [`ModelMaterial`] shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ModelAlpha {
	/// Alpha below 1 (opacity, maps, vertex colors) blends the part over
	/// the opaque ones; fragments whose alpha comes out zero are discarded.
	#[default]
	Auto,
	/// Alpha is ignored: every fragment is opaque.
	Opaque,
	/// Fragments with alpha below the cutoff are discarded, the rest are
	/// opaque and write depth (edges anti-aliased by alpha to coverage under
	/// MSAA).
	Mask(f32),
	/// The part always blends.
	Blend,
}

/// Metallic-roughness shading of a [`ModelMaterial`] (Cook-Torrance GGX);
/// the diffuse is the base color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelPbr {
	/// 0 dielectric … 1 metal.
	pub metallic:            f32,
	/// Perceptual roughness, 0 mirror … 1 fully rough.
	pub roughness:           f32,
	/// Index of refraction of the dielectric (F0 = ((ior − 1)/(ior + 1))²).
	pub ior:                 f32,
	/// Strength of the dielectric specular reflection.
	pub specular:            f32,
	/// Straight sRGB tint of the dielectric specular reflection.
	pub specular_color:      [f32; 3],
	/// Clear coat layer strength, 0 none.
	pub clearcoat:           f32,
	/// Clear coat roughness.
	pub clearcoat_roughness: f32,
	/// Light passing through, 0 opaque … 1 clear: the part blends, its
	/// background tinted toward the base color.
	pub transmission:        f32,
	/// Straight sRGB sheen color (Charlie distribution), black: none.
	pub sheen_color:         [f32; 3],
	/// Sheen roughness.
	pub sheen_roughness:     f32,
}

impl Default for ModelPbr {
	fn default() -> Self {
		Self {
			metallic:            1.0,
			roughness:           1.0,
			ior:                 1.5,
			specular:            1.0,
			specular_color:      [1.0; 3],
			clearcoat:           0.0,
			clearcoat_roughness: 0.0,
			transmission:        0.0,
			sheen_color:         [0.0; 3],
			sheen_roughness:     0.0,
		}
	}
}

/// Surface properties of [`ModelPart`]s.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelMaterial {
	/// Straight sRGB diffuse (base color); None takes [`ModelView::base`].
	pub diffuse:            Option<Rgba>,
	/// Straight sRGB Blinn-Phong highlight color (transparent black: none;
	/// alpha scales it). Unused with `pbr`.
	pub specular:           Rgba,
	/// Blinn-Phong exponent: at least 1 under the studio, any non-negative
	/// value under [`ModelLighting::Vrml`] (0 lights every face it reaches
	/// at full highlight).
	pub shininess:          f32,
	/// 0..=1, multiplied into the alpha (see [`ModelAlpha`]).
	pub opacity:            f32,
	/// Vertex colors multiply in; false ignores them (a VRML RGB texture
	/// replaces them).
	pub vertex_colors:      bool,
	/// Triangles are drawn from the front only (counterclockwise on screen)
	/// and lit on that side; false draws both sides, each lit facing the eye.
	pub one_sided:          bool,
	/// Straight sRGB light the surface gives off, added after lighting in
	/// linear light (transparent black: none; alpha scales it). Channels
	/// above 1 decode with the sRGB curve extended past 1 (HDR). Lines and
	/// points ignore it: callers bake it into their diffuse.
	pub emissive:           Rgba,
	/// Triangles show their albedo (diffuse or base × vertex color × texel ×
	/// opacity) as is, without lighting or specular: baked lighting and flat
	/// palettes.
	pub unlit:              bool,
	/// How alpha decides what shows.
	pub alpha:              ModelAlpha,
	/// Metallic-roughness shading; None shades Blinn-Phong.
	pub pbr:                Option<ModelPbr>,
	/// One optional texture per [`ModelSlot`], by [`ModelSlot::index`].
	pub maps:               [Option<ModelMap>; 9],
	/// Scales the decoded normal map's tangent-space x and y, each on its
	/// own; a negative axis flips it (a −y map read as +y).
	pub normal_scale:       Vec2,
	/// Height of the bump map's full 0..=1 range, in units of the vertex
	/// texture coordinates the map reads.
	pub bump_scale:         f32,
	/// How much of the occlusion map applies, 0..=1.
	pub occlusion_strength: f32,
	/// Share of [`ModelLighting::Vrml`] lights' [`ModelLight::ambient`]
	/// light it reflects (VRML `ambientIntensity`); the studio ignores it.
	pub ambient:            f32,
	/// Which of [`ModelLighting::Vrml`]'s lights reach it: bit `i % 32` of
	/// word `i / 32` for light `i` (the headlight always does). A VRML
	/// `DirectionalLight` lights only its group. Default: all.
	pub lights:             [u32; 4],
}

impl Default for ModelMaterial {
	/// White-on-base Blinn-Phong without a highlight: no maps, opaque,
	/// two-sided, vertex colors on.
	fn default() -> Self {
		Self {
			diffuse:            None,
			specular:           Rgba::TRANSPARENT,
			shininess:          32.0,
			opacity:            1.0,
			vertex_colors:      true,
			one_sided:          false,
			emissive:           Rgba::TRANSPARENT,
			unlit:              false,
			alpha:              ModelAlpha::Auto,
			pbr:                None,
			maps:               [None; 9],
			normal_scale:       Vec2::ONE,
			bump_scale:         1.0,
			occlusion_strength: 1.0,
			ambient:            1.0,
			lights:             [u32::MAX; 4],
		}
	}
}

impl ModelMaterial {
	/// The map in `slot`.
	pub const fn map(&self, slot: ModelSlot) -> Option<&ModelMap> {
		self.maps[slot.index()].as_ref()
	}

	/// The map in `slot`, to set or change.
	pub const fn map_mut(&mut self, slot: ModelSlot) -> &mut Option<ModelMap> {
		&mut self.maps[slot.index()]
	}

	/// The channel `slot`'s map reads (`None`: its color).
	pub(crate) fn channel(&self, slot: ModelSlot) -> Option<ModelChannel> {
		let map = self.map(slot)?;
		match slot {
			ModelSlot::Normal => None,
			ModelSlot::Diffuse | ModelSlot::Emissive | ModelSlot::Specular => map.channel,
			_ => Some(map.channel.unwrap_or(ModelChannel::R)),
		}
	}
}

/// A model texture's mip chain below the image itself.
#[derive(Debug)]
struct Mips {
	/// Levels 1.., tightly packed RGBA rows, each level half the one above
	/// (rounded down, at least 1 px).
	bytes: Vec<u8>,
	/// Lowest value of each premultiplied channel over level 0: 255 alpha
	/// means opaque.
	min:   [u8; 4],
}

/// Triangles, lines and points with materials, uploaded once per renderer
/// and drawn by [`ModelNode`](crate::ModelNode).
pub struct Model {
	id:          u64,
	vertices:    Vec<ModelVertex>,
	indices:     Vec<u32>,
	parts:       Vec<ModelPart>,
	materials:   Vec<ModelMaterial>,
	/// Level 0 of each texture, premultiplied RGBA filling its size.
	textures:    Vec<Arc<ImageData>>,
	/// Parallel to `textures`.
	mips:        Vec<Mips>,
	/// Per texture: the image [`Model::new`] was given, whose identity
	/// renderers share uploads by.
	sources:     Vec<Weak<ImageData>>,
	/// Per texture: a color map reads it (its mips average in linear light).
	color:       Vec<bool>,
	/// Per kept part: it blends (see [`Model::translucent`]).
	translucent: Vec<bool>,
	bounds:      Option<[Vec3; 2]>,
	/// Node frames at load (see [`Model::with_nodes`]).
	nodes:       Vec<Option<Mat4>>,
}

impl std::fmt::Debug for Model {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Model")
			.field("id", &self.id)
			.field("vertices", &self.vertices.len())
			.field("indices", &self.indices.len())
			.field("parts", &self.parts.len())
			.field("materials", &self.materials.len())
			.field("textures", &self.textures.len())
			.field("bounds", &self.bounds)
			.field("nodes", &self.nodes.len())
			.finish()
	}
}

impl Model {
	/// A model of `parts` over `vertices`; `textures` are
	/// [`Rgba8Premul`](aiden_gfx::ImageFormat::Rgba8Premul) (or
	/// [`A8`](aiden_gfx::ImageFormat::A8): white at that coverage)
	/// [`ImageData`], shared by any number of maps. Parts whose ranges or
	/// materials are out of bounds are dropped; primitives naming vertices
	/// past `vertices` are dropped (never read out of bounds on the GPU), as
	/// are trailing indices of an incomplete primitive; maps naming missing
	/// textures are dropped. Each texture's mip chain is built here (color
	/// maps filtered in linear light), and which parts blend
	/// ([`Self::translucent`]) is decided, each texture scanned once.
	pub fn new(
		vertices: Vec<ModelVertex>,
		indices: Vec<u32>,
		parts: Vec<ModelPart>,
		mut materials: Vec<ModelMaterial>,
		textures: Vec<Arc<ImageData>>,
	) -> Self {
		let _span = tracing::debug_span!("model_new", textures = textures.len()).entered();
		let mut color = vec![false; textures.len()];
		for m in &mut materials {
			for slot in ModelSlot::ALL {
				let texture = m.map(slot).map(|map| map.texture as usize);
				match texture {
					Some(t) if t >= textures.len() => *m.map_mut(slot) = None,
					Some(t) => color[t] |= slot.color() && m.channel(slot).is_none(),
					None => {},
				}
			}
		}
		let sources = textures.iter().map(Arc::downgrade).collect();
		let textures: Vec<Arc<ImageData>> = textures.into_iter().map(rgba).collect();
		let mips: Vec<Mips> = textures
			.iter()
			.zip(&color)
			.map(|(image, &color)| Mips { bytes: mip_chain(image, color), min: lowest(image) })
			.collect();
		let mut kept = Vec::with_capacity(indices.len());
		let mut kept_parts = Vec::with_capacity(parts.len());
		let mut translucent = Vec::with_capacity(parts.len());
		let mut lo = Vec3::INFINITY;
		let mut hi = Vec3::NEG_INFINITY;
		for part in parts {
			let (start, end) = (part.range.start as usize, part.range.end as usize);
			if start > end || end > indices.len() || part.material as usize >= materials.len() {
				continue;
			}
			let material = &materials[part.material as usize];
			let auto = material.alpha == ModelAlpha::Auto;
			let mut blends = material_blends(material, &mips);
			let first = kept.len();
			for prim in indices[start..end].chunks_exact(part.topology.arity()) {
				if prim.iter().any(|&i| i as usize >= vertices.len()) {
					continue;
				}
				kept.extend_from_slice(prim);
				for &i in prim {
					let vertex = &vertices[i as usize];
					blends |= auto && material.vertex_colors && vertex.color.0[3] < 255;
					if vertex.position.is_finite() {
						lo = lo.min(vertex.position);
						hi = hi.max(vertex.position);
					}
				}
			}
			let (Ok(first), Ok(last)) = (u32::try_from(first), u32::try_from(kept.len())) else {
				kept.truncate(first);
				break;
			};
			if last > first {
				kept_parts.push(ModelPart {
					topology: part.topology,
					range:    first..last,
					material: part.material,
				});
				translucent.push(blends);
			}
		}
		let bounds = lo.cmple(hi).all().then_some([lo, hi]);
		Self {
			id: NEXT_MODEL.fetch_add(1, Ordering::Relaxed),
			vertices,
			indices: kept,
			parts: kept_parts,
			materials,
			textures,
			mips,
			sources,
			color,
			translucent,
			bounds,
			nodes: Vec::new(),
		}
	}

	/// This model with its nodes' frames at load: `nodes[i]` maps node `i`
	/// to model space, None hides it. [`Self::bounds`] then covers the
	/// vertices of visible nodes where these put them; draws whose state
	/// lists no nodes use these. Nodes past the list are the model frame.
	#[must_use]
	pub fn with_nodes(mut self, nodes: Vec<Option<Mat4>>) -> Self {
		let mut lo = Vec3::INFINITY;
		let mut hi = Vec3::NEG_INFINITY;
		for &i in &self.indices {
			let vertex = &self.vertices[i as usize];
			let p = vertex.position;
			let at = match nodes.get(vertex.node as usize) {
				Some(Some(m)) => m.transform_point3(p),
				Some(None) => continue,
				None => p,
			};
			if at.is_finite() {
				lo = lo.min(at);
				hi = hi.max(at);
			}
		}
		self.bounds = lo.cmple(hi).all().then_some([lo, hi]);
		self.nodes = nodes;
		self
	}

	/// Node frames at load ([`Self::with_nodes`]); empty: every node is the
	/// model frame.
	pub fn nodes(&self) -> &[Option<Mat4>] {
		&self.nodes
	}

	/// Whether part `part` (of [`Self::parts`]) blends over the opaque ones
	/// without writing depth: its material blends ([`ModelAlpha::Blend`]) or
	/// transmits light, or (under [`ModelAlpha::Auto`]) its opacity is below
	/// 1, its diffuse or opacity map has texels that are not opaque, or
	/// vertices it draws (with vertex colors on) have alpha below 255. False
	/// past the parts.
	pub fn translucent(&self, part: usize) -> bool {
		self.translucent.get(part).copied().unwrap_or(false)
	}

	/// Process-unique identity: renderers cache GPU data and renders by it.
	pub const fn id(&self) -> u64 {
		self.id
	}

	/// Whether it has no primitive to draw.
	pub const fn is_empty(&self) -> bool {
		self.parts.is_empty()
	}

	/// The vertices the parts index.
	pub fn vertices(&self) -> &[ModelVertex] {
		&self.vertices
	}

	/// The validated indices, every part's range inside them.
	pub fn indices(&self) -> &[u32] {
		&self.indices
	}

	/// The validated parts, in drawing order.
	pub fn parts(&self) -> &[ModelPart] {
		&self.parts
	}

	/// The materials parts name.
	pub fn materials(&self) -> &[ModelMaterial] {
		&self.materials
	}

	/// The textures maps name: premultiplied RGBA filling their size.
	pub fn textures(&self) -> &[Arc<ImageData>] {
		&self.textures
	}

	/// What a renderer shares texture `texture`'s upload by: the image
	/// [`Self::new`] was given and whether its mips average colors.
	pub(crate) fn texture_identity(&self, texture: usize) -> Option<(&Weak<ImageData>, bool)> {
		Some((self.sources.get(texture)?, *self.color.get(texture)?))
	}

	/// Texture `texture`'s mip levels from the largest: size and tightly
	/// packed premultiplied RGBA rows.
	pub(crate) fn levels(&self, texture: usize) -> impl Iterator<Item = ([u32; 2], &[u8])> {
		let image = self.textures.get(texture);
		let mips = self.mips.get(texture);
		let first = image.map(|i| ([i.width, i.height], i.bytes.as_slice()));
		let mut size = image.map_or([1, 1], |i| [i.width, i.height]);
		let mut rest = mips.map_or_default(|m| m.bytes.as_slice());
		first.into_iter().chain(std::iter::from_fn(move || {
			if size == [1, 1] {
				return None;
			}
			size = [(size[0] / 2).max(1), (size[1] / 2).max(1)];
			let (level, tail) = rest.split_at_checked(size[0] as usize * size[1] as usize * 4)?;
			rest = tail;
			Some((size, level))
		}))
	}

	/// `[min, max]` over the (finite) positions the parts' indices reference,
	/// where [`Self::with_nodes`] puts them; None when empty. Cameras frame
	/// the model from it.
	pub const fn bounds(&self) -> Option<[Vec3; 2]> {
		self.bounds
	}
}

/// Everything about a [`Model`] that changes between draws without
/// re-uploading it: node frames, material and vertex edits, lights, fog and
/// backdrop. One per [`ModelNode`](crate::ModelNode) draw.
///
/// Material and vertex edits are written into the model's own GPU buffers
/// when a draw with a new `version` renders, and stay there until a later
/// state overwrites them: a state lists every edit in force, and a model
/// is drawn with one state per frame (draws of it in one frame with
/// different states all show the last one's edits).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelState {
	/// Renders are reused while it and the view hold: bump it on any change.
	pub version:    u64,
	/// Per [`ModelVertex::node`]: node frame → model space now (affine; the
	/// bottom row is ignored), None hides the node's primitives. Empty:
	/// [`Model::nodes`]. Nodes past the list are the model frame.
	pub nodes:      Vec<Option<Mat4>>,
	/// `(i, m)`: `m` replaces material `i` of [`Model::materials`]; its maps
	/// keep material `i`'s textures and wraps (the rest of them applies).
	pub materials:  Vec<(u32, ModelMaterial)>,
	/// `(first, v)`: `v` replaces [`Model::vertices`] from `first` on (cut
	/// at the end); bounds and translucency stay the model's.
	pub vertices:   Vec<(u32, Vec<ModelVertex>)>,
	/// How lit materials are lit.
	pub lighting:   ModelLighting,
	/// Fog over every primitive (not the backdrop).
	pub fog:        Option<ModelFog>,
	/// The backdrop behind the model; None leaves the render transparent
	/// around it.
	pub background: Option<ModelBackground>,
}

/// Most lights [`ModelLighting::Vrml`] shines, its headlight included.
pub const MAX_MODEL_LIGHTS: usize = 128;

/// How a [`ModelState`] lights its model.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ModelLighting {
	/// The renderer's studio: key and fill lights, a sky/ground hemisphere
	/// of ambient light and a studio's reflections, in linear light.
	#[default]
	Studio,
	/// VRML97's lighting model (ISO/IEC 14772-1 4.14.4) with these lights
	/// and nothing else, every lit material shading Blinn-Phong (`pbr`
	/// ignored). Arithmetic runs on colors as written (material, vertex,
	/// texel, light and fog colors are not decoded from sRGB) and the
	/// clamped result is the sRGB value drawn; unlit materials, lines and
	/// points show their colors as written, lines and points opaque but for
	/// texel and vertex alpha (Table 4.5). The headlight comes first, then
	/// `lights` in order, [`MAX_MODEL_LIGHTS`] in all (see
	/// [`Self::dropped`]); a light with a non-finite value is dark.
	Vrml {
		/// In model space through their frames.
		lights:    Vec<ModelLight>,
		/// A white light of intensity 1 and no ambient light shines along
		/// the view (VRML `NavigationInfo.headlight`).
		headlight: bool,
	},
}

impl ModelLighting {
	/// How many of the lights the renderer leaves out past
	/// [`MAX_MODEL_LIGHTS`] (the last ones).
	pub fn dropped(&self) -> usize {
		match self {
			Self::Studio => 0,
			Self::Vrml { lights, headlight } => {
				(lights.len() + usize::from(*headlight)).saturating_sub(MAX_MODEL_LIGHTS)
			},
		}
	}
}

/// A light of [`ModelLighting::Vrml`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelLight {
	/// Its color, as written.
	pub color:     [f32; 3],
	/// Strength of its direct light (diffuse and highlights).
	pub intensity: f32,
	/// Strength of the light it gives every surface it reaches whichever way
	/// they face; each reflects its [`ModelMaterial::ambient`] share.
	pub ambient:   f32,
	/// Where it shines from, in its own frame.
	pub kind:      ModelLightKind,
	/// Its frame → model space (affine). Distances to it (radius,
	/// attenuation) and its cone are measured in its frame, exactly under
	/// any scale.
	pub frame:     Mat4,
}

/// Where a [`ModelLight`] shines from, in its frame. Point and spot lights
/// reach surfaces within `radius`; at distance d their light divides by
/// max(a₀ + a₁·d + a₂·d², 1), `[a₀, a₁, a₂]` the `attenuation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ModelLightKind {
	/// Parallel rays reaching everything.
	Directional {
		/// The way the rays travel.
		direction: Vec3,
	},
	/// Rays from a point every way.
	Point {
		/// Where it sits.
		position:    Vec3,
		/// Farthest surface it lights.
		radius:      f32,
		/// Falloff with distance.
		attenuation: [f32; 3],
	},
	/// Rays from a point within a cone, at full strength within `beam`
	/// radians of its axis, fading linearly in angle to none at `cutoff`.
	Spot {
		/// Where it sits.
		position:    Vec3,
		/// Farthest surface it lights.
		radius:      f32,
		/// Falloff with distance.
		attenuation: [f32; 3],
		/// The cone's axis, the way it shines.
		direction:   Vec3,
		/// Angle from the axis lit at full strength, radians.
		beam:        f32,
		/// Angle from the axis where the light fades to none, radians.
		cutoff:      f32,
	},
}

/// Fog of a [`ModelState`] (VRML Fog, ISO/IEC 14772-1 6.19 and Table 4.8).
///
/// Every fragment's color mixes toward `color` by its distance d from the
/// viewer, measured in the fog's frame. Linear: `(range − d) / range` of
/// the fragment stays; exponential: `exp(−d / (range − d))`; none from
/// `range` on. Under [`ModelLighting::Vrml`] it mixes colors as written,
/// else in linear light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelFog {
	/// The fog's color.
	pub color:       [f32; 3],
	/// Exponential rather than linear.
	pub exponential: bool,
	/// Distance at which the fog hides everything, in its frame's units;
	/// 0: no fog.
	pub range:       f32,
	/// Its frame → model space (affine).
	pub frame:       Mat4,
}

/// The backdrop of a [`ModelState`] (VRML Background, ISO/IEC 14772-1 6.5).
///
/// A sky sphere, a ground partial sphere in front of it and a panorama cube
/// in front of both, all infinitely far (turning with the view, never
/// nearer), opaque, unlit and unfogged, drawn behind every primitive.
/// Colors are as written (the sRGB values drawn).
#[derive(Clone, Debug, PartialEq)]
pub struct ModelBackground {
	/// Sky colors from the zenith down: the first at the zenith, each next
	/// at the next of `sky_angles`; linear between, the last below the last
	/// angle. None: black.
	pub sky_colors:    Vec<[f32; 3]>,
	/// Angles from the zenith (+y), radians, non-decreasing in 0..=π.
	pub sky_angles:    Vec<f32>,
	/// Ground colors from the nadir up: the first at the nadir, each next at
	/// the next of `ground_angles`; linear between. The ground ends at the
	/// last angle (no angles: no ground).
	pub ground_colors: Vec<[f32; 3]>,
	/// Angles from the nadir (−y), radians, non-decreasing in 0..=π/2.
	pub ground_angles: Vec<f32>,
	/// Panorama images (indices into [`Model::textures`]) on the faces of a
	/// cube around the viewer: front (−z), back (+z), left (−x), right
	/// (+x), top (+y), bottom (−y), each upright as seen from the center
	/// (the top with +z up, the bottom with −z up); their alpha shows the
	/// spheres behind.
	pub faces:         [Option<u32>; 6],
	/// The backdrop's frame → model space; a rotation.
	pub rotation:      Mat3,
}

impl Default for ModelBackground {
	/// VRML's default: an opaque black sky.
	fn default() -> Self {
		Self {
			sky_colors:    vec![[0.0; 3]],
			sky_angles:    Vec::new(),
			ground_colors: Vec::new(),
			ground_angles: Vec::new(),
			faces:         [None; 6],
			rotation:      Mat3::IDENTITY,
		}
	}
}

/// Whether `material` blends regardless of its vertices: by its alpha mode,
/// transmission, opacity or the alpha its maps can give (`mips` per texture).
fn material_blends(material: &ModelMaterial, mips: &[Mips]) -> bool {
	let transmits = material.pbr.is_some_and(|p| p.transmission > 0.0) && !material.unlit;
	let min = |slot: ModelSlot| {
		material
			.map(slot)
			.and_then(|m| mips.get(m.texture as usize))
			.map(|m| m.min)
	};
	match material.alpha {
		ModelAlpha::Blend => true,
		ModelAlpha::Opaque | ModelAlpha::Mask(_) => transmits,
		ModelAlpha::Auto => {
			let diffuse = min(ModelSlot::Diffuse).is_some_and(|m| m[3] < 255);
			let opacity = min(ModelSlot::Opacity).is_some_and(|m| {
				match material
					.channel(ModelSlot::Opacity)
					.unwrap_or(ModelChannel::R)
				{
					ModelChannel::R => m[0] < 255,
					ModelChannel::G => m[1] < 255,
					ModelChannel::B => m[2] < 255,
					ModelChannel::A => m[3] < 255,
					ModelChannel::Luminance => m[..3].iter().any(|&c| c < 255),
				}
			});
			transmits || material.opacity < 1.0 || diffuse || opacity
		},
	}
}

/// `image` as premultiplied RGBA whose bytes fill its size: A8 coverage
/// becomes white at that coverage; rows missing from the bytes are cut
/// (an image without a whole row becomes one transparent texel).
fn rgba(image: Arc<ImageData>) -> Arc<ImageData> {
	let bpp = image.format.bytes_per_pixel();
	let row = image.width as usize * bpp;
	let rows = image
		.bytes
		.len()
		.checked_div(row)
		.map_or_default(|r| r.min(image.height as usize));
	if rows == 0 {
		return Arc::new(ImageData {
			width:  1,
			height: 1,
			format: ImageFormat::Rgba8Premul,
			bytes:  vec![0; 4],
		});
	}
	let height = u32::try_from(rows).unwrap_or(image.height);
	match image.format {
		ImageFormat::Rgba8Premul
			if rows == image.height as usize && image.bytes.len() == row * rows =>
		{
			image
		},
		ImageFormat::Rgba8Premul => Arc::new(ImageData {
			width: image.width,
			height,
			format: ImageFormat::Rgba8Premul,
			bytes: image.bytes[..row * rows].to_vec(),
		}),
		ImageFormat::A8 => Arc::new(ImageData {
			width: image.width,
			height,
			format: ImageFormat::Rgba8Premul,
			bytes: image.bytes[..row * rows]
				.iter()
				.flat_map(|&a| [a; 4])
				.collect(),
		}),
	}
}

/// The lowest value of each channel of premultiplied RGBA `image`.
fn lowest(image: &ImageData) -> [u8; 4] {
	image
		.bytes
		.as_chunks::<4>()
		.0
		.iter()
		.fold([255; 4], |m, p| [m[0].min(p[0]), m[1].min(p[1]), m[2].min(p[2]), m[3].min(p[3])])
}

/// sRGB byte → linear light.
static DECODE: LazyLock<[f32; 256]> = LazyLock::new(|| {
	std::array::from_fn(|i| {
		let c = i as f32 / 255.0;
		if c <= 0.04045 {
			c / 12.92
		} else {
			((c + 0.055) / 1.055).powf(2.4)
		}
	})
});

/// Steps of [`ENCODE`] over linear 0..=1.
const ENCODE_STEPS: usize = 4096;

/// Linear light (in [`ENCODE_STEPS`] steps) → sRGB 0..=255.
static ENCODE: LazyLock<[f32; ENCODE_STEPS + 1]> = LazyLock::new(|| {
	std::array::from_fn(|i| {
		let l = i as f32 / ENCODE_STEPS as f32;
		255.0
			* if l <= 0.003_130_8 {
				l * 12.92
			} else {
				1.055 * l.powf(1.0 / 2.4) - 0.055
			}
	})
});

/// Mip levels 1.. of premultiplied RGBA `image` (filling its size), each a
/// 2×2 box filter of the one above; `color` averages in linear light (sRGB
/// colors), else the bytes as they are (data).
fn mip_chain(image: &ImageData, color: bool) -> Vec<u8> {
	let mut out = Vec::with_capacity(image.bytes.len() / 3 + 64);
	let (mut w, mut h) = (image.width as usize, image.height as usize);
	let mut from = None;
	while w > 1 || h > 1 {
		let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
		let start = out.len();
		out.resize(start + nw * nh * 4, 0);
		let (done, next) = out.split_at_mut(start);
		let src = from.map_or(image.bytes.as_slice(), |at| &done[at..]);
		halve(src, [w, h], next, [nw, nh], color);
		from = Some(start);
		(w, h) = (nw, nh);
	}
	out
}

/// Writes `dst` (`dst_size`) as the 2×2 box filter of `src` (`size`, at
/// least `dst_size` × 2 along axes longer than 1 px).
fn halve(src: &[u8], size: [usize; 2], dst: &mut [u8], dst_size: [usize; 2], color: bool) {
	let [w, h] = size;
	let texel = |x: usize, y: usize| -> [u8; 4] {
		let at = (y.min(h - 1) * w + x.min(w - 1)) * 4;
		src.get(at..)
			.and_then(<[u8]>::first_chunk)
			.copied()
			.unwrap_or([0; 4])
	};
	let (decode, encode) = (&*DECODE, &*ENCODE);
	for (y, row) in dst.chunks_exact_mut(dst_size[0] * 4).enumerate() {
		for (x, out) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
			let quad = [
				texel(2 * x, 2 * y),
				texel(2 * x + 1, 2 * y),
				texel(2 * x, 2 * y + 1),
				texel(2 * x + 1, 2 * y + 1),
			];
			if !color {
				for c in 0..4 {
					let sum: u32 = quad.iter().map(|p| u32::from(p[c])).sum();
					out[c] = ((sum + 2) / 4) as u8;
				}
				continue;
			}
			// Premultiplied linear light, averaged, re-encoded.
			let mut acc = [0.0_f32; 4];
			for p in quad {
				let a = u32::from(p[3]);
				acc[3] += a as f32;
				if a == 0 {
					continue;
				}
				for c in 0..3 {
					let straight = ((u32::from(p[c]) * 255 + a / 2) / a).min(255) as usize;
					acc[c] += decode[straight] * a as f32;
				}
			}
			let a = acc[3] / 4.0;
			if a <= 0.0 {
				out.copy_from_slice(&[0; 4]);
				continue;
			}
			for c in 0..3 {
				let linear = (acc[c] / 4.0 / a).clamp(0.0, 1.0);
				let srgb = encode[(linear * ENCODE_STEPS as f32 + 0.5) as usize];
				out[c] = (srgb * a / 255.0 + 0.5).min(255.0) as u8;
			}
			out[3] = (a + 0.5).min(255.0) as u8;
		}
	}
}

/// How a [`ModelNode`](crate::ModelNode) draw sees its model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelView {
	/// Object → clip space (z in 0..=1), for the draw's rect aspect.
	pub clip:       aiden_math::Mat4,
	/// Object → eye space (rigid, uniform scale): lighting is in eye space,
	/// camera at the origin looking down −Z. A mirroring view (negative
	/// determinant, its clip mirroring too) swaps which side of a triangle
	/// is its front.
	pub view:       aiden_math::Mat4,
	/// Color of parts whose material has no diffuse (straight sRGB).
	pub base:       Rgba,
	/// Width of point splats, CSS px.
	pub point_size: f32,
}

#[cfg(test)]
mod tests {
	use super::*;

	fn vertex(position: Vec3) -> ModelVertex {
		ModelVertex { position, color: Rgba8::new(255, 255, 255, 255), ..Default::default() }
	}

	fn material() -> ModelMaterial {
		ModelMaterial {
			shininess: 16.0,
			maps: {
				let mut maps = [None; 9];
				maps[ModelSlot::Diffuse.index()] = Some(ModelMap::new(3));
				maps
			},
			..ModelMaterial::default()
		}
	}

	fn texture(texels: &[[u8; 4]]) -> Arc<ImageData> {
		Arc::new(ImageData {
			width:  texels.len() as u32,
			height: 1,
			format: ImageFormat::Rgba8Premul,
			bytes:  texels.concat(),
		})
	}

	#[test]
	fn invalid_parts_and_primitives_are_dropped_and_bounds_cover_the_rest() {
		let vertices = vec![
			vertex(Vec3::new(0.0, 0.0, 0.0)),
			vertex(Vec3::new(1.0, 0.0, 0.0)),
			vertex(Vec3::new(0.0, 2.0, -1.0)),
			// Never referenced by a kept primitive: outside the bounds.
			vertex(Vec3::new(50.0, 50.0, 50.0)),
		];
		let indices = vec![0, 1, 2, 0, 1, 9, 3, 0, 1, 2, 0];
		let parts = vec![
			// Second triangle names vertex 9: dropped; trailing index too.
			ModelPart { topology: Topology::Triangles, range: 0..7, material: 0 },
			// Material out of bounds.
			ModelPart { topology: Topology::Lines, range: 7..9, material: 1 },
			// Range out of bounds.
			ModelPart { topology: Topology::Points, range: 9..12, material: 0 },
			ModelPart { topology: Topology::Points, range: 9..11, material: 0 },
			// Every primitive dropped: the part goes too.
			ModelPart { topology: Topology::Lines, range: 4..6, material: 0 },
		];
		let model = Model::new(vertices, indices, parts, vec![material()], Vec::new());
		assert_eq!(model.indices(), &[0, 1, 2, 2, 0]);
		assert_eq!(model.parts(), &[
			ModelPart { topology: Topology::Triangles, range: 0..3, material: 0 },
			ModelPart { topology: Topology::Points, range: 3..5, material: 0 },
		]);
		assert_eq!(model.materials()[0].map(ModelSlot::Diffuse), None, "missing texture dropped");
		assert_eq!(model.bounds(), Some([Vec3::new(0.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 0.0)]));
		assert!(!model.is_empty());
	}

	#[test]
	fn parts_blend_by_alpha_mode_opacity_translucent_texels_or_vertex_alpha() {
		let mut faint = vertex(Vec3::ZERO);
		faint.color = Rgba8::new(255, 255, 255, 128);
		let vertices = vec![
			vertex(Vec3::ZERO),
			vertex(Vec3::new(1.0, 0.0, 0.0)),
			vertex(Vec3::new(0.0, 1.0, 0.0)),
			faint,
		];
		let with = |slot: ModelSlot, texture: Option<u32>, opacity: f32, alpha: ModelAlpha| {
			let mut m = ModelMaterial { opacity, alpha, ..ModelMaterial::default() };
			*m.map_mut(slot) = texture.map(ModelMap::new);
			m
		};
		let auto = ModelAlpha::Auto;
		let opacity_r = |texture| {
			let mut m = with(ModelSlot::Opacity, Some(texture), 1.0, auto);
			if let Some(map) = m.map_mut(ModelSlot::Opacity) {
				map.channel = Some(ModelChannel::R);
			}
			m
		};
		let materials = vec![
			with(ModelSlot::Diffuse, None, 1.0, auto),
			with(ModelSlot::Diffuse, None, 0.5, auto),
			with(ModelSlot::Diffuse, Some(0), 1.0, auto),
			with(ModelSlot::Diffuse, Some(1), 1.0, auto),
			// Ignoring vertex colors ignores their alpha too.
			ModelMaterial { vertex_colors: false, ..ModelMaterial::default() },
			with(ModelSlot::Diffuse, Some(1), 0.5, ModelAlpha::Opaque),
			with(ModelSlot::Diffuse, Some(1), 0.5, ModelAlpha::Mask(0.5)),
			with(ModelSlot::Diffuse, None, 1.0, ModelAlpha::Blend),
			// Red is 255 in the opaque texture, 0 in the clear one.
			opacity_r(0),
			opacity_r(1),
			ModelMaterial {
				alpha: ModelAlpha::Opaque,
				pbr: Some(ModelPbr { transmission: 0.5, ..ModelPbr::default() }),
				..ModelMaterial::default()
			},
		];
		let tri = |material| ModelPart { topology: Topology::Triangles, range: 0..3, material };
		let mut parts: Vec<ModelPart> = (0..materials.len() as u32).map(tri).collect();
		let point = |material| ModelPart { topology: Topology::Points, range: 3..4, material };
		parts.extend([point(0), point(4), point(5)]);
		let model = Model::new(vertices, vec![0, 1, 2, 3], parts, materials, vec![
			texture(&[[255; 4], [255; 4]]),
			texture(&[[255; 4], [0; 4]]),
		]);
		let blends: Vec<bool> = (0..model.parts().len())
			.map(|p| model.translucent(p))
			.collect();
		assert_eq!(blends, [
			false, true, false, true, false, false, false, true, false, true, true, true, false, false
		]);
		assert!(!model.translucent(99));
	}

	#[test]
	fn mips_halve_down_to_one_texel_averaging_colors_in_linear_light() {
		// 4×2: black and white columns.
		let bw = [[0, 0, 0, 255], [255, 255, 255, 255]];
		let image = Arc::new(ImageData {
			width:  4,
			height: 2,
			format: ImageFormat::Rgba8Premul,
			bytes:  [bw, bw, bw, bw].concat().concat(),
		});
		let as_slot = |slot: ModelSlot| {
			let mut m = ModelMaterial::default();
			*m.map_mut(slot) = Some(ModelMap::new(0));
			let tri = ModelPart { topology: Topology::Triangles, range: 0..3, material: 0 };
			let v = vec![vertex(Vec3::ZERO); 3];
			Model::new(v, vec![0, 1, 2], vec![tri], vec![m], vec![Arc::clone(&image)])
		};
		let color = as_slot(ModelSlot::Diffuse);
		let levels: Vec<([u32; 2], Vec<u8>)> =
			color.levels(0).map(|(s, b)| (s, b.to_vec())).collect();
		assert_eq!(levels.iter().map(|l| l.0).collect::<Vec<_>>(), [[4, 2], [2, 1], [1, 1]]);
		// Half white in linear light is sRGB 188, not 128.
		assert_eq!(levels[1].1, [188, 188, 188, 255, 188, 188, 188, 255]);
		assert_eq!(levels[2].1, [188, 188, 188, 255]);
		let data = as_slot(ModelSlot::Normal);
		assert_eq!(data.levels(0).nth(2).map(|l| l.1.to_vec()), Some(vec![128, 128, 128, 255]));
	}

	#[test]
	fn short_and_coverage_textures_become_whole_rgba() {
		let short = Arc::new(ImageData {
			width:  2,
			height: 3,
			format: ImageFormat::A8,
			bytes:  vec![10, 20, 30, 40, 50],
		});
		let image = rgba(short);
		assert_eq!((image.width, image.height, image.format), (2, 2, ImageFormat::Rgba8Premul));
		assert_eq!(image.bytes[4..8], [20; 4]);
		let empty = rgba(Arc::new(ImageData {
			width:  0,
			height: 4,
			format: ImageFormat::Rgba8Premul,
			bytes:  Vec::new(),
		}));
		assert_eq!((empty.width, empty.height, empty.bytes.len()), (1, 1, 4));
	}

	#[test]
	fn bounds_cover_visible_nodes_where_they_stand() {
		let on = |node: u32, position: Vec3| ModelVertex { node, ..vertex(position) };
		let vertices = vec![
			on(0, Vec3::ZERO),
			on(1, Vec3::new(1.0, 0.0, 0.0)),
			on(2, Vec3::new(50.0, 50.0, 50.0)),
			// Past the nodes listed: the model frame.
			on(7, Vec3::new(0.0, -1.0, 0.0)),
		];
		let point =
			|at: u32| ModelPart { topology: Topology::Points, range: at..at + 1, material: 0 };
		let parts = (0..4).map(point).collect();
		let model = Model::new(vertices, vec![0, 1, 2, 3], parts, vec![material()], Vec::new());
		assert_eq!(model.bounds(), Some([Vec3::new(0.0, -1.0, 0.0), Vec3::new(50.0, 50.0, 50.0)]));
		let up = Mat4::from_translation(Vec3::new(0.0, 0.0, 3.0));
		let posed = model.with_nodes(vec![Some(Mat4::IDENTITY), Some(up), None]);
		assert_eq!(
			posed.bounds(),
			Some([Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.0, 0.0, 3.0)]),
			"node 2 hidden"
		);
		assert_eq!(posed.nodes().len(), 3);
		let gone = posed.with_nodes(vec![None, None, None, None, None, None, None, None]);
		assert_eq!(gone.bounds(), None, "every node hidden");
	}

	#[test]
	fn lights_past_the_cap_are_counted() {
		let light = ModelLight {
			color:     [1.0; 3],
			intensity: 1.0,
			ambient:   0.0,
			kind:      ModelLightKind::Directional { direction: Vec3::new(0.0, 0.0, -1.0) },
			frame:     Mat4::IDENTITY,
		};
		let vrml = |count: usize, headlight: bool| {
			ModelLighting::Vrml { lights: vec![light; count], headlight }.dropped()
		};
		assert_eq!(ModelLighting::Studio.dropped(), 0);
		assert_eq!(vrml(MAX_MODEL_LIGHTS, false), 0);
		assert_eq!(vrml(MAX_MODEL_LIGHTS, true), 1, "the headlight takes a slot");
		assert_eq!(vrml(MAX_MODEL_LIGHTS + 5, true), 6);
	}

	#[test]
	fn empty_models_have_no_bounds_and_distinct_ids() {
		let a = Model::new(Vec::new(), vec![0, 1, 2], Vec::new(), Vec::new(), Vec::new());
		let b = Model::new(Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
		assert!(a.is_empty());
		assert_eq!(a.bounds(), None);
		assert_ne!(a.id(), b.id());
	}
}
