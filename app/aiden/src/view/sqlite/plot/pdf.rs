//! Save plot as PDF (DB4S `QCustomPlot::savePdf`): the chart's [`Scene`]
//! as vector graphics on one PDF 1.4 page the chart's size (a px is a
//! point), drawn like [`chart::svg`](super::chart::svg) draws it.
//!
//! The file is written by hand: a catalog, one page, the standard
//! Helvetica in `WinAnsiEncoding` (one of the 14 fonts every reader has,
//! so nothing is embedded), and one uncompressed content stream. Paths
//! come from the scene's path data through the SVG path-data parser
//! (arcs arrive as cubics), so markers, lines and bars are curves and
//! rectangles, not pixels. Text is measured with Helvetica's metrics for
//! its anchors; superscript digits (`1.5×10⁶`) are raised smaller digits,
//! and characters outside `WinAnsiEncoding` read `?`.

use std::fmt::{self, Write as _};

use aiden_math::{Rect, Size, Vec2};
use aiden_path::{PathBuilder, Seg};

use super::chart::{Data, Palette, Scene};

/// The scene's text size (px; the SVG export's `font-size`).
const FONT: f32 = 11.0;
/// Superscripts' size, relative to the text.
const SUP_SIZE: f32 = 0.7;
/// Superscripts' rise, relative to the text size.
const SUP_RISE: f32 = 0.38;

/// Helvetica's advance widths (1/1000 em) of ASCII 32–126, from its AFM.
const HELVETICA: [u16; 95] = [
	278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, // ␠ to /
	556, 556, 556, 556, 556, 556, 556, 556, 556, 556, // 0 to 9
	278, 278, 584, 584, 584, 556, 1015, // : to @
	667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667,
	611, 722, 667, 944, 667, 667, 611, // A to Z
	278, 278, 278, 469, 556, 333, // [ to `
	556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500,
	278, 556, 500, 722, 500, 500, 500, // a to z
	334, 260, 334, 584, // { to ~
];

/// A number as PDF content writes it: at most three decimals, no
/// trailing zeros, `0` for anything not finite.
#[derive(Clone, Copy)]
struct N(f32);

