//! Paragraphs laid out around floats ([`layout_around`]): lines shortened
//! beside them, moved below them, and floats among the content placed as
//! line breaking reaches them.

use std::path::Path;

use aiden_text::{
	Exclusions, Family, FontSystem, InlineItem, LineHeight, Paragraph, ParagraphStyle, TextStyle,
	layout_around, shape,
};

const FONTS: &str = "tests/fixtures";

fn fonts() -> FontSystem {
	let mut fonts = FontSystem::new();
	fonts
		.add_face(
			"Ioskeley Mono Term",
			&Path::new(FONTS).join("IoskeleyMonoTerm-Regular.ttf"),
			(400.0, 400.0),
			false,
		)
		.unwrap();
	fonts
}

fn mono() -> TextStyle {
	TextStyle {
		families: vec![Family::Named("Ioskeley Mono Term".into()), Family::Monospace],
		size: 10.0,
		weight: 400.0,
		line_height: LineHeight::Number(2.0),
		..TextStyle::default()
	}
}

fn text(text: &str, span: u32) -> InlineItem {
	InlineItem::Text { text: text.into(), style: mono(), span }
}

/// A float's margin box: a left one (else right), its rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
	left: bool,
	rect: aiden_math::Rect,
}

/// Floats in a paragraph `width` wide: those placed before it, and the
/// sizes `(left, width, height)` of those among its content, by span.
struct Floats {
	width:  f32,
	rects:  Vec<Rect>,
	sizes:  Vec<(u32, bool, f32, f32)>,
	placed: Vec<(u32, f32, f32)>,
}

impl Floats {
	const fn new(width: f32) -> Self {
		Self { width, rects: Vec::new(), sizes: Vec::new(), placed: Vec::new() }
	}

	fn beside(&self, y: f32, height: f32) -> impl Iterator<Item = &Rect> {
		self
			.rects
			.iter()
			.filter(move |r| r.rect.bottom() > y && r.rect.y < y + height.max(1.0 / 64.0))
	}
}

impl Exclusions for Floats {
	fn band(&mut self, y: f32, height: f32) -> (f32, f32) {
		let (mut left, mut right) = (0.0f32, self.width);
		for r in self.beside(y, height) {
			if r.left {
				left = left.max(r.rect.right());
			} else {
				right = right.min(r.rect.x);
			}
		}
		(left, (right - left).max(0.0))
	}

	fn below(&mut self, y: f32, height: f32) -> Option<f32> {
		self
			.beside(y, height)
			.map(|r| r.rect.bottom())
			.reduce(f32::min)
	}

	fn place(&mut self, span: u32, y: f32, room: Option<f32>) -> bool {
		let &(_, left, width, height) = self.sizes.iter().find(|s| s.0 == span).unwrap();
		if room.is_some_and(|room| width > room) {
			return false;
		}
		let (free_left, free_width) = self.band(y, height);
		let x0 = if left {
			free_left
		} else {
			free_left + free_width - width
		};
		self
			.rects
			.push(Rect { left, rect: aiden_math::Rect::new(x0, y, width, height) });
		self.placed.push((span, x0, y));
		true
	}
}

fn lay(items: &[InlineItem], floats: &mut Floats) -> Paragraph {
	let mut fonts = fonts();
	let para = ParagraphStyle::default();
	let shaped = shape(&mut fonts, items, &para);
	layout_around(&mut fonts, &shaped, items, floats.width, &para, floats)
}

/// The left edge of each line's first glyph run.
fn starts(paragraph: &Paragraph) -> Vec<f32> {
	paragraph.lines.iter().map(|line| line.runs[0].x).collect()
}

