//! The glTF 2.0 JSON schema, as far as a static model needs it: what the
//! document lists, with the spec's defaults. Animations, lights and the
//! other parts that do not change the rest pose are not read.

use std::collections::BTreeMap;

use serde::Deserialize;
use aiden_color::Rgba;
use aiden_math::{Mat4, Quat, Vec2, Vec3};

/// Reads a four-component color, the `[r, g, b, a]` shape the glTF schema
/// writes and [`Rgba`] stores, while `Rgba` itself has no serde support.
fn rgba<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Rgba, D::Error> {
	<[f32; 4]>::deserialize(deserializer).map(Rgba)
}

/// The top-level glTF object.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Root {
	/// `asset.version`, checked for 2.x.
	pub asset:               Asset,
	/// Extensions a loader must support to show the file.
	pub extensions_required: Vec<String>,
	/// Typed views into buffers.
	pub accessors:           Vec<Accessor>,
	/// Binary blobs.
	pub buffers:             Vec<Buffer>,
	/// Byte ranges of buffers.
	pub buffer_views:        Vec<BufferView>,
	/// Cameras nodes point at.
	pub cameras:             Vec<Camera>,
	/// Image sources.
	pub images:              Vec<Image>,
	/// Surface descriptions.
	pub materials:           Vec<Material>,
	/// Geometry.
	pub meshes:              Vec<Mesh>,
	/// The scene graph.
	pub nodes:               Vec<Node>,
	/// Texture addressing.
	pub samplers:            Vec<Sampler>,
	/// The default scene.
	pub scene:               Option<usize>,
	/// Root node lists.
	pub scenes:              Vec<Scene>,
	/// Joint hierarchies.
	pub skins:               Vec<Skin>,
	/// Image + sampler pairs.
	pub textures:            Vec<Texture>,
}

/// `asset`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Asset {
	/// The glTF version, `"2.0"`.
	pub version: String,
}

/// An `accessor`: `count` elements of `type` in `componentType`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Accessor {
	/// The view holding the elements; None: all zeros (then `sparse`).
	pub buffer_view:    Option<usize>,
	/// Offset into the view.
	pub byte_offset:    usize,
	/// 5120 byte … 5126 float.
	pub component_type: u32,
	/// Integers map onto 0..=1 (unsigned) or −1..=1 (signed).
	pub normalized:     bool,
	/// Number of elements.
	pub count:          usize,
	/// `SCALAR`, `VEC2` … `MAT4`.
	#[serde(rename = "type")]
	pub kind:           String,
	/// Elements replaced after the dense ones are read.
	pub sparse:         Option<Sparse>,
}

impl Default for Accessor {
	fn default() -> Self {
		Self {
			buffer_view:    None,
			byte_offset:    0,
			component_type: 5126,
			normalized:     false,
			count:          0,
			kind:           String::from("SCALAR"),
			sparse:         None,
		}
	}
}

/// `accessor.sparse`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Sparse {
	/// How many elements are replaced.
	pub count:   usize,
	/// Which elements.
	pub indices: SparseIndices,
	/// Their values, tightly packed.
	pub values:  SparseValues,
}

/// `accessor.sparse.indices`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SparseIndices {
	/// The view holding them.
	pub buffer_view:    usize,
	/// Offset into the view.
	pub byte_offset:    usize,
	/// 5121, 5123 or 5125.
	pub component_type: u32,
}

impl Default for SparseIndices {
	fn default() -> Self {
		Self { buffer_view: usize::MAX, byte_offset: 0, component_type: 5125 }
	}
}

/// `accessor.sparse.values`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SparseValues {
	/// The view holding them.
	pub buffer_view: usize,
	/// Offset into the view.
	pub byte_offset: usize,
}

impl Default for SparseValues {
	fn default() -> Self {
		Self { buffer_view: usize::MAX, byte_offset: 0 }
	}
}

/// A `buffer`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Buffer {
	/// A relative path or `data:` URI; None: the GLB binary chunk (buffer 0)
	/// or a meshopt fallback placeholder.
	pub uri:         Option<String>,
	/// Its declared length.
	pub byte_length: usize,
}

