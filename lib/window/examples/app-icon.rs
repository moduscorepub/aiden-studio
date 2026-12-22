//! Renders an app's icon art into every file its platforms ask for:
//!
//! ```text
//! cargo run -p aiden-window --example app-icon -- DIR STEM
//! ```
//!
//! reads, from `DIR`, the master art `STEM.svg` (macOS grid: the body inset in
//! a transparent margin), `STEM-small.svg` (optional: the same icon simplified
//! for ≤ 32 px), `STEM-full.svg` (full bleed and opaque: iOS and maskable web
//! icons) and `web/favicon.svg`, and writes
//!
//! - `png/STEM-{16…1024}.png` (Linux hicolor, window icons),
//! - `STEM.icns` (macOS; PNG payloads but the 16 and 32 px `ARGB` ones) and
//!   `STEM.ico` (Windows; PNG payloads),
//! - `web/favicon-32.png`, `web/apple-touch-icon.png`, `web/icon-{192,512}.png`
//!   and `web/icon-maskable-512.png`,
//! - `ios/AppIcon-1024.png` (RGB, no alpha channel).
//!
//! The art is drawn on the GPU through the svg-gfx drawing the screen shows
//! ([`aiden_ui::picture::render`]); on one device every output is a pure
//! function of the art, so rerunning it rewrites the same bytes.

use std::{
	borrow::Cow,
	collections::{BTreeMap, btree_map::Entry},
	fs,
	path::Path,
	process::ExitCode,
};

use aiden_color::Rgba8;
use aiden_image::encode_png;
use aiden_media::Svg;
use aiden_ui::{
	gfx::{Gpu, Renderer},
	picture::{Picture, render},
	text::FontSystem,
};

/// The PNG sizes written to `png/`.
const PNG_SIZES: [u32; 8] = [16, 32, 48, 64, 128, 256, 512, 1024];

/// The largest size rendered from the simplified small art.
const SMALL_MAX: u32 = 32;

/// How an `.icns` entry stores its image.
#[derive(Clone, Copy, PartialEq)]
enum Payload {
	/// A PNG file.
	Png,
	/// [`argb`]: the only encoding macOS reads from `ic04` and `ic05`; a PNG
	/// there decodes as noise.
	Argb,
}

/// The `.icns` entries, as `iconutil` writes them: `OSType`, pixel size
/// (Retina entries carry the doubled size) and payload.
const ICNS: [(&[u8; 4], u32, Payload); 10] = [
	(b"ic04", 16, Payload::Argb),
	(b"ic05", 32, Payload::Argb),
	(b"ic07", 128, Payload::Png),
	(b"ic08", 256, Payload::Png),
	(b"ic09", 512, Payload::Png),
	(b"ic10", 1024, Payload::Png),
	(b"ic11", 32, Payload::Png),
	(b"ic12", 64, Payload::Png),
	(b"ic13", 256, Payload::Png),
	(b"ic14", 512, Payload::Png),
];

/// The `.ico` image sizes.
const ICO: [u32; 6] = [16, 24, 32, 48, 64, 256];

fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let [dir, stem] = args.as_slice() else {
		eprintln!("usage: app-icon DIR STEM");
		return ExitCode::FAILURE;
	};
	match run(Path::new(dir), stem) {
		Ok(()) => ExitCode::SUCCESS,
		Err(err) => {
			eprintln!("app-icon: {err}");
			ExitCode::FAILURE
		},
	}
}

/// The icon's art, parsed once.
struct Art {
	/// The master (macOS grid).
	main:    Svg,
	/// The simplified variant for small sizes, if any.
	small:   Option<Svg>,
	/// The full-bleed opaque variant.
	full:    Svg,
	/// The browser tab icon.
	favicon: Svg,
}

impl Art {
	/// The art for an icon `px` wide on the macOS grid.
	const fn grid(&self, px: u32) -> &Svg {
		match &self.small {
			Some(small) if px <= SMALL_MAX => small,
			_ => &self.main,
		}
	}
}

