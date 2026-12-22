//! Parity & performance harness comparing `aiden-pdf` + `aiden-pdf-gfx`
//! against real Mozilla `pdf.js` test PDFs.
//!
//! Run manually with:
//! `PDFJS_CORPUS_DIR=/path/to/pdfs PDFJS_OUT_DIR=/path/to/out cargo test
//! --release -p aiden-pdf-gfx --test pdfjs_parity -- --ignored --nocapture`

use std::{path::PathBuf, sync::Arc, time::Instant};

use aiden_color::Rgba;
use aiden_gfx::{GlyphImage, GlyphKey, GlyphSource, Gpu, Renderer, Scene};
use aiden_image::encode_png;
use aiden_math::Rect;
use aiden_pdf::{DocumentOptions, get_document};
use aiden_pdf_gfx::{PdfDrawing, PdfFonts};

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _key: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

fn known_password(filename: &str) -> Option<&'static str> {
	match filename {
		"issue15893_reduced.pdf" => Some("test"),
		"issue3371.pdf" => Some("ELXRTQWS"),
		"issue6010_1.pdf" => Some("abc"),
		_ => None,
	}
}

#[test]
#[ignore = "requires external pdf.js corpus via PDFJS_CORPUS_DIR"]
fn pdfjs_corpus_parity_and_bench() {
	let corpus = PathBuf::from(
		std::env::var("PDFJS_CORPUS_DIR").expect("set PDFJS_CORPUS_DIR to directory of PDFs"),
	);
	let out_dir =
		PathBuf::from(std::env::var("PDFJS_OUT_DIR").expect("set PDFJS_OUT_DIR to output directory"));
	std::fs::create_dir_all(&out_dir).expect("create out dir");

	let gpu = Gpu::new().expect("create headless GPU");
	let mut renderer = Renderer::new(&gpu);
	let fonts = PdfFonts::system();

	let mut files: Vec<PathBuf> = std::fs::read_dir(&corpus)
		.expect("read corpus dir")
		.filter_map(|e| e.ok().map(|e| e.path()))
		.filter(|p| p.extension().and_then(|s| s.to_str()) == Some("pdf"))
		.collect();
	files.sort();

	println!(
		"{:<34} {:>5} {:>7} {:>7} {:>7} {:>7} {:>7}  status",
		"file", "pages", "open", "lower", "gpu", "text", "ops"
	);
	println!("{}", "-".repeat(100));

	for path in &files {
		let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("?");
		let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("?");
		let bytes: Arc<[u8]> = Arc::from(std::fs::read(path).expect("read pdf"));
		let opts = DocumentOptions { password: known_password(name).map(str::to_owned) };

		let t0 = Instant::now();
		let doc = match get_document(bytes, opts) {
			Ok(d) => d,
			Err(e) => {
				println!(
					"{name:<34} {:>5} {:>7.1} {:>7} {:>7} {:>7} {:>7}  ERR: {e}",
					"-",
					t0.elapsed().as_secs_f64() * 1e3,
					"-",
					"-",
					"-",
					"-"
				);
				continue;
			},
		};
		let open_ms = t0.elapsed().as_secs_f64() * 1e3;
		let num_pages = doc.num_pages();
		if num_pages == 0 {
			println!("{name:<34} {num_pages:>5} {open_ms:>7.1}  EMPTY");
			continue;
		}

		let page = match doc.page(0) {
			Ok(p) => p,
			Err(e) => {
				println!("{name:<34} {num_pages:>5} {open_ms:>7.1}  PAGE0 ERR: {e}");
				continue;
			},
		};

		let t1 = Instant::now();
		let drawing = match PdfDrawing::new(&page, Some(&fonts)) {
			Ok(d) => d,
			Err(e) => {
				println!("{name:<34} {num_pages:>5} {open_ms:>7.1}  LOWER ERR: {e}");
				continue;
			},
		};
		let lower_ms = t1.elapsed().as_secs_f64() * 1e3;

		let ops_count = page.operator_list().map_or(0, |o| o.len());

		let t2 = Instant::now();
		let text = page.text_content().map_or_default(|t| t.full_text());
		let text_ms = t2.elapsed().as_secs_f64() * 1e3;

		let size = drawing.size();
		let w = (size.w.round().max(1.0) as u32).min(2048);
		let h = (size.h.round().max(1.0) as u32).min(2048);
		let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
		let t3 = Instant::now();
		drawing.draw(&mut scene, Rect::new(0.0, 0.0, w as f32, h as f32));
		let bitmap = renderer.render_to_image(&gpu, &scene, &mut NoGlyphs, w, h, 1.0, Rgba::WHITE);
		let gpu_ms = t3.elapsed().as_secs_f64() * 1e3;

		let mut png_bytes = Vec::new();
		encode_png(bitmap.width, bitmap.height, &bitmap.pixels, &mut png_bytes).expect("encode png");
		std::fs::write(out_dir.join(format!("{stem}_ours.png")), &png_bytes).expect("write png");
		std::fs::write(out_dir.join(format!("{stem}_ours.txt")), &text).expect("write txt");
		std::fs::write(
			out_dir.join(format!("{stem}_meta.txt")),
			format!("pages={num_pages}\nsize={w}x{h}\nops={ops_count}\n"),
		)
		.expect("write meta");

		println!(
			"{name:<34} {num_pages:>5} {open_ms:>6.1}ms {lower_ms:>6.1}ms {gpu_ms:>6.1}ms \
			 {text_ms:>6.1}ms {ops_count:>7}  OK ({w}x{h})"
		);
	}
}
