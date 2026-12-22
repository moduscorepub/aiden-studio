//! glTF materials and textures as [`Material`]s and [`Map`]s.
//!
//! Metallic-roughness with every texture slot, alpha modes, double-sided,
//! and the material extensions a static rendering shows:
//! `KHR_materials_unlit`, `emissive_strength`, `ior`, `specular`
//! (`specularColorTexture` preferred over `specularTexture` for the one
//! specular map), `clearcoat` and `sheen` (factors), `transmission`,
//! `volume` (its attenuation tints the transmitted base color by
//! Beer-Lambert over `thicknessFactor`), and the archived
//! `KHR_materials_pbrSpecularGlossiness` (as Blinn-Phong: specular color,
//! shininess from glossiness, the specular-glossiness texture as the
//! specular map). Not represented, so drawn as the underlying material:
//! the clearcoat, sheen and transmission textures, iridescence (thin-film
//! color shift), anisotropy (stretched highlights), dispersion, and texture
//! filtering modes. `KHR_materials_variants` shows the default (the
//! primitive's own material).
//!
//! Images: a `uri` path becomes [`MapSource::Files`] (the path, then its
//! bare file name), a `data:` URI or a buffer view [`MapSource::Encoded`];
//! `KHR_texture_basisu`, `EXT_texture_avif`, `EXT_texture_webp` and
//! `MSFT_texture_dds` sources are preferred over the fallback `source`.

use std::{cell::OnceCell, sync::Arc};

use aiden_color::linear_to_srgb;
use aiden_math::Vec2;

use super::{
	data::{Data, Uri},
	json::{self, Root, TextureInfo},
};
use crate::{AlphaMode, Channel, Map, MapSource, Material, Pbr, Wrap};

/// Builds materials, sharing each image's source between its uses.
pub struct Materials<'r> {
	/// The document.
	root:   &'r Root,
	/// Each image's source once read (None: unavailable).
	images: Vec<OnceCell<Option<MapSource>>>,
}

impl<'r> Materials<'r> {
	/// The materials of `root`.
	pub fn new(root: &'r Root) -> Self {
		Self { root, images: root.images.iter().map(|_| OnceCell::new()).collect() }
	}

	/// The glTF default material: white, fully rough metal, one-sided.
	pub fn fallback() -> Material {
		let mut m = Material::defined(String::from("default"));
		m.diffuse = Some([1.0; 3]);
		m.pbr = Some(Pbr::default());
		m.alpha_mode = AlphaMode::Opaque;
		m.one_sided = true;
		m
	}

	/// Material `index` (which must exist).
	pub fn material(&self, index: usize, data: &Data) -> Material {
		let Some(m) = self.root.materials.get(index) else {
			return Self::fallback();
		};
		let name = m
			.name
			.clone()
			.unwrap_or_else(|| format!("material {index}"));
		let mut out = Material::defined(name);
		let e = &m.extensions;
		let map = |info: &Option<TextureInfo>| info.as_ref().and_then(|i| self.map(i, data));
		let mut base;
		if let Some(sg) = &e.specular_glossiness {
			base = sg.diffuse_factor;
			out.diffuse_map = map(&sg.diffuse_texture);
			out.specular = Some(sg.specular_factor.map(linear_to_srgb));
			let alpha = (1.0 - sg.glossiness_factor.clamp(0.0, 1.0)).powi(2);
			out.shininess = Some((2.0 / (alpha * alpha).max(1e-6) - 2.0).clamp(1.0, 2048.0));
			out.specular_map = map(&sg.specular_glossiness_texture);
		} else {
			let p = &m.pbr_metallic_roughness;
			base = p.base_color_factor;
			out.diffuse_map = map(&p.base_color_texture);
			let mut pbr = Pbr {
				metallic: p.metallic_factor.clamp(0.0, 1.0),
				roughness: p.roughness_factor.clamp(0.0, 1.0),
				..Pbr::default()
			};
			if let Some(mr) = map(&p.metallic_roughness_texture) {
				out.metallic_map = Some(Map { channel: Some(Channel::B), ..mr.clone() });
				out.roughness_map = Some(Map { channel: Some(Channel::G), ..mr });
			}
			if let Some(ior) = &e.ior {
				pbr.ior = ior.ior;
			}
			if let Some(s) = &e.specular {
				pbr.specular = s.specular_factor;
				pbr.specular_color = s.specular_color_factor.map(linear_to_srgb);
				out.specular_map = map(&s.specular_color_texture).or_else(|| {
					map(&s.specular_texture).map(|m| Map { channel: Some(Channel::A), ..m })
				});
			}
			if let Some(c) = &e.clearcoat {
				pbr.clearcoat = c.clearcoat_factor;
				pbr.clearcoat_roughness = c.clearcoat_roughness_factor;
			}
			if let Some(t) = &e.transmission {
				pbr.transmission = t.transmission_factor.clamp(0.0, 1.0);
				if let Some(v) = e.volume.as_ref().filter(|_| pbr.transmission > 0.0) {
					let distance = v.attenuation_distance.unwrap_or(f32::INFINITY);
					if v.thickness_factor > 0.0 && distance > 0.0 && distance.is_finite() {
						let depth = v.thickness_factor / distance;
						for (b, c) in base.0.iter_mut().zip(v.attenuation_color) {
							*b *= c.clamp(0.0, 1.0).powf(depth);
						}
					}
				}
			}
			if let Some(s) = &e.sheen {
				pbr.sheen_color = s.sheen_color_factor.map(linear_to_srgb);
				pbr.sheen_roughness = s.sheen_roughness_factor;
			}
			out.pbr = Some(pbr);
		}
		out.diffuse =
			Some([base.0[0], base.0[1], base.0[2]].map(|c| linear_to_srgb(c.clamp(0.0, 1.0))));
		out.opacity = base.0[3].clamp(0.0, 1.0);
		if let Some(info) = &m.normal_texture {
			out.normal_map = self.map(info, data);
			out.normal_scale = Vec2::splat(info.scale);
		}
		if let Some(info) = &m.occlusion_texture {
			out.occlusion_map = self
				.map(info, data)
				.map(|m| Map { channel: Some(Channel::R), ..m });
			out.occlusion_strength = info.strength.clamp(0.0, 1.0);
		}
		let strength = e
			.emissive_strength
			.as_ref()
			.map_or(1.0, |s| s.emissive_strength);
		let emissive = m.emissive_factor.map(|c| c.max(0.0) * strength);
		if emissive.iter().any(|&c| c > 0.0) {
			out.emissive = Some(emissive.map(linear_to_srgb));
			out.emissive_map = map(&m.emissive_texture);
		}
		out.alpha_mode = match m.alpha_mode.as_str() {
			"MASK" => AlphaMode::Mask(m.alpha_cutoff),
			"BLEND" => AlphaMode::Blend,
			_ => AlphaMode::Opaque,
		};
		out.one_sided = !m.double_sided;
		out.unlit = e.unlit.is_some();
		out
	}