fn run(dir: &Path, stem: &str) -> Result<(), String> {
	let art = Art {
		main:    parse(&dir.join(format!("{stem}.svg")))?,
		small:   {
			let path = dir.join(format!("{stem}-small.svg"));
			if path.exists() {
				Some(parse(&path)?)
			} else {
				None
			}
		},
		full:    parse(&dir.join(format!("{stem}-full.svg")))?,
		favicon: parse(&dir.join("web/favicon.svg"))?,
	};
	let mut painter = Painter::new()?;

	// Each grid size renders once and is shared by the PNGs, icns and ico.
	let mut grid = BTreeMap::new();
	let icns_png = ICNS
		.into_iter()
		.filter(|&(_, _, payload)| payload == Payload::Png)
		.map(|(_, px, _)| px);
	for px in PNG_SIZES.into_iter().chain(ICO).chain(icns_png) {
		if let Entry::Vacant(slot) = grid.entry(px) {
			slot.insert(png(&painter.render(art.grid(px), px)?, px)?);
		}
	}

	for px in PNG_SIZES {
		write(&dir.join(format!("png/{stem}-{px}.png")), &grid[&px])?;
	}
	let mut entries = Vec::with_capacity(ICNS.len());
	for (ty, px, payload) in ICNS {
		let data = match payload {
			Payload::Png => Cow::Borrowed(grid[&px].as_slice()),
			Payload::Argb => Cow::Owned(argb(&painter.render(art.grid(px), px)?)),
		};
		entries.push((ty, data));
	}
	write(&dir.join(format!("{stem}.icns")), &icns(&entries))?;
	write(&dir.join(format!("{stem}.ico")), &ico(&ICO.map(|px| (px, grid[&px].as_slice())))?)?;

	let web = dir.join("web");
	write(&web.join("favicon-32.png"), &png(&painter.render(&art.favicon, 32)?, 32)?)?;
	write(&web.join("apple-touch-icon.png"), &png(&painter.render(&art.full, 180)?, 180)?)?;
	write(&web.join("icon-192.png"), &grid_or_render(&grid, &mut painter, &art.main, 192)?)?;
	write(&web.join("icon-512.png"), &grid[&512])?;
	write(&web.join("icon-maskable-512.png"), &png(&painter.render(&art.full, 512)?, 512)?)?;

	write(&dir.join("ios/AppIcon-1024.png"), &png_opaque(&painter.render(&art.full, 1024)?, 1024)?)?;
	Ok(())
}

fn parse(path: &Path) -> Result<Svg, String> {
	let bytes = fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
	Svg::parse(&bytes, None).map_err(|err| format!("{}: {err}", path.display()))
}

/// A size already rendered on the grid, else a fresh render of `svg`.
fn grid_or_render(
	grid: &BTreeMap<u32, Vec<u8>>,
	painter: &mut Painter,
	svg: &Svg,
	px: u32,
) -> Result<Vec<u8>, String> {
	match grid.get(&px) {
		Some(bytes) => Ok(bytes.clone()),
		None => png(&painter.render(svg, px)?, px),
	}
}

/// The GPU device the art is drawn on, with its renderer and fonts.
struct Painter {
	/// The device.
	gpu:      Gpu,
	/// Draws the art's scenes.
	renderer: Renderer,
	/// The glyphs of any text in the art.
	fonts:    FontSystem,
}

impl Painter {
	/// Opens the default device.
	fn new() -> Result<Self, String> {
		let gpu = Gpu::new().map_err(|err| format!("no GPU: {err}"))?;
		let renderer = Renderer::new(&gpu);
		Ok(Self { gpu, renderer, fonts: FontSystem::new() })
	}

	/// `svg` (square) rendered `px` × `px`, straight alpha.
	fn render(&mut self, svg: &Svg, px: u32) -> Result<Vec<Rgba8>, String> {
		let aiden_math::Size { w, h } = svg.size();
		if w != h {
			return Err(format!("art must be square, not {w}×{h}"));
		}
		let picture = Picture::new(svg.clone(), [px, px]);
		render(&self.gpu, &mut self.renderer, &mut self.fonts, &picture)
			.map(|bitmap| bitmap.unpremultiply().pixels)
			.ok_or_else(|| format!("cannot draw the art at {px} px"))
	}
}

/// `pixels` as an RGBA PNG.
fn png(pixels: &[Rgba8], px: u32) -> Result<Vec<u8>, String> {
	let mut out = Vec::new();
	encode_png(px, px, pixels, &mut out).map_err(|err| err.to_string())?;
	Ok(out)
}

