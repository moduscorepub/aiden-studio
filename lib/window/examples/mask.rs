//! Renders an SVG into a template image the system tints (menu bar and tray
//! icons):
//!
//! ```text
//! cargo run -p aiden-window --example mask -- SVG PX OUT
//! ```
//!
//! draws `SVG`, `currentColor` black, stretched over `PX` × `PX` pixels on
//! the GPU through the svg-gfx drawing the screen shows
//! ([`aiden_ui::picture::render`]), and writes `OUT`: an RGBA PNG, black
//! with the drawing's coverage in alpha.

use std::{fs, process::ExitCode};

use aiden_color::Rgb8;
use aiden_image::encode_png;
use aiden_media::Svg;
use aiden_ui::{
	gfx::{Gpu, Renderer},
	picture::{Picture, render},
	text::FontSystem,
};

fn main() -> ExitCode {
	let args: Vec<String> = std::env::args().skip(1).collect();
	let [svg, px, out] = args.as_slice() else {
		eprintln!("usage: mask SVG PX OUT");
		return ExitCode::FAILURE;
	};
	match run(svg, px, out) {
		Ok(()) => ExitCode::SUCCESS,
		Err(err) => {
			eprintln!("mask: {err}");
			ExitCode::FAILURE
		},
	}
}

fn run(svg: &str, px: &str, out: &str) -> Result<(), String> {
	let px: u32 = px.parse().map_err(|err| format!("PX {px}: {err}"))?;
	let bytes = fs::read(svg).map_err(|err| format!("{svg}: {err}"))?;
	let svg = Svg::parse(&bytes, None).map_err(|err| format!("{svg}: {err}"))?;
	let gpu = Gpu::new().map_err(|err| format!("no GPU: {err}"))?;
	let mut renderer = Renderer::new(&gpu);
	let picture = Picture::new(svg, [px, px]);
	let bitmap = render(&gpu, &mut renderer, &mut FontSystem::new(), &picture)
		.ok_or_else(|| format!("cannot draw it at {px} px"))?;
	let mask: Vec<_> = bitmap
		.pixels
		.iter()
		.map(|pixel| Rgb8::BLACK.with_alpha(pixel.0[3]))
		.collect();
	let mut png = Vec::new();
	encode_png(px, px, &mask, &mut png).map_err(|err| err.to_string())?;
	fs::write(out, png).map_err(|err| format!("{out}: {err}"))
}
