//! Renders every fixture in both themes at 2x on the GPU, as the screen draws
//! it, into `target/diagrams/<name>-<theme>.png` (plus the `.svg` it drew)
//! for visual review.

use std::{
	fs::File,
	io::BufWriter,
	path::{Path, PathBuf},
};

use aiden_diagram::{Fonts, Parsed, Theme, i18n, render};
use aiden_i18n::tr;
use aiden_ui::{
	gfx::{Gpu, Renderer},
	picture::{self, Picture, PremulBitmap},
	text::FontSystem,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let manifest = aiden_checkout::crate_dir!();
	let fonts = Fonts::load(&manifest.join("../text/tests/fixtures"));
	let out_dir = manifest.join("../../target/diagrams");
	std::fs::create_dir_all(&out_dir)?;
	let gpu = Gpu::new()?;
	let mut renderer = Renderer::new(&gpu);
	let mut glyphs = FontSystem::new();

	let mut fixtures: Vec<PathBuf> = std::fs::read_dir(manifest.join("tests/fixtures"))?
		.map(|entry| entry.map(|entry| entry.path()))
		.collect::<Result<_, _>>()?;
	fixtures.retain(|path| path.extension().is_some_and(|ext| ext == "mmd"));
	fixtures.sort();

	let mut failed = 0_usize;
	for path in &fixtures {
		let name = path
			.file_stem()
			.ok_or_else(|| tr!(@i18n, "example.unnamed_fixture"))?
			.to_string_lossy();
		let source = std::fs::read_to_string(path)?;
		for (theme_name, theme) in [("light", Theme::LIGHT), ("dark", Theme::DARK)] {
			let target = out_dir.join(format!("{name}-{theme_name}.png"));
			let rendered = render(&source, &theme, &fonts).and_then(|diagram| {
				let parsed = Parsed::new(&diagram, &fonts)?;
				Ok((diagram, parsed))
			});
			match rendered {
				Ok((diagram, parsed)) => {
					let raster = Picture::at_scale(parsed.svg().clone(), 2.0)
						.and_then(|p| picture::render(&gpu, &mut renderer, &mut glyphs, &p))
						.expect("the GPU draws the diagram");
					std::fs::write(target.with_extension("svg"), &diagram.svg)?;
					let (width, height) = (raster.width, raster.height);
					write_png(&target, raster)?;
					println!(
						"{}",
						tr!(@i18n, "example.rendered",
							path = target.to_string_lossy(),
							width = width,
							height = height
						)
					);
				},
				Err(err) => {
					failed += 1;
					eprintln!(
						"{}",
						tr!(@i18n, "example.render_error",
							name = &name,
							theme = theme_name,
							reason = err.to_string()
						)
					);
				},
			}
		}
	}
	if failed > 0 {
		return Err(tr!(@i18n, "example.failed", count = failed).into());
	}
	Ok(())
}

/// Writes `raster` as an 8-bit RGBA PNG, un-premultiplying alpha.
fn write_png(path: &Path, raster: PremulBitmap) -> std::io::Result<()> {
	let bitmap = raster.unpremultiply();
	let file = BufWriter::new(File::create(path)?);
	aiden_image::encode_png(bitmap.width, bitmap.height, &bitmap.pixels, file)
}
