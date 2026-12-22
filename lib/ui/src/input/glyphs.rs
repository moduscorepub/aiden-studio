//! Where a text field's characters sit: its value's visual lines as byte
//! ranges and the x of each character edge on them, read off the field's
//! shaped paragraph. Assistive technologies ([`crate::a11y`]) and the
//! host's text system ([`super::host_text`]) measure the text with it.

use std::ops::Range;

use aiden_textbuf::segment;

use crate::{Document, NodeId, text::Paragraph};

/// The laid-out value of text field `field` (`None` before layout, while
/// empty (the placeholder shows) and while composing).
pub fn paragraph(doc: &Document, field: NodeId) -> Option<&Paragraph> {
	let n = doc.node(field);
	let para = &n.layout.inline.as_ref()?.paragraph;
	let input = n.input.field();
	(!input.value.is_empty() && input.preedit.is_none() && !para.lines.is_empty()).then_some(para)
}

/// The byte ranges of `value`'s visual lines in `para`, line by line: a
/// soft-wrapped line ends where the next starts, a hard break ends its
/// line's range.
pub fn lines<'a>(para: &'a Paragraph, value: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
	let mut start = 0;
	(0..para.lines.len()).map(move |line| {
		let end = para.lines.get(line + 1).map_or(value.len(), |next| {
			// A bidi line's logical start is not at its left end.
			let at = if para.is_bidi() {
				para
					.line_bounds(line + 1)
					.map_or(value.len(), |(first, _)| first.1)
			} else {
				para
					.hit_logical(f32::NEG_INFINITY, next.y + next.height * 0.5)
					.1
			};
			segment::snap(value, at).clamp(start, value.len())
		});
		let range = start..end;
		start = end;
		range
	})
}

/// Glyph geometry of one paragraph line.
#[derive(Default)]
pub struct LineGeom {
	/// Line index these are for.
	pub line: Option<usize>,
	/// `(cluster byte, pen x)` in logical order.
	clusters: Vec<(usize, f32)>,
	/// Left edge of the line's content.
	start:    f32,
	/// Right edge of the line's content.
	pub end:  f32,
	/// Byte where the line ends.
	pub last: usize,
}

impl LineGeom {
	/// Loads line `line` of `para`, which ends at byte `last`.
	pub fn load(&mut self, para: &Paragraph, line: usize, last: usize) {
		self.line = Some(line);
		self.last = last;
		self.clusters.clear();
		if para.writing_mode.is_vertical() {
			let mut end = None;
			for (span, bytes, a, b) in para.stop_ranges(line) {
				if span == 0 {
					self.clusters.push((bytes.start, a));
					if end.is_none_or(|(last, _)| bytes.end > last) {
						end = Some((bytes.end, b));
					}
				}
			}
			self.clusters.sort_unstable_by_key(|&(at, _)| at);
			self.start = self.clusters.first().map_or_default(|&(_, x)| x);
			self.end = end.map_or(self.start, |(_, x)| x);
			return;
		}
		let (mut start, mut end) = (f32::INFINITY, f32::NEG_INFINITY);
		for run in para.lines[line].runs.iter().filter(|r| r.span == 0) {
			start = start.min(run.x);
			end = end.max(run.x + run.width);
			self
				.clusters
				.extend(run.glyphs.iter().map(|g| (g.cluster as usize, g.x)));
		}
		if start > end {
			(start, end) = (0.0, 0.0);
		}
		self
			.clusters
			.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
		self.clusters.dedup_by_key(|c| c.0);
		(self.start, self.end) = (start, end);
	}

	/// Pen x of the character at byte `at` (the line's right edge at its end
	/// or line break).
	pub fn x(&self, value: &str, at: usize) -> f32 {
		if at >= self.last || value[at..].starts_with('\n') {
			return self.end;
		}
		match self.clusters.partition_point(|c| c.0 <= at) {
			0 => self.start,
			i => self.clusters[i - 1].1,
		}
	}
}
