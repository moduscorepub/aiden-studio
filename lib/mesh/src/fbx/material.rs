//! Materials and textures: `FbxSurfaceLambert`/`FbxSurfacePhong`
//! properties (colors times their factors, the transparency conventions the
//! exporters disagree on), the PBR properties 3ds Max Physical, Stingray PBS
//! and Arnold/Maya Standard Surface materials write under `3dsMax|…` and
//! `Maya|…`, and the textures connected to material properties: file names
//! (resolved to the model's folder), embedded `Video` content, UV
//! transforms, wrapping and UV sets. A `LayeredTexture` shows its first
//! layer; a texture's `Cropping` and a glossiness map (`ShininessExponent`)
//! have no counterpart in the material model and are ignored.

use std::sync::Arc;

use aiden_color::{linear_to_srgb, srgb_to_linear};
use aiden_encoding::base64::decode_lenient;
use aiden_hash::HashMap;
use aiden_math::{DMat2, DVec2, DVec3, Mat2, Vec2, Vec3};

use super::{
	scene::{Prop, Scene},
	tree::{Node, Value},
};
use crate::{AlphaMode, Channel, Map, MapSource, Material, Pbr, Slot, Wrap, resolve};

/// Embedded video content already decoded, by object.
pub type Videos = HashMap<u32, Option<Arc<[u8]>>>;

/// The material slot a classic (Lambert/Phong) property's texture fills.
const fn classic_slot(prop: &[u8]) -> Option<Slot> {
	Some(match prop {
		b"DiffuseColor" | b"Diffuse" | b"DiffuseFactor" => Slot::Diffuse,
		b"NormalMap" => Slot::Normal,
		b"Bump" | b"BumpFactor" => Slot::Bump,
		b"SpecularColor" | b"SpecularFactor" | b"Specular" => Slot::Specular,
		b"EmissiveColor" | b"EmissiveFactor" | b"Emissive" => Slot::Emissive,
		b"TransparentColor" | b"TransparencyFactor" => Slot::Opacity,
		_ => return None,
	})
}

/// A prefixed (`Maya|baseColor`, `3dsMax|Parameters|base_color_map`)
/// property name reduced to its last segment, lowercase, without
/// underscores, so `camelCase` and `snake_case` spellings meet.
fn normalized(name: &[u8]) -> Option<Vec<u8>> {
	let at = name.iter().rposition(|&b| b == b'|')?;
	Some(
		name[at + 1..]
			.iter()
			.filter(|&&b| b != b'_')
			.map(u8::to_ascii_lowercase)
			.collect(),
	)
}

/// The slot a PBR property's texture fills (normalized name).
const fn pbr_slot(key: &[u8]) -> Option<Slot> {
	Some(match key {
		b"basecolor" | b"texcolormap" | b"basecolormap" => Slot::Diffuse,
		b"normalcamera" | b"texnormalmap" | b"normmap" | b"normalmap" => Slot::Normal,
		b"bumpmap" => Slot::Bump,
		b"metalness" | b"metallic" | b"texmetallicmap" | b"metalnessmap" => Slot::Metallic,
		b"specularroughness" | b"roughness" | b"texroughnessmap" | b"roughnessmap" => Slot::Roughness,
		b"emissioncolor" | b"texemissivemap" | b"emitcolormap" | b"emissive" => Slot::Emissive,
		b"texaomap" | b"aomap" => Slot::Occlusion,
		b"opacity" | b"cutoutmap" | b"opacitymap" => Slot::Opacity,
		b"specularcolor" | b"reflcolormap" | b"specularmap" => Slot::Specular,
		_ => return None,
	})
}

/// Stingray's per-map switches: a map whose switch is 0 is not shown.
const SWITCHES: [(&[u8], Slot); 6] = [
	(b"usecolormap".as_slice(), Slot::Diffuse),
	(b"usenormalmap".as_slice(), Slot::Normal),
	(b"usemetallicmap".as_slice(), Slot::Metallic),
	(b"useroughnessmap".as_slice(), Slot::Roughness),
	(b"useemissivemap".as_slice(), Slot::Emissive),
	(b"useaomap".as_slice(), Slot::Occlusion),
];