	/// The map a texture info names: image, sampler wrap, texture
	/// coordinate set and `KHR_texture_transform`.
	fn map(&self, info: &TextureInfo, data: &Data) -> Option<Map> {
		let texture = self.root.textures.get(info.index)?;
		let x = &texture.extensions;
		let candidates = [&x.basisu, &x.avif, &x.webp, &x.dds]
			.into_iter()
			.filter_map(|s| s.as_ref().and_then(|s| s.source))
			.chain(texture.source);
		let mut source: Option<MapSource> = None;
		for image in candidates {
			let Some(found) = self.image(image, data) else {
				continue;
			};
			if source.is_none() {
				source = Some(found.clone());
			} else if let (Some(MapSource::Files(paths)), MapSource::Files(more)) =
				(&mut source, found)
			{
				// Later file candidates are fallbacks for the first.
				for path in more {
					if !paths.contains(path) {
						paths.push(path.clone());
					}
				}
			}
		}
		let mut map = Map::new(source?);
		if let Some(sampler) = texture.sampler.and_then(|s| self.root.samplers.get(s)) {
			map.wrap = [wrap(sampler.wrap_s), wrap(sampler.wrap_t)];
		}
		let mut tex_coord = info.tex_coord;
		if let Some(t) = &info.extensions.transform {
			tex_coord = t.tex_coord.unwrap_or(tex_coord);
			// glTF transforms top-left UVs: uv' = T·R·S·uv with R rotating
			// by `rotation` the other way. Conjugated by the v flip
			// (u, 1 − v) it is R(rotation)·(uv ∘ scale) + offset' in
			// bottom-left space, offset' = (ou + sin·sv, 1 − cos·sv − ov).
			let (sin, cos) = t.rotation.sin_cos();
			map.scale = t.scale;
			map.rotation = t.rotation;
			map.offset = Vec2::new(t.offset.x + sin * t.scale.y, 1.0 - cos * t.scale.y - t.offset.y);
		}
		map.uv_set = u8::from(tex_coord == 1);
		Some(map)
	}

	/// Image `index`'s source.
	fn image(&self, index: usize, data: &Data) -> Option<&MapSource> {
		self
			.images
			.get(index)?
			.get_or_init(|| image_source(&self.root.images[index], index, data))
			.as_ref()
	}
}

/// Where an image's bytes are.
fn image_source(image: &json::Image, index: usize, data: &Data) -> Option<MapSource> {
	if let Some(uri) = &image.uri {
		return match Uri::new(uri) {
			Uri::Data { media, bytes } => Some(MapSource::Encoded {
				name:  image.name.clone().unwrap_or(media),
				bytes: Arc::from(bytes),
			}),
			Uri::Broken => {
				data.skip();
				None
			},
			Uri::Path(path) => {
				let mut paths = vec![path.clone()];
				if let Some((_, file)) = path.rsplit_once('/')
					&& !file.is_empty()
				{
					paths.push(file.to_owned());
				}
				Some(MapSource::Files(paths))
			},
		};
	}
	let bytes = data.view(image.buffer_view?)?;
	let name = image
		.name
		.clone()
		.or_else(|| image.mime_type.clone())
		.unwrap_or_else(|| format!("image {index}"));
	Some(MapSource::Encoded { name, bytes: Arc::from(bytes) })
}

/// The wrap mode a sampler's GL constant names.
const fn wrap(mode: u32) -> Wrap {
	match mode {
		33071 => Wrap::Clamp,
		33648 => Wrap::Mirror,
		_ => Wrap::Repeat,
	}
}
