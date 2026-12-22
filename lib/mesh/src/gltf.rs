//! glTF 2.0: `.gltf` JSON and the `.glb` binary container, baked into one
//! [`Mesh`] in the default scene's rest pose.
//!
//! Buffers come from the GLB binary chunk, `data:` URIs or files beside the
//! model ([`Files`]; unknown ones are listed in [`Mesh::requires`]). Every
//! accessor layout reads (all component types, normalized integers,
//! strides, matrix column padding, sparse substitution, accessors without a
//! view), and so do `KHR_draco_mesh_compression`, `EXT_meshopt_compression`
//! / `KHR_meshopt_compression` and `KHR_mesh_quantization` data. All seven
//! primitive modes become triangles, segments or points; missing normals
//! shade flat (zero normals). Morph targets apply at their default weights,
//! skins at the stored node pose, and `EXT_mesh_gpu_instancing` instances
//! expand. The first camera in the scene becomes the viewpoint (an
//! orthographic one as a narrow perspective framing its extent at the
//! model's depth). Materials: see [`material`]. Animations and
//! `KHR_lights_punctual` lights do not change the rest pose and are not
//! read; `KHR_node_visibility` hides nodes. Unknown `extensionsRequired`
//! are counted in [`crate::Stats::skipped`] and the rest still loads.
//!
//! A streamed fence (Partial) gives an empty mesh until its JSON parses.

mod data;
mod draco;
mod json;
mod material;
mod meshopt;
mod scene;
#[cfg(test)]
mod tests;

use serde::Deserialize;

use crate::{Error, Files, Input, Mesh};

/// Extensions read or deliberately not needed for a static rendering;
/// other required ones are counted as skipped.
const KNOWN: [&str; 30] = [
	"KHR_draco_mesh_compression",
	"KHR_mesh_quantization",
	"KHR_meshopt_compression",
	"EXT_meshopt_compression",
	"EXT_mesh_gpu_instancing",
	"KHR_texture_transform",
	"KHR_texture_basisu",
	"EXT_texture_webp",
	"EXT_texture_avif",
	"MSFT_texture_dds",
	"KHR_materials_unlit",
	"KHR_materials_emissive_strength",
	"KHR_materials_ior",
	"KHR_materials_specular",
	"KHR_materials_clearcoat",
	"KHR_materials_transmission",
	"KHR_materials_volume",
	"KHR_materials_sheen",
	"KHR_materials_iridescence",
	"KHR_materials_anisotropy",
	"KHR_materials_dispersion",
	"KHR_materials_diffuse_transmission",
	"KHR_materials_variants",
	"KHR_materials_pbrSpecularGlossiness",
	"KHR_lights_punctual",
	"KHR_animation_pointer",
	"KHR_xmp_json_ld",
	"KHR_node_visibility",
	"EXT_lights_image_based",
	"KHR_xmp",
];

/// `glTF` little-endian: the GLB magic.
const MAGIC: &[u8; 4] = b"glTF";
/// The JSON chunk type.
const JSON: u32 = 0x4e4f_534a;
/// The binary chunk type.
const BIN: u32 = 0x004e_4942;

/// Parses glTF `bytes` (JSON or GLB), reading external buffers and
/// images from `files`.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	let (json, bin) = if bytes.starts_with(MAGIC) {
		match glb(bytes) {
			Ok(parts) => parts,
			Err(_) if input == Input::Partial => return Ok(Mesh::default()),
			Err(error) => return Err(error),
		}
	} else {
		(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes), None)
	};
	let root: json::Root = match serde_json::from_slice(json) {
		Ok(root) => root,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(error) => return Err(rejected(json, &error)),
	};
	if let Some(major) = root.asset.version.split('.').next()
		&& !major.is_empty()
		&& major != "2"
	{
		return Err(Error::Unsupported(format!("glTF {}", root.asset.version)));
	}
	let unknown = root
		.extensions_required
		.iter()
		.filter(|name| !KNOWN.contains(&name.as_str()))
		.inspect(|name| tracing::debug!(extension = %name, "glTF requires an unknown extension"))
		.count();
	let size = bytes.len() + files.iter().map(|(_, b)| b.len()).sum::<usize>();
	let data = data::Data::new(&root, bin, files, size);
	let mut mesh = scene::Builder::new(&root, &data).build();
	let (requires, skipped) = data.finish();
	mesh.requires = requires;
	mesh.stats.skipped += skipped + unknown;
	Ok(mesh)
}

/// Why a document did not parse: glTF 1.0 (objects keyed by id), or the
/// JSON error.
fn rejected(json: &[u8], error: &serde_json::Error) -> Error {
	/// Only the version of a document.
	#[derive(Deserialize)]
	struct Probe {
		/// `asset`.
		#[serde(default)]
		asset: json::Asset,
	}
	match serde_json::from_slice::<Probe>(json) {
		Ok(probe) if probe.asset.version.starts_with('1') => {
			Error::Unsupported(format!("glTF {}", probe.asset.version))
		},
		_ => {
			Error::Malformed(aiden_i18n::tr!("error.invalid_gltf_json", error = error.to_string()))
		},
	}
}

/// Splits a GLB container into its JSON chunk and binary chunk (header,
/// chunks padded to 4 bytes, unknown chunks skipped).
fn glb(bytes: &[u8]) -> Result<(&[u8], Option<&[u8]>), Error> {
	let (Some(version), Some(length)) = (word(bytes, 4), word(bytes, 8)) else {
		return Err(Error::Truncated);
	};
	if version != 2 {
		return Err(Error::Unsupported(aiden_i18n::tr!(
			"error.gltf_binary_version",
			version = version.to_string()
		)));
	}
	if length > bytes.len() {
		return Err(Error::Truncated);
	}
	let bytes = &bytes[..length.max(12)];
	let (mut json, mut bin) = (None, None);
	let mut at = 12;
	while let (Some(len), Some(kind)) = (word(bytes, at), word(bytes, at + 4)) {
		let start = at + 8;
		let Some(chunk) = start.checked_add(len).and_then(|end| bytes.get(start..end)) else {
			return Err(Error::Truncated);
		};
		match kind as u32 {
			JSON if json.is_none() => json = Some(chunk),
			BIN if json.is_some() && bin.is_none() => bin = Some(chunk),
			_ => {},
		}
		at = (start + len).next_multiple_of(4);
		if at >= bytes.len() {
			break;
		}
	}
	let json = json.ok_or_else(|| {
		Error::Malformed(aiden_i18n::tr!("error.glb_without_a_json_chunk").into_owned())
	})?;
	// Padding: spaces by the spec, NULs by some writers.
	let end = json
		.iter()
		.rposition(|&b| !matches!(b, 0 | b' ' | b'\t' | b'\r' | b'\n'))
		.map_or_default(|p| p + 1);
	Ok((&json[..end], bin))
}

/// The little-endian `u32` at `at`, if `bytes` holds it.
fn word(bytes: &[u8], at: usize) -> Option<usize> {
	Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?) as usize)
}
