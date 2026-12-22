//! `MAT_ENTRY` material blocks: colors, percentages, shading and texture
//! maps, as 3ds Max's standard material draws them.

use aiden_math::Vec2;

use super::{Chunks, Reader, text};
use crate::mesh::{Blend, Channel, Map, MapSource, Material, Wrap, resolve};

/// Float RGB, gamma corrected.
const COLOR_F: u16 = 0x0010;
/// 24-bit RGB, gamma corrected.
const COLOR_24: u16 = 0x0011;
/// 24-bit RGB, linear.
const LIN_COLOR_24: u16 = 0x0012;
/// Float RGB, linear.
const LIN_COLOR_F: u16 = 0x0013;
/// An i16 percentage, 0..=100.
const INT_PERCENTAGE: u16 = 0x0030;
/// A float percentage.
const FLOAT_PERCENTAGE: u16 = 0x0031;

/// The material's name.
const MAT_NAME: u16 = 0xa000;
/// Diffuse color.
const MAT_DIFFUSE: u16 = 0xa020;
/// Specular color.
const MAT_SPECULAR: u16 = 0xa030;
/// Glossiness percentage.
const MAT_SHININESS: u16 = 0xa040;
/// Specular level (shininess strength) percentage.
const MAT_SHIN2PCT: u16 = 0xa041;
/// Transparency percentage.
const MAT_TRANSPARENCY: u16 = 0xa050;
/// Self-illumination flag (old files: fully self-illuminated).
const MAT_SELF_ILLUM: u16 = 0xa080;
/// Drawn from both sides.
const MAT_TWO_SIDE: u16 = 0xa081;
/// Self-illumination percentage.
const MAT_SELF_ILPCT: u16 = 0xa084;
/// Drawn as a wireframe.
const MAT_WIRE: u16 = 0xa085;
/// Shading mode: 0 wire, 1 flat, 2 Gouraud, 3 Phong, 4 metal.
const MAT_SHADING: u16 = 0xa100;
/// Bump amount (3ds Max), percent.
const MAT_BUMP_PERCENT: u16 = 0xa252;

/// Texture map 1 (diffuse).
const MAT_TEXMAP: u16 = 0xa200;
/// Texture map 2, layered over map 1.
const MAT_TEX2MAP: u16 = 0xa33a;
/// Opacity map.
const MAT_OPACMAP: u16 = 0xa210;
/// Bump map.
const MAT_BUMPMAP: u16 = 0xa230;
/// Specular map.
const MAT_SPECMAP: u16 = 0xa204;
/// Self-illumination map.
const MAT_SELFIMAP: u16 = 0xa33d;

/// A map's file name.
const MAT_MAPNAME: u16 = 0xa300;
/// A map's tiling flags.
const MAT_MAP_TILING: u16 = 0xa351;
/// A map's u scale.
const MAT_MAP_USCALE: u16 = 0xa354;
/// A map's v scale.
const MAT_MAP_VSCALE: u16 = 0xa356;
/// A map's u offset.
const MAT_MAP_UOFFSET: u16 = 0xa358;
/// A map's v offset.
const MAT_MAP_VOFFSET: u16 = 0xa35a;
/// A map's rotation, degrees.
const MAT_MAP_ANG: u16 = 0xa35c;

/// Tiling flag: mirrored tiles.
const TILE_MIRROR: u16 = 0x0002;
/// Tiling flag: one copy, no tiles.
const TILE_NONE: u16 = 0x0010;
/// Tiling flag: the map's value is its alpha channel.
const TILE_ALPHA_SOURCE: u16 = 0x0040;

/// `MAT_SHADING` flat.
const SHADING_FLAT: u16 = 1;
/// `MAT_SHADING` wireframe.
const SHADING_WIRE: u16 = 0;
/// `MAT_SHADING` metal.
const SHADING_METAL: u16 = 4;

/// A material and the 3DS shading the mesh build applies per face.
pub(super) struct Entry {
	/// The surface.
	pub material: Material,
	/// Flat shading: faceted whatever the smoothing groups say.
	pub flat:     bool,
	/// Wireframe: the faces' visible edges are drawn as lines.
	pub wire:     bool,
}

/// A texture map block as read.
struct Texture {
	/// `MAT_MAPNAME` as written.
	name:   String,
	/// How much of it applies, 0..=1.
	amount: f32,
	/// `MAT_MAP_TILING` flags.
	tiling: u16,
	/// u and v scale.
	scale:  Vec2,
	/// u and v offset.
	offset: Vec2,
	/// Rotation, degrees.
	angle:  f32,
}