/// `c` (sRGB) times `factor` in linear light, encoded back without
/// clamping (emission brighter than white stays so).
fn scale_srgb(c: DVec3, factor: f64) -> Vec3 {
	Vec3::new(
		linear_to_srgb(srgb_to_linear(c.x) * factor) as f32,
		linear_to_srgb(srgb_to_linear(c.y) * factor) as f32,
		linear_to_srgb(srgb_to_linear(c.z) * factor) as f32,
	)
}

/// Builds material object `i`; `uv_names` are the UV sets of the mesh it
/// is first drawn on (texture `UVSet`s pick among them), `diffuse` a
/// diffuse texture applied to it from elsewhere (FBX 6 textures the
/// polygons choose).
pub fn material(
	scene: &Scene,
	i: u32,
	uv_names: &[&[u8]],
	diffuse: Option<Map>,
	videos: &mut Videos,
) -> Material {
	let Some(object) = scene.object(i) else {
		return Material::defined(String::new());
	};
	let mut m = Material::defined(String::from_utf8_lossy(object.name).into_owned());
	m.diffuse_map = diffuse;
	let shading = object
		.node
		.child(b"ShadingModel")
		.and_then(|n| n.string(0))
		.unwrap_or_default()
		.to_ascii_lowercase();
	let pbr_props: Vec<(Vec<u8>, Prop)> = scene
		.own_props(i)
		.filter_map(|p| normalized(p.name()).map(|k| (k, p)))
		.collect();
	let find = |key: &[u8]| pbr_props.iter().find(|(k, _)| k == key).map(|&(_, p)| p);
	let num = |key: &[u8]| find(key).and_then(Prop::number);
	let col = |key: &[u8]| {
		find(key)
			.filter(|p| p.values().len() >= 3)
			.and_then(Prop::vec3)
	};

	for link in scene.sources(i) {
		let Some(prop) = link.prop else {
			continue;
		};
		let slot = match normalized(prop) {
			Some(key) => pbr_slot(&key),
			None => classic_slot(prop),
		};
		let Some(mut slot) = slot else {
			continue;
		};
		if slot == Slot::Bump && looks_like_normal_map(scene, link.object) {
			slot = Slot::Normal;
		}
		if m.map(slot).is_some() {
			continue;
		}
		if let Some(mut map) = texture_map(scene, link.object, uv_names, videos) {
			if matches!(slot, Slot::Metallic | Slot::Roughness) {
				map.channel = Some(Channel::R);
			}
			*m.map_mut(slot) = Some(map);
		}
	}
	for (key, slot) in SWITCHES {
		if num(key).is_some_and(|v| v == 0.0) {
			*m.map_mut(slot) = None;
		}
	}
	// 3ds Max Physical: `base_color_map_on` and the like.
	for (key, prop) in &pbr_props {
		let slot = key.strip_suffix(b"on").and_then(pbr_slot);
		if let Some(slot) = slot.filter(|_| prop.number().is_some_and(|v| v == 0.0)) {
			*m.map_mut(slot) = None;
		}
	}

	let number = |name: &[u8]| scene.prop(i, name).and_then(Prop::number);
	let color = |name: &[u8]| scene.prop(i, name).and_then(Prop::vec3);
	// Lambert/Phong; a texture replaces the color it is connected to (as
	// Maya and 3ds Max draw it), the factor still scales it.
	let diffuse_factor = number(b"DiffuseFactor").unwrap_or(1.0);
	let diffuse = if m.diffuse_map.is_some() {
		Some(DVec3::splat(diffuse_factor))
	} else {
		color(b"DiffuseColor")
			.map(|c| c * diffuse_factor)
			.or_else(|| color(b"Diffuse"))
	};
	m.diffuse = diffuse.map(|c| c.as_vec3().to_array());
	let specular_factor = number(b"SpecularFactor").unwrap_or(1.0);
	m.specular = if shading == b"lambert" {
		Some([0.0; 3])
	} else if m.specular_map.is_some() {
		Some([specular_factor as f32; 3])
	} else {
		color(b"SpecularColor")
			.map(|c| (c * specular_factor).as_vec3().to_array())
			.or_else(|| color(b"Specular").map(|c| c.as_vec3().to_array()))
	};
	m.shininess = number(b"ShininessExponent")
		.or_else(|| number(b"Shininess"))
		.map(|s| s as f32);
	let emissive_factor = number(b"EmissiveFactor").unwrap_or(1.0);
	let emissive = color(b"EmissiveColor")
		.or_else(|| color(b"Emissive"))
		.unwrap_or(DVec3::ZERO);
	let emissive = if m.emissive_map.is_some() && emissive == DVec3::ZERO {
		DVec3::ONE
	} else {
		emissive
	};
	m.emissive =
		Some(scale_srgb(emissive, emissive_factor).to_array()).filter(|e| e.iter().any(|&c| c > 0.0));
	// FBX SDK: the legacy `Opacity` the exporters write, else
	// 1 − TransparencyFactor × mean(TransparentColor) (Maya writes the
	// factor 1 and the color, Blender the factor as 1 − alpha).
	let opacity = scene
		.own_prop(i, b"Opacity")
		.and_then(Prop::number)
		.unwrap_or_else(|| {
			let t = color(b"TransparentColor").unwrap_or(DVec3::ZERO);
			1.0 - number(b"TransparencyFactor").unwrap_or(0.0) * (t[0] + t[1] + t[2]) / 3.0
		});
	m.opacity = opacity.clamp(0.0, 1.0) as f32;
	m.unlit = matches!(shading.as_slice(), b"constant" | b"unlit");
	m.bump_scale = number(b"BumpFactor").unwrap_or(1.0) as f32 / 256.0;

	let is_pbr = [&b"basecolor"[..], b"metalness", b"metallic", b"specularroughness", b"roughness"]
		.iter()
		.any(|k| find(k).is_some());
	if is_pbr {
		let weight = num(b"base").or_else(|| num(b"baseweight")).unwrap_or(1.0);
		if m.diffuse_map.is_some() {
			m.diffuse = Some([weight as f32; 3]);
		} else if let Some(base) = col(b"basecolor") {
			m.diffuse = Some((base * weight).as_vec3().to_array());
		}
		let mut roughness = num(b"specularroughness")
			.or_else(|| num(b"roughness"))
			.unwrap_or(0.5);
		if num(b"roughnessinv").is_some_and(|v| v != 0.0) {
			roughness = 1.0 - roughness;
		}
		// 3ds Max PBR (Spec/Gloss): `useGlossiness` 1 reads glossiness, 2
		// roughness.
		if let Some(gloss) =
			num(b"glossiness").filter(|_| num(b"useglossiness").is_none_or(|u| u == 1.0))
		{
			roughness = 1.0 - gloss;
		}
		let sheen = num(b"sheen").unwrap_or(0.0);
		// `specular` is a strength (Arnold) or, with three channels, the
		// specular color of a Spec/Gloss material (3ds Max PBR).
		let specular = find(b"specular");
		let specular_color = specular
			.filter(|p| p.values().len() >= 3)
			.and_then(Prop::vec3);
		let strength = specular
			.filter(|p| p.values().len() < 3)
			.and_then(Prop::number);
		m.pbr = Some(Pbr {
			metallic: num(b"metalness")
				.or_else(|| num(b"metallic"))
				.unwrap_or(0.0) as f32,
			roughness: roughness.clamp(0.0, 1.0) as f32,
			ior: num(b"specularior")
				.or_else(|| num(b"transior"))
				.unwrap_or(1.5) as f32,
			specular: strength.or_else(|| num(b"reflectivity")).unwrap_or(1.0) as f32,
			specular_color: col(b"specularcolor")
				.or(specular_color)
				.or_else(|| col(b"reflcolor"))
				.unwrap_or(DVec3::ONE)
				.as_vec3()
				.to_array(),
			clearcoat: num(b"coat").or_else(|| num(b"coating")).unwrap_or(0.0) as f32,
			clearcoat_roughness: num(b"coatroughness").unwrap_or(0.0) as f32,
			transmission: num(b"transmission")
				.or_else(|| num(b"transparency"))
				.unwrap_or(0.0) as f32,
			sheen_color: (col(b"sheencolor").unwrap_or(DVec3::ONE) * sheen)
				.as_vec3()
				.to_array(),
			sheen_roughness: num(b"sheenroughness").unwrap_or(0.3) as f32,
			..Pbr::default()
		});
		m.specular = None;
		// Arnold: an emission weight (0 by default) times a color; 3ds Max
		// Physical and PBR: a color times a weight (1 by default);
		// Stingray: an emissive color times an intensity.
		let stingray = find(b"emissive").filter(|p| p.values().len() >= 3);
		let (color, weight) = if let Some(p) = stingray {
			(p.vec3(), num(b"emissiveintensity").unwrap_or(1.0))
		} else if let Some(c) = col(b"emitcolor") {
			(Some(c), num(b"emission").unwrap_or(1.0))
		} else {
			(col(b"emissioncolor"), num(b"emission").unwrap_or(0.0))
		};
		let color = if m.emissive_map.is_some() {
			Some(DVec3::ONE)
		} else {
			color
		};
		if let Some(c) = color {
			m.emissive = Some(scale_srgb(c, weight).to_array()).filter(|e| e.iter().any(|&c| c > 0.0));
		}
		if let Some(o) = col(b"opacity") {
			m.opacity = (((o[0] + o[1] + o[2]) / 3.0).clamp(0.0, 1.0)) as f32;
		}
		if let Some(amount) = num(b"bumpmapamt") {
			m.normal_scale = Vec2::splat(amount as f32);
			m.bump_scale = amount as f32 / 256.0;
		}
		// 3ds Max PBR: normal maps authored with red or green flipped.
		for (k, key) in [b"normalflipred".as_slice(), b"normalflipgreen"]
			.into_iter()
			.enumerate()
		{
			if num(key).is_some_and(|f| f != 0.0) {
				m.normal_scale[k] = -m.normal_scale[k];
			}
		}
		let offset = col(b"uvoffset").or_else(|| find(b"uvoffset").and_then(Prop::vec3));
		let scale = find(b"uvscale").and_then(Prop::vec3);
		if offset.is_some() || scale.is_some() {
			let s = scale.map_or(Vec2::ONE, |s| s.truncate().as_vec2());
			let o = offset.map_or(Vec2::ZERO, |o| o.truncate().as_vec2());
			for slot in Slot::ALL {
				if let Some(map) = m.map_mut(slot) {
					prepend_transform(map, s, o);
				}
			}
		}
	}
	m.alpha_mode = if m.opacity < 1.0 || m.opacity_map.is_some() {
		AlphaMode::Auto
	} else {
		AlphaMode::Opaque
	};
	m
}