/// A `bufferView`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BufferView {
	/// The buffer.
	pub buffer:      usize,
	/// Offset into it.
	pub byte_offset: usize,
	/// Length of the range.
	pub byte_length: usize,
	/// Bytes between vertex attribute elements; None: tightly packed.
	pub byte_stride: Option<usize>,
	/// `EXT_meshopt_compression` / `KHR_meshopt_compression`.
	pub extensions:  ViewExtensions,
}

/// `bufferView.extensions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ViewExtensions {
	/// The ratified Khronos meshopt extension (v0 and v1 streams).
	#[serde(rename = "KHR_meshopt_compression")]
	pub khr_meshopt: Option<Meshopt>,
	/// The vendor meshopt extension (v0 streams).
	#[serde(rename = "EXT_meshopt_compression")]
	pub ext_meshopt: Option<Meshopt>,
}

/// A meshopt-compressed source of a buffer view.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Meshopt {
	/// The buffer holding the compressed bytes.
	pub buffer:      usize,
	/// Offset into it.
	pub byte_offset: usize,
	/// Compressed length.
	pub byte_length: usize,
	/// Element size of the decoded data.
	pub byte_stride: usize,
	/// Decoded element count.
	pub count:       usize,
	/// `ATTRIBUTES`, `TRIANGLES` or `INDICES`.
	pub mode:        String,
	/// `NONE`, `OCTAHEDRAL`, `QUATERNION`, `EXPONENTIAL` or `COLOR`.
	pub filter:      Option<String>,
}

/// A `camera`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Camera {
	/// `perspective` or `orthographic`.
	#[serde(rename = "type")]
	pub kind:         String,
	/// Perspective parameters.
	pub perspective:  Option<Perspective>,
	/// Orthographic parameters.
	pub orthographic: Option<Orthographic>,
}

/// `camera.perspective`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Perspective {
	/// Vertical field of view, radians.
	pub yfov:         f32,
	/// Width over height; None: the viewport's.
	pub aspect_ratio: Option<f32>,
}

/// `camera.orthographic`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Orthographic {
	/// Half the view's width.
	pub xmag: f32,
	/// Half the view's height.
	pub ymag: f32,
}

/// An `image`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Image {
	/// A relative path or `data:` URI.
	pub uri:         Option<String>,
	/// The view holding the encoded image (with `mimeType`).
	pub buffer_view: Option<usize>,
	/// `image/png`, `image/jpeg`, `image/ktx2` …
	pub mime_type:   Option<String>,
	/// Its name.
	pub name:        Option<String>,
}

/// A `sampler`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sampler {
	/// Addressing along u.
	pub wrap_s: u32,
	/// Addressing along v.
	pub wrap_t: u32,
}

impl Default for Sampler {
	fn default() -> Self {
		Self { wrap_s: REPEAT, wrap_t: REPEAT }
	}
}

/// `GL_REPEAT`, the default wrap mode.
pub const REPEAT: u32 = 10497;

/// A `texture`: an image (or an extension's image) and a sampler.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Texture {
	/// The sampler; None: repeat.
	pub sampler:    Option<usize>,
	/// The image (PNG or JPEG fallback when an extension gives another).
	pub source:     Option<usize>,
	/// Images in other formats.
	pub extensions: TextureExtensions,
}

/// `texture.extensions`: alternative image sources.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TextureExtensions {
	/// `KHR_texture_basisu`: a KTX2 image.
	#[serde(rename = "KHR_texture_basisu")]
	pub basisu: Option<Source>,
	/// `EXT_texture_webp`.
	#[serde(rename = "EXT_texture_webp")]
	pub webp:   Option<Source>,
	/// `EXT_texture_avif`.
	#[serde(rename = "EXT_texture_avif")]
	pub avif:   Option<Source>,
	/// `MSFT_texture_dds`.
	#[serde(rename = "MSFT_texture_dds")]
	pub dds:    Option<Source>,
}

