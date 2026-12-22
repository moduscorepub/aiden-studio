//! Opening a PDF file in Aiden mounts the native GPU PDF view (`.ed-pdf`) in
//! `Mode::Pdf` without touching a platform webview (`.ed-ext-page`), renders
//! its page graphics cleanly, and switches to hex and back.

use std::fmt::Write as _;

use aiden_harness::{Session, Viewport};
use aiden_image::{Format, Limits, decode};
use aiden_window::Json;
use aiden::view::Aiden;

/// Runs control line `line`; panics on an error.
fn run(session: &mut Session<Aiden>, line: &str) -> Option<Json> {
	let (result, _) = session.control(line);
	result.unwrap_or_else(|e| panic!("{line}: {e}"))
}

/// Builds a valid 2-page PDF 1.4 with a vivid red rectangle on page 1 and a
/// vivid blue rectangle on page 2.
fn two_page_pdf() -> Vec<u8> {
	let mut pdf = Vec::new();
	pdf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");
	let mut offsets = vec![0usize];

	let mut push_obj = |body: &[u8]| {
		let id = offsets.len();
		offsets.push(pdf.len());
		pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
		pdf.extend_from_slice(body);
		pdf.extend_from_slice(b"\nendobj\n");
	};

	// 1: Catalog
	push_obj(b"<< /Type /Catalog /Pages 2 0 R >>");
	// 2: Pages (2 pages)
	push_obj(b"<< /Type /Pages /Kids [3 0 R 5 0 R] /Count 2 >>");
	// 3: Page 1 (400 × 300 pt)
	push_obj(
		b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << >> /Contents 4 0 R >>",
	);
	// 4: Page 1 content stream (red filled rectangle)
	let s1 = "0.85 0.15 0.15 rg 40 40 320 220 re f\n";
	let mut obj4 = String::new();
	let _ = write!(obj4, "<< /Length {} >>\nstream\n{s1}endstream", s1.len());
	push_obj(obj4.as_bytes());
	// 5: Page 2 (400 × 300 pt)
	push_obj(
		b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Resources << >> /Contents 6 0 R >>",
	);
	// 6: Page 2 content stream (blue filled rectangle)
	let s2 = "0.15 0.35 0.85 rg 40 40 320 220 re f\n";
	let mut obj6 = String::new();
	let _ = write!(obj6, "<< /Length {} >>\nstream\n{s2}endstream", s2.len());
	push_obj(obj6.as_bytes());

	let xref_offset = pdf.len();
	let count = offsets.len();
	pdf.extend_from_slice(format!("xref\n0 {count}\n").as_bytes());
	pdf.extend_from_slice(b"0000000000 65535 f \n");
	for &off in &offsets[1..] {
		pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
	}
	pdf.extend_from_slice(
		format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref_offset}\n%%EOF\n")
			.as_bytes(),
	);
	pdf
}

/// How many elements `selector` matches.
fn count(session: &mut Session<Aiden>, selector: &str) -> usize {
	let dump = run(session, &format!("dump {selector}")).expect("dump");
	dump["elements"].as_array().map_or(0, Vec::len)
}

#[test]
fn pdf_opens_natively_and_renders_pixels_without_webview() {
	let dir = tempfile::tempdir().expect("tempdir");
	let pdf_path = dir.path().join("multi-page.pdf");
	std::fs::write(&pdf_path, two_page_pdf()).expect("write pdf");
	let out_dir = dir.path().join("shots");

	let args = vec![String::from("--dir"), dir.path().to_string_lossy().into_owned()];
	let mut session = Session::<Aiden>::new(args).expect("a GPU and a boot");
	let viewport = Viewport { width: 1100.0, height: 800.0, scale: 1.0 };
	session
		.open("pdf-view", out_dir, viewport, false, "")
		.expect("aiden boots");

	let pdf_str = pdf_path.to_string_lossy();
	let open_cmd = format!("file open {pdf_str:?}");
	for line in ["ready", &open_cmd, "file wait", "wait 200"] {
		run(&mut session, line);
	}

	let state = run(&mut session, "state").expect("state replies");
	let blocks = state["file_blocks"].as_array().expect("file_blocks array");
	assert_eq!(blocks.len(), 1, "one file block open: {blocks:?}");
	assert_eq!(blocks[0]["kind"], "pdf", "kind is pdf: {blocks:?}");
	assert_eq!(blocks[0]["mode"], "pdf", "mode is pdf: {blocks:?}");
	assert_eq!(blocks[0]["load"], "ready", "pdf loaded: {blocks:?}");

	let pdf_dump = run(&mut session, "dump .ed-pdf").expect("dump .ed-pdf");
	let pdf_els = pdf_dump["elements"].as_array().expect("elements");
	assert_eq!(pdf_els.len(), 1, "native .ed-pdf view mounted: {pdf_dump}");
	let rect = pdf_els[0]["rect"].as_array().expect("rect");
	let rx = rect[0].as_f64().expect("x").max(0.0) as u32;
	let ry = rect[1].as_f64().expect("y").max(0.0) as u32;
	let rw = rect[2].as_f64().expect("w") as u32;
	let rh = rect[3].as_f64().expect("h") as u32;
	assert!(rw > 200 && rh > 200, "pdf view has layout size: {rect:?}");
	assert_eq!(count(&mut session, ".ed-ext-page"), 0, "no platform webview mounted for pdf");

	// Render a GPU frame and verify the red rectangle from page 1 is drawn
	// inside `.ed-pdf`.
	let shot = run(&mut session, "shot pdf-native").expect("shot replies");
	let png_path = shot["png"].as_str().expect("png path");
	let png_bytes = std::fs::read(png_path).expect("read shot png");
	let bitmap = decode(Format::Png, &png_bytes, Limits::NONE).expect("decode shot png");

	let x0 = rx.min(bitmap.width);
	let y0 = ry.min(bitmap.height);
	let x1 = (rx + rw).min(bitmap.width);
	let y1 = (ry + rh).min(bitmap.height);
	let mut red_pixels = 0usize;
	let mut light_pixels = 0usize;
	for y in y0..y1 {
		for x in x0..x1 {
			let [r, g, b, _] = bitmap.pixel(x, y).0;
			if r > 180 && g < 80 && b < 80 {
				red_pixels += 1;
			} else if r > 230 && g > 230 && b > 230 {
				light_pixels += 1;
			}
		}
	}
	assert!(
		red_pixels > 500,
		"expected red rectangle from page 1 inside .ed-pdf ({x0}..{x1}, {y0}..{y1}), saw \
		 {red_pixels} red and {light_pixels} light pixels"
	);
	assert!(
		light_pixels > 500,
		"expected white page margin inside .ed-pdf ({x0}..{x1}, {y0}..{y1}), saw {light_pixels} \
		 light pixels"
	);

	// Switching to hex mode and back to native PDF mode works cleanly.
	for line in ["file mode hex", "file wait", "wait 100"] {
		run(&mut session, line);
	}
	let hex_state = run(&mut session, "state").expect("state replies");
	assert_eq!(hex_state["file_blocks"][0]["mode"], "hex");

	for line in ["file mode pdf", "file wait", "wait 100"] {
		run(&mut session, line);
	}
	let back_state = run(&mut session, "state").expect("state replies");
	assert_eq!(back_state["file_blocks"][0]["mode"], "pdf");
	assert_eq!(
		count(&mut session, ".ed-ext-page"),
		0,
		"still no platform webview after mode switch"
	);
}