/// Reads a `MAT_ENTRY`.
pub(super) fn read(body: &[u8]) -> Entry {
	let mut m = Material::defined(String::new());
	m.one_sided = true;
	let mut diffuse = None;
	let mut specular = None;
	let mut gloss = None;
	let mut strength = None;
	let mut self_illum = None;
	let mut self_illum_flag = false;
	let mut shading = 3;
	let mut wire = false;
	let mut bump_percent = None;
	let mut maps: [Option<Texture>; 6] = Default::default();
	for chunk in Chunks::new(body) {
		match chunk.id {
			MAT_NAME => {
				m.name = Reader::new(chunk.body).cstr().map_or_default(text);
			},
			MAT_DIFFUSE => diffuse = color(chunk.body).or(diffuse),
			MAT_SPECULAR => specular = color(chunk.body).or(specular),
			MAT_SHININESS => gloss = percent(chunk.body).or(gloss),
			MAT_SHIN2PCT => strength = percent(chunk.body).or(strength),
			MAT_TRANSPARENCY => {
				if let Some(t) = percent(chunk.body) {
					m.opacity = (1.0 - t).clamp(0.0, 1.0);
				}
			},
			MAT_SELF_ILLUM => self_illum_flag = true,
			MAT_SELF_ILPCT => self_illum = percent(chunk.body).or(self_illum),
			MAT_TWO_SIDE => m.one_sided = false,
			MAT_WIRE => wire = true,
			MAT_SHADING => shading = Reader::new(chunk.body).u16().unwrap_or(shading),
			MAT_BUMP_PERCENT => {
				bump_percent = Reader::new(chunk.body).i16().map(|p| f32::from(p) / 100.0);
			},
			id => {
				let slot =
					[MAT_TEXMAP, MAT_TEX2MAP, MAT_OPACMAP, MAT_BUMPMAP, MAT_SPECMAP, MAT_SELFIMAP]
						.iter()
						.position(|&map| map == id);
				if let Some(slot) = slot {
					maps[slot] = texture(chunk.body);
				}
			},
		}
	}
	let [texmap, tex2map, opacmap, bumpmap, specmap, selfimap] = maps;
	m.diffuse = diffuse;
	// Map 2 alone is the diffuse texture; over map 1 it is a layer the
	// material cannot hold.
	if let Some(t) = texmap.or(tex2map).filter(|t| t.amount > 0.0) {
		let mut map = t.map();
		if t.amount >= 1.0 {
			// At 100% the image replaces the diffuse color (and the color
			// shows when the image does not load).
			map.blend = Blend::Vrml;
		} else {
			// Less mixes the image toward the color: tint it by the color
			// faded toward white.
			m.diffuse = diffuse.map(|d| d.map(|c| c + (1.0 - c) * t.amount));
		}
		m.diffuse_map = Some(map);
	}
	if let Some(t) = opacmap.filter(|t| t.amount > 0.0) {
		m.opacity_map = Some(t.single_channel());
	}
	if let Some(t) = bumpmap.filter(|t| t.amount > 0.0) {
		m.bump_scale = bump_percent.unwrap_or(t.amount) / 256.0;
		m.bump_map = Some(t.single_channel());
	}
	if let Some(t) = specmap.filter(|t| t.amount > 0.0) {
		m.specular_map = Some(t.map());
	}
	let metal = shading == SHADING_METAL;
	let highlight = if metal { diffuse } else { specular };
	m.specular = highlight.map(|c| c.map(|c| c * strength.unwrap_or(1.0)));
	m.shininess = gloss.map(|g| 2f32.powf(10.0 * g.clamp(0.0, 1.0)));
	let self_illum = self_illum.unwrap_or(if self_illum_flag { 1.0 } else { 0.0 });
	if let Some(t) = selfimap.filter(|t| t.amount > 0.0) {
		// The map is the glow, scaled by the self-illumination amount.
		m.emissive_map = Some(t.map());
		m.emissive = (self_illum > 0.0).then(|| [glow(1.0, self_illum); 3]);
	} else if self_illum > 0.0 {
		// The surface glows in its own (diffuse, or textured) color.
		if let Some(map) = &m.diffuse_map {
			m.emissive_map = Some(Map { blend: Blend::Modulate, ..map.clone() });
			m.emissive = Some([glow(1.0, self_illum); 3]);
		} else if let Some(d) = diffuse {
			m.emissive = Some(d.map(|c| glow(c, self_illum)));
		}
	}
	Entry {
		material: m,
		flat:     shading == SHADING_FLAT,
		wire:     wire || shading == SHADING_WIRE,
	}
}

/// The sRGB value of `amount` of sRGB `c`'s light.
fn glow(c: f32, amount: f32) -> f32 {
	let linear = if c <= 0.040_45 {
		c / 12.92
	} else {
		((c + 0.055) / 1.055).powf(2.4)
	};
	let l = linear * amount;
	if l <= 0.003_130_8 {
		l * 12.92
	} else {
		1.055 * l.powf(1.0 / 2.4) - 0.055
	}
}

/// A color chunk's color, 0..=1: of its sub-chunks the gamma-corrected
/// (displayed) values win over the linear ones, floats over bytes.
fn color(body: &[u8]) -> Option<[f32; 3]> {
	let mut best: Option<(u8, [f32; 3])> = None;
	for chunk in Chunks::new(body) {
		let mut r = Reader::new(chunk.body);
		let (rank, value) = match chunk.id {
			COLOR_F => (0, floats(&mut r)),
			COLOR_24 => (1, bytes(&mut r)),
			LIN_COLOR_F => (2, floats(&mut r)),
			LIN_COLOR_24 => (3, bytes(&mut r)),
			_ => continue,
		};
		if let Some(value) = value
			&& best.is_none_or(|(have, _)| rank < have)
		{
			best = Some((rank, value));
		}
	}
	best.map(|(_, value)| value)
}

