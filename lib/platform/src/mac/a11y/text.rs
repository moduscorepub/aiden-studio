use std::ptr::NonNull;

use accesskit::{Node, NodeId, Point, Rect, Role, TextPosition, TextSelection};
use objc2::rc::Retained;
use objc2_foundation::{NSRange, NSString};

use super::tree::Tree;

pub(super) const MISSING: NSRange = NSRange::new(isize::MAX as usize, 0);

/// A read-only cursor over the field's direct run children; indices and line
/// numbers are relative to the exposed text window, not the editor buffer.
pub(super) struct Text<'a> {
	pub tree: &'a Tree,
	pub node: &'a Node,
}
struct Run<'a> {
	id:    NodeId,
	node:  &'a Node,
	start: usize,
	end:   usize,
	line:  usize,
}
fn units(s: &str) -> usize {
	if s.is_ascii() {
		s.len()
	} else {
		s.encode_utf16().count()
	}
}
impl Run<'_> {
	/// Each AccessKit character is a grapheme, sometimes multiple scalars.
	fn chars(&self) -> impl Iterator<Item = (usize, NSRange)> + '_ {
		let value = self.node.value().unwrap_or_default();
		self.node.character_lengths().iter().enumerate().scan(
			(0, self.start),
			move |(byte, offset), (i, &len)| {
				let end = *byte + usize::from(len);
				let size = units(value.get(*byte..end)?);
				let range = NSRange::new(*offset, size);
				*byte = end;
				*offset += size;
				Some((i, range))
			},
		)
	}

	fn box_at(&self, index: usize) -> Option<Rect> {
		let bounds = self.node.bounds()?;
		let count = self.node.character_lengths().len();
		let (left, width) = if index == count {
			(bounds.width(), 0.0)
		} else if let Some((&x, &w)) = self
			.node
			.character_positions()
			.and_then(|v| v.get(index))
			.zip(self.node.character_widths().and_then(|v| v.get(index)))
		{
			(f64::from(x), f64::from(w))
		} else {
			// The edit/painted provider supplies a line box but no glyph boxes.
			// Use that actual box rather than inventing individual glyph widths.
			return Some(bounds);
		};
		Some(Rect::new(bounds.x0 + left, bounds.y0, bounds.x0 + left + width, bounds.y1))
	}
}
impl Text<'_> {
	fn runs(&self) -> impl Iterator<Item = Run<'_>> {
		self
			.node
			.children()
			.iter()
			.filter_map(|&id| {
				let node = self.tree.node(id)?;
				(node.role() == Role::TextRun).then_some((id, node))
			})
			.scan((0, 0, None), |(offset, line, prev), (id, node)| {
				if prev.is_some() && node.previous_on_line() != *prev {
					*line += 1;
				}
				*prev = Some(id);
				let start = *offset;
				*offset += units(node.value().unwrap_or_default());
				Some(Run { id, node, start, end: *offset, line: *line })
			})
	}

	pub fn len(&self) -> usize {
		self.runs().last().map_or(0, |r| r.end)
	}

	fn run(&self, index: usize) -> Option<Run<'_>> {
		let mut last = None;
		for r in self.runs() {
			if index < r.end {
				return Some(r);
			}
			last = Some(r);
		}
		last.filter(|r| r.end == index)
	}

	pub fn line(&self, index: usize) -> Option<usize> {
		Some(self.run(index)?.line)
	}

	pub fn line_range(&self, line: usize) -> Option<NSRange> {
		let mut runs = self
			.runs()
			.skip_while(|r| r.line < line)
			.take_while(|r| r.line == line);
		let first = runs.next()?;
		Some(NSRange::new(first.start, runs.last().map_or(first.end, |r| r.end) - first.start))
	}

	pub fn character(&self, index: usize) -> Option<NSRange> {
		let r = self.run(index)?;
		r.chars()
			.find_map(|(_, range)| (index < range.location + range.length).then_some(range))
			.or(Some(NSRange::new(index, 0)))
	}

	fn pos(&self, offset: usize, end: bool) -> Option<TextPosition> {
		let r = self.run(offset)?;
		let i = r
			.chars()
			.find_map(|(i, range)| {
				(offset < range.location + range.length)
					.then_some(i + usize::from(end && offset > range.location))
			})
			.unwrap_or_else(|| r.node.character_lengths().len());
		Some(TextPosition { node: r.id, character_index: i })
	}

	pub fn offset(&self, pos: TextPosition) -> Option<usize> {
		let r = self.runs().find(|r| r.id == pos.node)?;
		if pos.character_index == r.node.character_lengths().len() {
			return Some(r.end);
		}
		r.chars()
			.nth(pos.character_index)
			.map(|(_, range)| range.location)
	}

	pub fn selection(&self, range: NSRange) -> Option<TextSelection> {
		let end = range.location.checked_add(range.length)?;
		Some(TextSelection {
			anchor: self.pos(range.location, false)?,
			focus:  self.pos(end, range.length != 0)?,
		})
	}

	pub fn selected(&self) -> Option<NSRange> {
		let s = self.node.text_selection()?;
		let a = self.offset(s.anchor)?;
		let b = self.offset(s.focus)?;
		Some(NSRange::new(a.min(b), a.abs_diff(b)))
	}

	pub fn string(&self, range: NSRange) -> Option<Retained<NSString>> {
		let end = range.location.checked_add(range.length)?;
		let mut buf = Vec::new();
		let mut available = 0;
		for r in self.runs() {
			available = r.end;
			let start = range.location.max(r.start);
			let stop = end.min(r.end);
			if start < stop {
				buf.extend(
					r.node
						.value()?
						.encode_utf16()
						.skip(start - r.start)
						.take(stop - start),
				);
			}
			if available >= end {
				break;
			}
		}
		if end > available {
			return None;
		}
		// SAFETY: Foundation copies exactly buf.len() initialized UTF-16 units.
		Some(unsafe {
			NSString::stringWithCharacters_length(NonNull::from(buf.as_mut_slice()).cast(), buf.len())
		})
	}

	pub fn frame(&self, range: NSRange) -> Option<Rect> {
		let end = range.location.checked_add(range.length)?;
		if range.length == 0 {
			let pos = self.pos(range.location, false)?;
			let r = self.run(range.location)?;
			let mut b = r.box_at(pos.character_index)?;
			b.x1 = b.x0;
			return Some(self.tree.transform(r.id).transform_rect_bbox(b));
		}
		let mut bounds: Option<Rect> = None;
		let mut available = 0;
		for r in self.runs() {
			available = r.end;
			if r.end <= range.location {
				continue;
			}
			let transform = self.tree.transform(r.id);
			for (i, c) in r.chars() {
				if c.location >= end {
					break;
				}
				if c.location + c.length > range.location
					&& let Some(b) = r.box_at(i)
				{
					let b = transform.transform_rect_bbox(b);
					bounds = Some(bounds.map_or(b, |old| old.union(b)));
				}
			}
			if r.end >= end {
				break;
			}
		}
		(end <= available).then_some(bounds).flatten()
	}

	pub fn at_point(&self, p: Point) -> Option<NSRange> {
		let mut nearest = None;
		let mut best = f64::INFINITY;
		for r in self.runs() {
			let transform = self.tree.transform(r.id);
			let local = transform.inverse() * p;
			let bounds = r.node.bounds()?;
			let count = r.node.character_lengths().len();
			for (i, c) in r
				.chars()
				.chain((count == 0).then_some((0, NSRange::new(r.start, 0))))
			{
				let mut b = r.box_at(i)?;
				if r.node.character_positions().is_none() && count > 0 {
					let advance = bounds.width() / count as f64;
					b.x0 = bounds.x0 + advance * i as f64;
					b.x1 = b.x0 + advance;
				}
				if b.contains(local) {
					return Some(c);
				}
				let b = transform.transform_rect_bbox(b);
				let d = (p.x - p.x.clamp(b.x0, b.x1)).powi(2) + (p.y - p.y.clamp(b.y0, b.y1)).powi(2);
				if d < best {
					best = d;
					nearest = Some(c);
				}
			}
		}
		nearest
	}
}