/// `pixels` as an RGB PNG (iOS rejects app icons with an alpha channel);
/// fails unless every pixel is opaque.
fn png_opaque(pixels: &[Rgba8], px: u32) -> Result<Vec<u8>, String> {
	if pixels.iter().any(|p| p.0[3] != 255) {
		return Err("full-bleed art must be opaque".into());
	}
	let rgb: Vec<u8> = pixels
		.iter()
		.flat_map(|p| [p.0[0], p.0[1], p.0[2]])
		.collect();
	let mut out = Vec::new();
	let mut encoder = png::Encoder::new(&mut out, px, px);
	encoder.set_color(png::ColorType::Rgb);
	encoder.set_depth(png::BitDepth::Eight);
	encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
	let mut writer = encoder.write_header().map_err(|err| err.to_string())?;
	writer
		.write_image_data(&rgb)
		.map_err(|err| err.to_string())?;
	writer.finish().map_err(|err| err.to_string())?;
	Ok(out)
}

/// An Apple icon family: the big-endian `icns` header, then one
/// `OSType` + length + payload entry per image.
fn icns(entries: &[(&[u8; 4], Cow<[u8]>)]) -> Vec<u8> {
	let len = 8
		+ entries
			.iter()
			.map(|(_, data)| 8 + data.len())
			.sum::<usize>();
	let mut out = Vec::with_capacity(len);
	out.extend_from_slice(b"icns");
	out.extend_from_slice(&(len as u32).to_be_bytes());
	for (ty, data) in entries {
		out.extend_from_slice(*ty);
		out.extend_from_slice(&((8 + data.len()) as u32).to_be_bytes());
		out.extend_from_slice(data);
	}
	out
}

/// An `ic04`/`ic05` image: `ARGB`, then the alpha, red, green and blue
/// planes (straight alpha), each in [`rle`].
fn argb(pixels: &[Rgba8]) -> Vec<u8> {
	let mut out = b"ARGB".to_vec();
	let mut plane = Vec::with_capacity(pixels.len());
	for channel in [3, 0, 1, 2] {
		plane.clear();
		plane.extend(pixels.iter().map(|p| p.0[channel]));
		rle(&plane, &mut out);
	}
	out
}

/// Appends `bytes` in the icns run-length encoding: a control byte below
/// 0x80 copies the next `control + 1` bytes (1 to 128), one at or above it
/// repeats the next byte `control - 125` times (3 to 130).
fn rle(bytes: &[u8], out: &mut Vec<u8>) {
	let mut at = 0;
	while let Some(&byte) = bytes.get(at) {
		let run = bytes[at..]
			.iter()
			.take(130)
			.take_while(|&&b| b == byte)
			.count();
		if run >= 3 {
			out.extend_from_slice(&[(run + 125) as u8, byte]);
			at += run;
			continue;
		}
		// A literal stops at 128 bytes or where a run of three begins.
		let start = at;
		at += 1;
		while at < bytes.len() && at - start < 128 && !bytes[at..].starts_with(&[bytes[at]; 3]) {
			at += 1;
		}
		out.push((at - start - 1) as u8);
		out.extend_from_slice(&bytes[start..at]);
	}
}

/// A Windows icon: the little-endian `ICONDIR`, one 16-byte
/// `ICONDIRENTRY` per image (a 256 px side is written as 0), then the PNGs.
fn ico(entries: &[(u32, &[u8])]) -> Result<Vec<u8>, String> {
	let count = u16::try_from(entries.len()).map_err(|_| "too many icon images")?;
	let mut out = Vec::new();
	out.extend_from_slice(&0u16.to_le_bytes());
	out.extend_from_slice(&1u16.to_le_bytes());
	out.extend_from_slice(&count.to_le_bytes());
	let mut offset = 6 + 16 * entries.len();
	for &(px, png) in entries {
		let side = match px {
			256 => 0,
			1..=255 => px as u8,
			_ => return Err(format!("an .ico image cannot be {px} px")),
		};
		out.extend_from_slice(&[side, side, 0, 0]);
		out.extend_from_slice(&1u16.to_le_bytes());
		out.extend_from_slice(&32u16.to_le_bytes());
		out.extend_from_slice(&(png.len() as u32).to_le_bytes());
		out.extend_from_slice(&(offset as u32).to_le_bytes());
		offset += png.len();
	}
	for &(_, png) in entries {
		out.extend_from_slice(png);
	}
	Ok(out)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
	if let Some(parent) = path.parent() {
		fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
	}
	fs::write(path, bytes).map_err(|err| format!("{}: {err}", path.display()))
}