/// An extension's image index.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Source {
	/// The image.
	pub source: Option<usize>,
}

/// A `textureInfo` (also `normalTextureInfo` and
/// `occlusionTextureInfo`).
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextureInfo {
	/// The texture.
	pub index:      usize,
	/// Which `TEXCOORD_n` it reads.
	pub tex_coord:  u32,
	/// Normal maps: xy scale.
	pub scale:      f32,
	/// Occlusion maps: how much applies.
	pub strength:   f32,
	/// `KHR_texture_transform`.
	pub extensions: TextureInfoExtensions,
}

impl Default for TextureInfo {
	fn default() -> Self {
		Self {
			index:      usize::MAX,
			tex_coord:  0,
			scale:      1.0,
			strength:   1.0,
			extensions: TextureInfoExtensions::default(),
		}
	}
}

/// `textureInfo.extensions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct TextureInfoExtensions {
	/// `KHR_texture_transform`.
	#[serde(rename = "KHR_texture_transform")]
	pub transform: Option<TextureTransform>,
}

/// `KHR_texture_transform`, in glTF's top-left UV space.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TextureTransform {
	/// Added last.
	pub offset:    Vec2,
	/// Radians, applied after `scale`.
	pub rotation:  f32,
	/// Applied first.
	pub scale:     Vec2,
	/// Overrides the texture info's `texCoord`.
	pub tex_coord: Option<u32>,
}

impl Default for TextureTransform {
	fn default() -> Self {
		Self { offset: Vec2::ZERO, rotation: 0.0, scale: Vec2::ONE, tex_coord: None }
	}
}

/// A `material`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Material {
	/// Its name.
	pub name:                   Option<String>,
	/// Metallic-roughness parameters.
	pub pbr_metallic_roughness: PbrMetallicRoughness,
	/// Tangent-space normal map.
	pub normal_texture:         Option<TextureInfo>,
	/// Ambient occlusion (R).
	pub occlusion_texture:      Option<TextureInfo>,
	/// Emission map.
	pub emissive_texture:       Option<TextureInfo>,
	/// Linear emission color.
	pub emissive_factor:        [f32; 3],
	/// `OPAQUE`, `MASK` or `BLEND`.
	pub alpha_mode:             String,
	/// The `MASK` threshold.
	pub alpha_cutoff:           f32,
	/// Back faces drawn too.
	pub double_sided:           bool,
	/// The material extensions.
	pub extensions:             MaterialExtensions,
}

impl Default for Material {
	fn default() -> Self {
		Self {
			name:                   None,
			pbr_metallic_roughness: PbrMetallicRoughness::default(),
			normal_texture:         None,
			occlusion_texture:      None,
			emissive_texture:       None,
			emissive_factor:        [0.0; 3],
			alpha_mode:             String::from("OPAQUE"),
			alpha_cutoff:           0.5,
			double_sided:           false,
			extensions:             MaterialExtensions::default(),
		}
	}
}

/// `material.pbrMetallicRoughness`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PbrMetallicRoughness {
	/// Linear RGBA.
	#[serde(deserialize_with = "rgba")]
	pub base_color_factor:          Rgba,
	/// sRGB RGBA texture.
	pub base_color_texture:         Option<TextureInfo>,
	/// Metalness.
	pub metallic_factor:            f32,
	/// Perceptual roughness.
	pub roughness_factor:           f32,
	/// Roughness in G, metalness in B.
	pub metallic_roughness_texture: Option<TextureInfo>,
}

impl Default for PbrMetallicRoughness {
	fn default() -> Self {
		Self {
			base_color_factor:          Rgba([1.0; 4]),
			base_color_texture:         None,
			metallic_factor:            1.0,
			roughness_factor:           1.0,
			metallic_roughness_texture: None,
		}
	}
}