impl fmt::Display for N {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let v = if self.0.is_finite() {
			f64::from(self.0)
		} else {
			0.0
		};
		let milli = (v * 1000.0).round() as i64;
		let (sign, abs) = if milli < 0 {
			("-", -milli)
		} else {
			("", milli)
		};
		let (int, mut frac) = (abs / 1000, abs % 1000);
		if frac == 0 {
			return write!(f, "{sign}{int}");
		}
		let mut digits: usize = 3;
		while frac % 10 == 0 {
			frac /= 10;
			digits -= 1;
		}
		write!(f, "{sign}{int}.{frac:0digits$}")
	}
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa` as RGB in 0–1 (black when unreadable).
fn rgb(color: &str) -> [f32; 3] {
	let hex = color.trim().trim_start_matches('#');
	let at = |i: usize, n: usize| -> Option<u8> { u8::from_str_radix(hex.get(i..i + n)?, 16).ok() };
	let c = match hex.len() {
		3 | 4 => at(0, 1)
			.zip(at(1, 1))
			.zip(at(2, 1))
			.map(|((r, g), b)| [r * 17, g * 17, b * 17]),
		6 | 8 => at(0, 2)
			.zip(at(2, 2))
			.zip(at(4, 2))
			.map(|((r, g), b)| [r, g, b]),
		_ => None,
	};
	c.unwrap_or_default().map(|c| f32::from(c) / 255.0)
}

/// Where text sits on its point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Anchor {
	/// Starts there.
	Start,
	/// Centered on it.
	Middle,
	/// Ends there.
	End,
}

/// A character in `WinAnsiEncoding`: whether it is a superscript (drawn as
/// a raised smaller glyph), its byte and its Helvetica width.
fn glyph(c: char) -> (bool, u8, u16) {
	let ascii = |b: u8| HELVETICA[usize::from(b - 32)];
	match c {
		' '..='~' => (false, c as u8, ascii(c as u8)),
		'⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹' => {
			let d = match c {
				'¹' => 1,
				'²' => 2,
				'³' => 3,
				_ => c as u32 - '⁰' as u32,
			};
			(true, b'0' + d as u8, 556)
		},
		'⁻' => (true, b'-', 333),
		'\u{2212}' => (false, b'-', 333),
		'€' => (false, 0x80, 556),
		'…' => (false, 0x85, 1000),
		'‘' => (false, 0x91, 222),
		'’' => (false, 0x92, 222),
		'“' => (false, 0x93, 333),
		'”' => (false, 0x94, 333),
		'•' => (false, 0x95, 350),
		'–' => (false, 0x96, 556),
		'—' => (false, 0x97, 1000),
		'™' => (false, 0x99, 1000),
		'\u{a0}'..='\u{ff}' => {
			let width = match c {
				'\u{a0}' => 278,
				'×' | '±' | '¬' | '÷' => 584,
				'°' => 400,
				'·' => 278,
				'Ì'..='Ï' | 'ì'..='ï' => 278,
				'Æ' => 1000,
				'æ' => 889,
				_ => 556,
			};
			(false, c as u8, width)
		},
		_ => (false, b'?', 556),
	}
}

/// `text`'s advance at `size` px.
fn text_width(text: &str, size: f32) -> f32 {
	text
		.chars()
		.map(|c| {
			let (sup, _, w) = glyph(c);
			f32::from(w) * if sup { size * SUP_SIZE } else { size }
		})
		.sum::<f32>()
		/ 1000.0
}

/// A page's content stream being drawn, in the scene's px from the top
/// left (the stream starts by flipping PDF's bottom-up space).
struct Content {
	/// The operators.
	s:    String,
	/// Path scratch.
	path: PathBuilder,
}

impl Content {
	/// Sets the fill color.
	fn fill(&mut self, color: &str) {
		let [r, g, b] = rgb(color);
		let _ = writeln!(self.s, "{} {} {} rg", N(r), N(g), N(b));
	}

	/// Sets the stroke color.
	fn stroke(&mut self, color: &str) {
		let [r, g, b] = rgb(color);
		let _ = writeln!(self.s, "{} {} {} RG", N(r), N(g), N(b));
	}

	/// Appends the path in the scratch as path construction operators.
	fn emit(&mut self) {
		let mut cur = Vec2::ZERO;
		let mut start = cur;
		for seg in &self.path.segs {
			match *seg {
				Seg::Move(p) => {
					cur = p;
					start = cur;
					let _ = writeln!(self.s, "{} {} m", N(p.x), N(p.y));
				},
				Seg::Line(p) => {
					cur = p;
					let _ = writeln!(self.s, "{} {} l", N(p.x), N(p.y));
				},
				Seg::Quad(a, p) => {
					// The cubic through the same curve.
					let k = 2.0 / 3.0;
					let c1 = cur + (a - cur) * k;
					let c2 = p + (a - p) * k;
					cur = p;
					let _ = writeln!(
						self.s,
						"{} {} {} {} {} {} c",
						N(c1.x),
						N(c1.y),
						N(c2.x),
						N(c2.y),
						N(p.x),
						N(p.y)
					);
				},
				Seg::Cubic(a, b, p) => {
					cur = p;
					let _ = writeln!(
						self.s,
						"{} {} {} {} {} {} c",
						N(a.x),
						N(a.y),
						N(b.x),
						N(b.y),
						N(p.x),
						N(p.y)
					);
				},
				Seg::Close => {
					cur = start;
					self.s.push_str("h\n");
				},
			}
		}
	}

	/// Appends SVG path data `d`; whether it drew anything.
	fn path(&mut self, d: &str) -> bool {
		self.path.clear();
		self.path.parse(d);
		self.emit();
		!self.path.segs.is_empty()
	}

	/// Appends a rectangle, its corners rounded by `r`.
	fn rect(&mut self, frame: Rect, r: f32) {
		self.path.clear();
		self.path.rect(frame.x, frame.y, frame.w, frame.h, r, r);
		self.emit();
	}

	/// Draws `text` in `color` at (`x`, `y`) turned `rotate` degrees
	/// clockwise about it, placed by `anchor`.
	fn text(&mut self, x: f32, y: f32, rotate: f32, anchor: Anchor, text: &str, color: &str) {
		if text.is_empty() {
			return;
		}
		self.fill(color);
		let width = text_width(text, FONT);
		let shift = match anchor {
			Anchor::Start => 0.0,
			Anchor::Middle => -width / 2.0,
			Anchor::End => -width,
		};
		// Text space is y-up: flip it into the page's y-down space, then turn.
		let (sin, cos) = rotate.to_radians().sin_cos();
		let _ = writeln!(
			self.s,
			"BT\n/F1 {} Tf\n{} {} {} {} {} {} Tm",
			N(FONT),
			N(cos),
			N(sin),
			N(sin),
			N(-cos),
			N(x),
			N(y)
		);
		if shift != 0.0 {
			let _ = writeln!(self.s, "{} 0 Td", N(shift));
		}
		let mut run: Option<bool> = None;
		for c in text.chars() {
			let (sup, byte, _) = glyph(c);
			if run != Some(sup) {
				if run.is_some() {
					self.s.push_str(") Tj\n");
				}
				if sup {
					let _ = writeln!(self.s, "/F1 {} Tf {} Ts", N(FONT * SUP_SIZE), N(FONT * SUP_RISE));
				} else if run.is_some() {
					let _ = writeln!(self.s, "/F1 {} Tf 0 Ts", N(FONT));
				}
				self.s.push('(');
				run = Some(sup);
			}
			match byte {
				b'(' | b')' | b'\\' => {
					self.s.push('\\');
					self.s.push(char::from(byte));
				},
				0x20..=0x7e => self.s.push(char::from(byte)),
				_ => {
					let _ = write!(self.s, "\\{byte:03o}");
				},
			}
		}
		self.s.push_str(") Tj\nET\n");
	}
}

/// A PDF file being written: numbered objects (from 1, in order) and their
/// byte offsets for the cross-reference table.
pub struct Writer {
	/// The file so far.
	buf:     Vec<u8>,
	/// Each object's offset.
	offsets: Vec<usize>,
}

impl Default for Writer {
	fn default() -> Self {
		let mut buf = Vec::with_capacity(16 * 1024);
		// The binary comment marks the file as 8-bit (PDF 32000 §7.5.2).
		buf.extend_from_slice(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n");
		Self { buf, offsets: Vec::new() }
	}
}

impl Writer {
	/// Starts the next object; its number.
	fn open(&mut self) -> usize {
		self.offsets.push(self.buf.len());
		let n = self.offsets.len();
		let _ = writeln!(Bytes(&mut self.buf), "{n} 0 obj");
		n
	}

	/// Appends `body` (a dictionary, array, …) as the next object; its
	/// number.
	pub fn object(&mut self, body: &str) -> usize {
		let n = self.open();
		self.buf.extend_from_slice(body.as_bytes());
		self.buf.extend_from_slice(b"\nendobj\n");
		n
	}

	/// Appends a stream of `data` as the next object; its number.
	pub fn stream(&mut self, data: &[u8]) -> usize {
		let n = self.open();
		let _ = writeln!(Bytes(&mut self.buf), "<< /Length {} >>\nstream", data.len());
		self.buf.extend_from_slice(data);
		self.buf.extend_from_slice(b"\nendstream\nendobj\n");
		n
	}

	/// The file: the objects, their cross-reference table and the trailer
	/// naming object `root` the catalog.
	pub fn finish(mut self, root: usize) -> Vec<u8> {
		let xref = self.buf.len();
		let size = self.offsets.len() + 1;
		let mut out = Bytes(&mut self.buf);
		let _ = writeln!(out, "xref\n0 {size}\n0000000000 65535 f ");
		for offset in &self.offsets {
			// Each entry is exactly 20 bytes.
			let _ = writeln!(out, "{offset:010} 00000 n ");
		}
		let _ =
			writeln!(out, "trailer\n<< /Size {size} /Root {root} 0 R >>\nstartxref\n{xref}\n%%EOF");
		self.buf
	}
}

/// `fmt::Write` into bytes.
struct Bytes<'a>(&'a mut Vec<u8>);

impl fmt::Write for Bytes<'_> {
	fn write_str(&mut self, s: &str) -> fmt::Result {
		self.0.extend_from_slice(s.as_bytes());
		Ok(())
	}
}

/// `scene` as a one-page PDF in `colors` (Save as PDF), with a legend of
/// `data`'s series when asked.
pub fn plot(scene: &Scene, data: &Data, colors: &Palette, legend: bool) -> Vec<u8> {
	let Size { w, h } = scene.size;
	let _span =
		tracing::debug_span!("plot_pdf", width = w, height = h, series = data.series.len()).entered();
	let Rect { x: fx, y: fy, w: fw, h: fh } = scene.frame;
	let mut c = Content { s: String::with_capacity(16 * 1024), path: PathBuilder::default() };
	// PDF space is bottom-up: draw in the scene's px from the top left.
	let _ = writeln!(c.s, "1 0 0 -1 0 {} cm", N(h));
	c.fill(&colors.background);
	let _ = writeln!(c.s, "0 0 {} {} re f", N(w), N(h));
	c.s.push_str("q\n1 w\n");
	c.stroke(&colors.grid);
	if c.path(&scene.grid) {
		c.s.push_str("S\n");
	}
	c.stroke(&colors.axis);
	let _ = writeln!(c.s, "{} {} {} {} re S\nQ", N(fx), N(fy), N(fw), N(fh));
	// The series, clipped to the frame.
	let _ = writeln!(c.s, "q\n{} {} {} {} re W n", N(fx), N(fy), N(fw), N(fh));
	for l in &scene.layers {
		if !l.bars.is_empty() {
			c.s.push_str("q\n/Bars gs\n1 w\n");
			c.fill(&l.color);
			c.stroke(&l.color);
			if c.path(&l.bars) {
				c.s.push_str("B\n");
			}
			c.s.push_str("Q\n");
		}
		if !l.line.is_empty() {
			c.s.push_str("q\n1.5 w\n1 j\n");
			c.stroke(&l.color);
			if c.path(&l.line) {
				c.s.push_str("S\n");
			}
			c.s.push_str("Q\n");
		}
		if !l.points.is_empty() {
			c.s.push_str("q\n1.2 w\n");
			c.stroke(&l.color);
			if l.filled {
				c.fill(&l.color);
			}
			if c.path(&l.points) {
				c.s.push_str(if l.filled { "B\n" } else { "S\n" });
			}
			c.s.push_str("Q\n");
		}
	}
	c.s.push_str("Q\n");
	// Ticks and titles.
	let base = fy + fh;
	for t in &scene.x_ticks {
		if scene.rotate {
			c.text(t.at + 3.0, base + 10.0, -60.0, Anchor::End, &t.text, &colors.dim);
		} else {
			// Date-times break after the date (no other tick has a space).
			let mut lines = t.text.splitn(2, ' ');
			let first = lines.next().unwrap_or_default();
			c.text(t.at, base + 15.0, 0.0, Anchor::Middle, first, &colors.dim);
			if let Some(second) = lines.next() {
				c.text(t.at, base + 28.0, 0.0, Anchor::Middle, second, &colors.dim);
			}
		}
	}
	for t in &scene.y1_ticks {
		c.text(fx - 6.0, t.at + 4.0, 0.0, Anchor::End, &t.text, &colors.dim);
	}
	for t in &scene.y2_ticks {
		c.text(fx + fw + 6.0, t.at + 4.0, 0.0, Anchor::Start, &t.text, &colors.dim);
	}
	c.text(fx + fw / 2.0, h - 6.0, 0.0, Anchor::Middle, &scene.x_label, &colors.text);
	c.text(12.0, fy + fh / 2.0, -90.0, Anchor::Middle, &scene.y1_label, &colors.text);
	if scene.y2.is_some() {
		c.text(w - 10.0, fy + fh / 2.0, 90.0, Anchor::Middle, &scene.y2_label, &colors.text);
	}
	if legend && !data.series.is_empty() {
		let lh = 16.0;
		let lw = 24.0
			+ data
				.series
				.iter()
				.map(|s| text_width(&s.name, FONT))
				.fold(0.0, f32::max);
		let (lx, ly) = (fx + fw - lw - 8.0, fy + 8.0);
		c.s.push_str("q\n/Legend gs\n1 w\n");
		c.fill(&colors.background);
		c.stroke(&colors.grid);
		c.rect(Rect::new(lx, ly, lw, lh * data.series.len() as f32 + 8.0), 6.0);
		c.s.push_str("B\nQ\n");
		for (i, series) in data.series.iter().enumerate() {
			let y = ly + 4.0 + lh * i as f32 + lh / 2.0;
			c.fill(&series.color);
			c.rect(Rect::new(lx + 6.0, y - 1.5, 10.0, 3.0), 1.5);
			c.s.push_str("f\n");
			c.text(lx + 20.0, y + 4.0, 0.0, Anchor::Start, &series.name, &colors.text);
		}
	}
	let mut pdf = Writer::default();
	let catalog = pdf.object("<< /Type /Catalog /Pages 2 0 R >>");
	pdf.object("<< /Type /Pages /Kids [3 0 R] /Count 1 >>");
	pdf.object(&format!(
		"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 4 0 R >> \
		 /ExtGState << /Bars << /Type /ExtGState /ca 0.85 >> /Legend << /Type /ExtGState /ca 0.6 >> \
		 >> >> /Contents 5 0 R >>",
		N(w),
		N(h)
	));
	pdf.object("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>");
	pdf.stream(c.s.as_bytes());
	pdf.finish(catalog)
}

#[cfg(test)]
mod tests {
	use aiden_db::sqlite::project::{LineStyle, PointShape};

	use super::{
		super::chart::{self, ColumnType, Options, Series, YAxis, Zoom},
		*,
	};

	/// Checks the trailer, the cross-reference table and every object's
	/// offset; the objects' bodies by number.
	fn objects(pdf: &[u8]) -> Vec<String> {
		let text = String::from_utf8_lossy(pdf);
		assert!(pdf.starts_with(b"%PDF-1.4\n"));
		assert!(text.ends_with("%%EOF\n"));
		let tail = &text[text.rfind("startxref\n").expect("startxref") + 10..];
		let xref: usize = tail.lines().next().unwrap().parse().expect("xref offset");
		assert!(pdf[xref..].starts_with(b"xref\n0 "), "startxref points at the table");
		let table = &pdf[xref..];
		// "xref\n0 N\n": the subsection head is the second line.
		let head_end = 5 + table[5..].iter().position(|b| *b == b'\n').unwrap() + 1;
		let count: usize = std::str::from_utf8(&table[7..head_end - 1])
			.unwrap()
			.parse()
			.unwrap();
		let entries = &table[head_end..head_end + 20 * count];
		assert_eq!(&entries[..20], b"0000000000 65535 f \n");
		let mut bodies = Vec::new();
		for n in 1..count {
			let e = &entries[20 * n..20 * (n + 1)];
			assert_eq!(&e[10..], b" 00000 n \n", "entry {n} is 20 bytes");
			let offset: usize = std::str::from_utf8(&e[..10]).unwrap().parse().unwrap();
			let head = format!("{n} 0 obj\n");
			assert!(pdf[offset..].starts_with(head.as_bytes()), "object {n} at its offset");
			let rest = &pdf[offset + head.len()..];
			let end = rest
				.array_windows()
				.position(|w| w == b"endobj\n")
				.expect("endobj");
			bodies.push(String::from_utf8_lossy(&rest[..end]).into_owned());
		}
		let trailer =
			std::str::from_utf8(&pdf[xref + head_end + 20 * count..]).expect("ASCII trailer");
		assert!(trailer.starts_with(&format!("trailer\n<< /Size {count} /Root 1 0 R >>")));
		bodies
	}

	#[test]
	fn the_writer_indexes_every_object() {
		let mut pdf = Writer::default();
		let root = pdf.object("<< /Type /Catalog /Pages 2 0 R >>");
		pdf.object("<< /Type /Pages /Kids [] /Count 0 >>");
		let s = pdf.stream(b"0 0 m");
		assert_eq!((root, s), (1, 3));
		let bodies = objects(&pdf.finish(root));
		assert_eq!(bodies.len(), 3);
		assert_eq!(bodies[2], "<< /Length 5 >>\nstream\n0 0 m\nendstream\n");
	}

	#[test]
	fn numbers_are_short_and_finite() {
		let s = |v: f32| N(v).to_string();
		assert_eq!(s(2.0), "2");
		assert_eq!(s(1.5), "1.5");
		assert_eq!(s(-3.25), "-3.25");
		assert_eq!(s(0.1234), "0.123");
		assert_eq!(s(-0.0004), "0");
		assert_eq!(s(f32::NAN), "0");
	}

	#[test]
	fn text_is_win_ansi_with_raised_superscripts() {
		let mut c = Content { s: String::new(), path: PathBuilder::default() };
		c.text(10.0, 20.0, 0.0, Anchor::Start, "1.5×10⁶ (a)\\", "#000000");
		assert!(c.s.contains("1 0 0 -1 10 20 Tm"), "{}", c.s);
		assert!(c.s.contains("(1.5\\32710) Tj"), "× is WinAnsi 0xD7: {}", c.s);
		assert!(c.s.contains("/F1 7.7 Tf 4.18 Ts\n(6) Tj"), "{}", c.s);
		assert!(c.s.contains("/F1 11 Tf 0 Ts\n( \\(a\\)\\\\) Tj"), "{}", c.s);
		// Anchors shift by Helvetica's widths: "10" is 2 × 556/1000 em.
		let mut c = Content { s: String::new(), path: PathBuilder::default() };
		c.text(0.0, 0.0, 0.0, Anchor::End, "10", "#000");
		assert!(c.s.contains("-12.232 0 Td"), "{}", c.s);
	}

	#[test]
	fn plots_become_vector_pages() {
		let data = Data {
			x_name: String::from("x"),
			x_type: ColumnType::Numeric,
			x:      vec![1.0, 2.0, 3.0],
			labels: Vec::new(),
			sorted: true,
			series: vec![Series {
				name:  String::from("y (m)"),
				axis:  YAxis::Y1,
				color: String::from("#3b6cff"),
				line:  LineStyle::Line,
				shape: PointShape::Disc,
				y:     vec![1.0, 4.0, 9.0],
			}],
		};
		let opts = Options { legend: true, ..Options::default() };
		let scene = chart::scene(&data, opts, Zoom::default(), Size::new(320.0, 200.0));
		let colors = Palette {
			background: String::from("#ffffff"),
			text:       String::from("#1d1d1f"),
			dim:        String::from("#6e6e73"),
			grid:       String::from("#ececec"),
			axis:       String::from("#d4d4d6"),
		};
		let bodies = objects(&plot(&scene, &data, &colors, true));
		assert_eq!(bodies.len(), 5);
		assert!(bodies[2].contains("/MediaBox [0 0 320 200]"));
		assert!(bodies[3].contains("/BaseFont /Helvetica"));
		let content = &bodies[4];
		let length: usize = content["<< /Length ".len()..content.find(" >>").unwrap()]
			.parse()
			.unwrap();
		let start = content.find("stream\n").unwrap() + 7;
		assert_eq!(content.len() - start - "\nendstream\n".len(), length, "/Length is the data's");
		assert!(content.contains("1 0 0 -1 0 200 cm"), "top-left space");
		assert!(content.contains(" re W n"), "series clipped to the frame");
		// The line, then the discs filled and stroked (arcs as cubics).
		let line = content.find("1.5 w").unwrap();
		assert!(content[line..].contains(" l\nS\n"));
		assert!(content[line..].contains(" c\n"));
		assert!(content.contains("B\nQ\n"));
		assert!(content.contains("(y \\(m\\)) Tj"), "legend and axis title escaped");
	}
}