#[test]
fn lines_beside_floats_are_shortened_on_the_side_of_each() {
	let mut floats = Floats::new(300.0);
	floats
		.rects
		.push(Rect { left: true, rect: aiden_math::Rect::new(0.0, 0.0, 60.0, 30.0) });
	floats
		.rects
		.push(Rect { left: false, rect: aiden_math::Rect::new(250.0, 0.0, 50.0, 50.0) });
	let words = "word ".repeat(80);
	let paragraph = lay(&[text(&words, 0)], &mut floats);
	let line = paragraph.lines[0].height;
	assert_eq!(line, 20.0, "line-height 2 of 10px");
	for (number, l) in paragraph.lines.iter().enumerate() {
		// A line box is beside a float its band `[y, y + 20)` meets.
		let left = if l.y < 30.0 { 60.0 } else { 0.0 };
		let right = if l.y < 50.0 { 250.0 } else { 300.0 };
		let x = l.runs[0].x;
		assert_eq!(x, left, "line {number} starts beside the left float");
		assert!(x + l.width <= right + 0.01, "line {number} ends before the right float");
		let last = number + 1 == paragraph.lines.len();
		assert!(last || x + l.width > right - 30.0, "line {number} fills its band");
	}
	assert_eq!(starts(&paragraph)[..3], [60.0, 60.0, 0.0]);
	let last = paragraph.lines.last().unwrap();
	assert!(last.y >= 60.0 && last.runs[0].x == 0.0, "below the floats lines are whole");
}

#[test]
fn a_float_among_the_text_goes_on_its_line_when_it_fits_there() {
	let mut floats = Floats::new(300.0);
	floats.sizes.push((1, false, 50.0, 40.0));
	let items = [text("one ", 0), InlineItem::Float { width: 50.0, span: 1 }, text("two three", 2)];
	let paragraph = lay(&items, &mut floats);
	assert_eq!(floats.placed, [(1, 250.0, 0.0)], "at the right of the first line");
	assert_eq!(paragraph.lines.len(), 1, "the text stays on one line beside it");
	let line = &paragraph.lines[0];
	assert!(line.runs[0].x == 0.0 && line.width <= 250.0);
	assert!(paragraph.max_content >= line.width + 50.0, "its width counts in max-content");
	assert!(paragraph.min_content >= 50.0, "and in min-content");
}

#[test]
fn a_float_too_wide_for_what_its_line_has_left_goes_below_the_line() {
	let mut floats = Floats::new(200.0);
	floats.sizes.push((1, true, 180.0, 30.0));
	let items = [text("aaaa ", 0), InlineItem::Float { width: 180.0, span: 1 }, text("bbbb", 2)];
	let paragraph = lay(&items, &mut floats);
	let first = &paragraph.lines[0];
	assert_eq!(floats.placed, [(1, 0.0, first.height)], "below the line it was met on");
	assert_eq!(first.runs[0].x, 0.0, "the line it waited for is whole");
	if let Some(second) = paragraph.lines.get(1) {
		assert_eq!(second.runs[0].x, 180.0, "later lines go beside it");
	}
}

#[test]
fn a_line_no_word_fits_beside_the_floats_moves_below_them() {
	let mut floats = Floats::new(300.0);
	floats
		.rects
		.push(Rect { left: true, rect: aiden_math::Rect::new(0.0, 0.0, 295.0, 25.0) });
	let paragraph = lay(&[text("unbreakable", 0)], &mut floats);
	assert_eq!(paragraph.lines.len(), 1);
	assert_eq!(paragraph.lines[0].y, 25.0);
	assert_eq!(paragraph.lines[0].runs[0].x, 0.0);
	assert_eq!(paragraph.height, 45.0, "the paragraph ends at its last line");
}

#[test]
fn floats_and_spaces_alone_make_no_line_box() {
	let mut floats = Floats::new(300.0);
	floats.sizes.push((1, true, 40.0, 40.0));
	let items = [text(" ", 0), InlineItem::Float { width: 40.0, span: 1 }, text(" ", 2)];
	let paragraph = lay(&items, &mut floats);
	assert!(paragraph.lines.is_empty());
	assert_eq!(paragraph.height, 0.0);
	assert_eq!(floats.placed, [(1, 0.0, 0.0)]);
}