/// `material.extensions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct MaterialExtensions {
	/// `KHR_materials_unlit`.
	#[serde(rename = "KHR_materials_unlit")]
	pub unlit:               Option<serde::de::IgnoredAny>,
	/// `KHR_materials_emissive_strength`.
	#[serde(rename = "KHR_materials_emissive_strength")]
	pub emissive_strength:   Option<EmissiveStrength>,
	/// `KHR_materials_ior`.
	#[serde(rename = "KHR_materials_ior")]
	pub ior:                 Option<Ior>,
	/// `KHR_materials_specular`.
	#[serde(rename = "KHR_materials_specular")]
	pub specular:            Option<Specular>,
	/// `KHR_materials_clearcoat`.
	#[serde(rename = "KHR_materials_clearcoat")]
	pub clearcoat:           Option<Clearcoat>,
	/// `KHR_materials_transmission`.
	#[serde(rename = "KHR_materials_transmission")]
	pub transmission:        Option<Transmission>,
	/// `KHR_materials_volume`.
	#[serde(rename = "KHR_materials_volume")]
	pub volume:              Option<Volume>,
	/// `KHR_materials_sheen`.
	#[serde(rename = "KHR_materials_sheen")]
	pub sheen:               Option<Sheen>,
	/// `KHR_materials_pbrSpecularGlossiness` (archived, still in older
	/// files).
	#[serde(rename = "KHR_materials_pbrSpecularGlossiness")]
	pub specular_glossiness: Option<SpecularGlossiness>,
}

/// `KHR_materials_emissive_strength`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EmissiveStrength {
	/// Multiplies `emissiveFactor`.
	pub emissive_strength: f32,
}

impl Default for EmissiveStrength {
	fn default() -> Self {
		Self { emissive_strength: 1.0 }
	}
}

/// `KHR_materials_ior`.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Ior {
	/// Index of refraction.
	pub ior: f32,
}

impl Default for Ior {
	fn default() -> Self {
		Self { ior: 1.5 }
	}
}

/// `KHR_materials_specular`.
#[expect(clippy::struct_field_names, reason = "the extension's property names")]
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Specular {
	/// Strength of the dielectric reflection.
	pub specular_factor:        f32,
	/// Strength texture (A).
	pub specular_texture:       Option<TextureInfo>,
	/// Linear F0 tint.
	pub specular_color_factor:  [f32; 3],
	/// Tint texture (RGB, sRGB).
	pub specular_color_texture: Option<TextureInfo>,
}

impl Default for Specular {
	fn default() -> Self {
		Self {
			specular_factor:        1.0,
			specular_texture:       None,
			specular_color_factor:  [1.0; 3],
			specular_color_texture: None,
		}
	}
}

/// `KHR_materials_clearcoat`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Clearcoat {
	/// Layer strength.
	pub clearcoat_factor:           f32,
	/// Layer roughness.
	pub clearcoat_roughness_factor: f32,
}

/// `KHR_materials_transmission`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Transmission {
	/// Fraction of light passing through.
	pub transmission_factor: f32,
}

/// `KHR_materials_volume`.
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Volume {
	/// Thickness of the volume, in mesh units.
	pub thickness_factor:     f32,
	/// Distance light travels before it is attenuated to
	/// `attenuationColor`; None: infinite.
	pub attenuation_distance: Option<f32>,
	/// Linear color white light turns into after `attenuationDistance`.
	pub attenuation_color:    [f32; 3],
}

impl Default for Volume {
	fn default() -> Self {
		Self { thickness_factor: 0.0, attenuation_distance: None, attenuation_color: [1.0; 3] }
	}
}

/// `KHR_materials_sheen`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sheen {
	/// Linear sheen color.
	pub sheen_color_factor:     [f32; 3],
	/// Sheen roughness.
	pub sheen_roughness_factor: f32,
}

/// `KHR_materials_pbrSpecularGlossiness`.
#[expect(clippy::struct_field_names, reason = "the extension's property names")]
#[derive(Debug, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SpecularGlossiness {
	/// Linear RGBA diffuse.
	#[serde(deserialize_with = "rgba")]
	pub diffuse_factor:              Rgba,
	/// sRGB RGBA diffuse texture.
	pub diffuse_texture:             Option<TextureInfo>,
	/// Linear specular color.
	pub specular_factor:             [f32; 3],
	/// Glossiness, 1 − roughness.
	pub glossiness_factor:           f32,
	/// Specular (sRGB RGB) and glossiness (A).
	pub specular_glossiness_texture: Option<TextureInfo>,
}