/// Makes `map` apply `uv ∘ scale + offset` before its own transform.
fn prepend_transform(map: &mut Map, scale: Vec2, offset: Vec2) {
	let o = offset * map.scale;
	map.offset += Mat2::from_angle(map.rotation) * o;
	map.scale *= scale;
}

/// Whether a texture connected to `Bump` is a tangent-space normal map by
/// its name (3ds Max and many game exports put normal maps there).
fn looks_like_normal_map(scene: &Scene, t: u32) -> bool {
	let Some(object) = scene.object(t) else {
		return false;
	};
	let file = object
		.node
		.child_any(&[b"RelativeFilename", b"FileName", b"Filename"])
		.and_then(|n| n.string(0));
	[Some(object.name), file].into_iter().flatten().any(|name| {
		let name = name.to_ascii_lowercase();
		let bare = name
			.rsplit(|&b| b == b'/' || b == b'\\')
			.next()
			.unwrap_or(&name);
		let has = |needle: &[u8]| bare.windows(needle.len()).any(|w| w == needle);
		has(b"normal") || has(b"nrm") || has(b"_nor") || has(b"_n.") || has(b"_nm.")
	})
}

/// The map texture object `t` (a `Texture`, or a `LayeredTexture`'s first
/// layer) describes.
pub fn texture_map(scene: &Scene, t: u32, uv_names: &[&[u8]], videos: &mut Videos) -> Option<Map> {
	let object = scene.object(t)?;
	if object.kind == b"LayeredTexture" {
		let first = scene.sources(t).iter().find(|l| {
			l.prop.is_none() && scene.object(l.object).is_some_and(|o| o.kind == b"Texture")
		})?;
		return texture_map(scene, first.object, uv_names, videos);
	}
	if object.kind != b"Texture" {
		return None;
	}
	let video = scene
		.sources(t)
		.iter()
		.find(|l| scene.object(l.object).is_some_and(|o| o.kind == b"Video"))
		.map(|l| l.object);
	let video_node = video.and_then(|v| scene.object(v)).map(|o| o.node);
	let relative = [b"RelativeFilename".as_slice()];
	let absolute = [b"FileName".as_slice(), b"Filename"];
	let path = video
		.and_then(|v| scene.prop(v, b"Path"))
		.and_then(Prop::string);
	let written: Vec<String> = [
		string(Some(object.node), &relative),
		string(video_node, &relative),
		string(Some(object.node), &absolute),
		string(video_node, &absolute),
		path,
	]
	.into_iter()
	.flatten()
	.map(|s| String::from_utf8_lossy(s).into_owned())
	.collect();
	let content = video.and_then(|v| {
		videos
			.entry(v)
			.or_insert_with(|| {
				video_node
					.and_then(|n| n.child(b"Content"))
					.and_then(video_bytes)
			})
			.clone()
	});
	let source = if let Some(bytes) = content {
		let name = written.first().cloned();
		MapSource::Encoded {
			name: name.unwrap_or_else(|| String::from_utf8_lossy(object.name).into_owned()),
			bytes,
		}
	} else {
		let mut candidates: Vec<String> = Vec::new();
		for path in written.iter().map(|p| resolve("", p)) {
			if !path.is_empty() && !candidates.contains(&path) {
				candidates.push(path);
			}
		}
		for path in &written {
			let bare = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
			if !bare.is_empty() && !candidates.contains(&bare) {
				candidates.push(bare);
			}
		}
		if candidates.is_empty() {
			return None;
		}
		MapSource::Files(candidates)
	};
	let mut map = Map::new(source);
	let pair = |name: &[u8]| {
		object
			.node
			.child_floats(name)
			.and_then(|v| v.first_chunk().copied())
			.map(DVec2::from)
	};
	let model_scale = pair(b"ModelUVScaling").unwrap_or(DVec2::ONE);
	let model_offset = pair(b"ModelUVTranslation").unwrap_or(DVec2::ZERO);
	let s3 = scene.vec3(t, b"Scaling", DVec3::ONE);
	let t3 = scene.vec3(t, b"Translation", DVec3::ZERO);
	let rotation = scene.vec3(t, b"Rotation", DVec3::ZERO).z.to_radians();
	let pivot = scene.vec3(t, b"TextureRotationPivot", DVec3::ZERO);
	let scale_pivot = scene.vec3(t, b"TextureScalingPivot", DVec3::ZERO);
	let s = s3.truncate() * model_scale;
	// uv' = R(uv∘s + sp − sp∘s − p) + p + t.
	let d = scale_pivot.truncate() - scale_pivot.truncate() * s - pivot.truncate();
	let shift = t3.truncate() + model_offset;
	map.scale = s.as_vec2();
	map.rotation = rotation as f32;
	map.offset = (DMat2::from_angle(rotation) * d + pivot.truncate() + shift).as_vec2();
	let wrap = |name: &[u8]| match scene.prop(t, name).and_then(Prop::int) {
		Some(1) => Wrap::Clamp,
		_ => Wrap::Repeat,
	};
	map.wrap = [wrap(b"WrapModeU"), wrap(b"WrapModeV")];
	let set = scene
		.prop(t, b"UVSet")
		.and_then(Prop::string)
		.unwrap_or_default();
	map.uv_set = match uv_names.iter().position(|n| *n == set) {
		Some(i) if i > 0 && !set.is_empty() && set != b"default" => 1,
		_ => 0,
	};
	Some(map)
}

/// The non-empty string of the first of `names` among `node`'s children.
fn string<'a>(node: Option<Node<'_, 'a>>, names: &[&[u8]]) -> Option<&'a [u8]> {
	node
		.and_then(|n| n.child_any(names))
		.and_then(|n| n.string(0))
		.filter(|s| !s.is_empty())
}

/// The bytes of a `Video`'s `Content`: raw (binary) or base64 strings
/// (ASCII); None when empty.
fn video_bytes(node: Node) -> Option<Arc<[u8]>> {
	let mut bytes = Vec::new();
	let mut text = Vec::new();
	for value in node.values() {
		match value {
			Value::Raw(raw) => bytes.extend_from_slice(raw),
			Value::Str(s) => text.extend_from_slice(s),
			_ => {},
		}
	}
	if bytes.is_empty() && !text.is_empty() {
		bytes = decode_lenient(&text);
	}
	(!bytes.is_empty()).then(|| Arc::from(bytes))
}