/// Three floats, clamped to 0..=1 (NaN: 0).
fn floats(r: &mut Reader) -> Option<[f32; 3]> {
	let c = [r.f32()?, r.f32()?, r.f32()?];
	Some(c.map(|c| if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) }))
}

/// Three bytes as 0..=1.
fn bytes(r: &mut Reader) -> Option<[f32; 3]> {
	Some(r.array::<3>()?.map(|b| f32::from(b) / 255.0))
}

/// A percentage chunk's value as a fraction: `INT_PERCENTAGE` counts
/// percent; `FLOAT_PERCENTAGE` is written as a fraction by most tools,
/// values above 1 as percent.
fn percent(body: &[u8]) -> Option<f32> {
	Chunks::new(body).find_map(|chunk| {
		let mut r = Reader::new(chunk.body);
		match chunk.id {
			INT_PERCENTAGE => r.i16().map(|p| f32::from(p) / 100.0),
			FLOAT_PERCENTAGE => r
				.f32()
				.filter(|p| p.is_finite())
				.map(|p| if p > 1.0 { p / 100.0 } else { p }),
			_ => None,
		}
	})
}

/// Reads a texture map block; None without a file name.
fn texture(body: &[u8]) -> Option<Texture> {
	let mut t = Texture {
		name:   String::new(),
		amount: 1.0,
		tiling: 0,
		scale:  Vec2::ONE,
		offset: Vec2::ZERO,
		angle:  0.0,
	};
	for chunk in Chunks::new(body) {
		let mut r = Reader::new(chunk.body);
		let finite = |v: Option<f32>| v.filter(|v| v.is_finite());
		match chunk.id {
			INT_PERCENTAGE => {
				t.amount = r
					.i16()
					.map_or(t.amount, |p| (f32::from(p) / 100.0).clamp(0.0, 1.0));
			},
			FLOAT_PERCENTAGE => {
				if let Some(p) = finite(r.f32()) {
					t.amount = (if p > 1.0 { p / 100.0 } else { p }).clamp(0.0, 1.0);
				}
			},
			MAT_MAPNAME => t.name = r.cstr().map_or_default(text),
			MAT_MAP_TILING => t.tiling = r.u16().unwrap_or(0),
			MAT_MAP_USCALE => t.scale[0] = finite(r.f32()).unwrap_or(1.0),
			MAT_MAP_VSCALE => t.scale[1] = finite(r.f32()).unwrap_or(1.0),
			MAT_MAP_UOFFSET => t.offset[0] = finite(r.f32()).unwrap_or(0.0),
			MAT_MAP_VOFFSET => t.offset[1] = finite(r.f32()).unwrap_or(0.0),
			MAT_MAP_ANG => t.angle = finite(r.f32()).unwrap_or(0.0),
			_ => {},
		}
	}
	let name = t.name.trim();
	if name.is_empty() {
		return None;
	}
	t.name = name.to_owned();
	Some(t)
}

impl Texture {
	/// The map: its file candidates, tiling as wrap, `uv' = R(angle) ·
	/// (uv ∘ scale) + offset` (a zero scale counts as 1).
	fn map(&self) -> Map {
		let wrap = if self.tiling & TILE_NONE != 0 {
			Wrap::Once
		} else if self.tiling & TILE_MIRROR != 0 {
			Wrap::Mirror
		} else {
			Wrap::Repeat
		};
		Map {
			scale: self.scale.map(|s| if s == 0.0 { 1.0 } else { s }),
			rotation: self.angle.to_radians(),
			offset: self.offset,
			wrap: [wrap; 2],
			..Map::new(MapSource::Files(candidates(&self.name)))
		}
	}

	/// The map of a single-value slot (opacity, bump): the image's
	/// luminance, or its alpha when the tiling flags say so.
	fn single_channel(&self) -> Map {
		let channel = if self.tiling & TILE_ALPHA_SOURCE != 0 {
			Channel::A
		} else {
			Channel::Luminance
		};
		Map { channel: Some(channel), ..self.map() }
	}
}

/// Where a map's image may be, in order: the name as written, its bare file
/// name (3DS often stores the authoring machine's full path), both in
/// lowercase and uppercase (DOS 8.3 names often differ in case from the
/// file), then in a `textures` folder beside the model.
fn candidates(name: &str) -> Vec<String> {
	let written = resolve("", name);
	let file = written.rsplit('/').next().unwrap_or(&written).to_owned();
	let all = [
		written.to_ascii_lowercase(),
		written.to_ascii_uppercase(),
		file.to_ascii_lowercase(),
		file.to_ascii_uppercase(),
		format!("textures/{file}"),
		format!("textures/{}", file.to_ascii_lowercase()),
	];
	let mut out = Vec::with_capacity(all.len() + 2);
	for candidate in [written, file].into_iter().chain(all) {
		if !out.contains(&candidate) {
			out.push(candidate);
		}
	}
	out
}