impl Default for SpecularGlossiness {
	fn default() -> Self {
		Self {
			diffuse_factor:              Rgba([1.0; 4]),
			diffuse_texture:             None,
			specular_factor:             [1.0; 3],
			glossiness_factor:           1.0,
			specular_glossiness_texture: None,
		}
	}
}

/// A `mesh`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Mesh {
	/// Its primitives.
	pub primitives: Vec<Primitive>,
	/// Default morph target weights.
	pub weights:    Vec<f32>,
}

/// A `mesh.primitive`.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Primitive {
	/// Attribute name → accessor.
	pub attributes: BTreeMap<String, usize>,
	/// Index accessor; None: vertices in order.
	pub indices:    Option<usize>,
	/// The material; None: the default material.
	pub material:   Option<usize>,
	/// 0 points … 6 triangle fan.
	pub mode:       u32,
	/// Morph targets: attribute name → displacement accessor.
	pub targets:    Vec<BTreeMap<String, usize>>,
	/// `KHR_draco_mesh_compression`.
	pub extensions: PrimitiveExtensions,
}

impl Default for Primitive {
	fn default() -> Self {
		Self {
			attributes: BTreeMap::new(),
			indices:    None,
			material:   None,
			mode:       4,
			targets:    Vec::new(),
			extensions: PrimitiveExtensions::default(),
		}
	}
}

/// `primitive.extensions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct PrimitiveExtensions {
	/// `KHR_draco_mesh_compression`.
	#[serde(rename = "KHR_draco_mesh_compression")]
	pub draco: Option<Draco>,
}

/// `KHR_draco_mesh_compression`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Draco {
	/// The view holding the Draco stream.
	pub buffer_view: usize,
	/// Attribute name → Draco attribute unique id.
	pub attributes:  BTreeMap<String, u32>,
}

/// A `node`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Node {
	/// Child nodes.
	pub children:    Vec<usize>,
	/// The mesh it places.
	pub mesh:        Option<usize>,
	/// The camera it places.
	pub camera:      Option<usize>,
	/// The skin deforming its mesh.
	pub skin:        Option<usize>,
	/// Column-major local transform (instead of TRS).
	pub matrix:      Option<Mat4>,
	/// Translation.
	pub translation: Option<Vec3>,
	/// Unit quaternion x, y, z, w.
	pub rotation:    Option<Quat>,
	/// Scale.
	pub scale:       Option<Vec3>,
	/// Morph weights overriding the mesh's.
	pub weights:     Option<Vec<f32>>,
	/// `EXT_mesh_gpu_instancing`.
	pub extensions:  NodeExtensions,
}

/// `node.extensions`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct NodeExtensions {
	/// `EXT_mesh_gpu_instancing`.
	#[serde(rename = "EXT_mesh_gpu_instancing")]
	pub instancing: Option<Instancing>,
	/// `KHR_node_visibility`.
	#[serde(rename = "KHR_node_visibility")]
	pub visibility: Option<Visibility>,
}

/// `KHR_node_visibility`.
#[derive(Debug, Deserialize)]
#[serde(default)]
pub struct Visibility {
	/// False hides the node's mesh and its descendants.
	pub visible: bool,
}

impl Default for Visibility {
	fn default() -> Self {
		Self { visible: true }
	}
}

/// `EXT_mesh_gpu_instancing`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Instancing {
	/// `TRANSLATION`, `ROTATION`, `SCALE` → accessor.
	pub attributes: BTreeMap<String, usize>,
}

/// A `scene`.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Scene {
	/// Root nodes.
	pub nodes: Vec<usize>,
}

/// A `skin`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Skin {
	/// MAT4 accessor; None: identities.
	pub inverse_bind_matrices: Option<usize>,
	/// Joint nodes.
	pub joints:                Vec<usize>,
}
