//! How the carets show: the blink, the primary caret's glide and effects,
//! the IME caret rectangle and the accessibility text window around it.

use aiden_ui::gfx;

use crate::{CodeView, Document, limits};

impl CodeView {
	/// Blinks the carets: solid right after a keystroke, then on the
	/// terminal's period while focused, switching or fading as the caret
	/// style says; steady under a style that does not blink.
	pub(crate) fn blink(&self, ui: &mut aiden_ui::Document, now: f64) {
		let (hidden, wake) =
			crate::cursor::blink(self.carets.cursor, self.carets.focused, self.carets.epoch, now);
		let mut frame = self.rows.frame.borrow_mut();
		if frame.blink != hidden {
			frame.blink = hidden;
			ui.mark_paint(self.nodes.text);
		}
		if let Some(at) = wake {
			ui.wake_at(at);
		}
	}

	/// A frame of the primary caret's glide and of its trails and pulses
	/// (focused): feeds
	/// [`caret::Motion`](aiden_kit::caret::Motion) the caret's box as laid
	/// out, hands the painter the box it shows at mid-glide and the effects'
	/// shapes, and asks for the next frame while either goes on.
	pub(crate) fn step_caret(&mut self, ui: &mut aiden_ui::Document, now: f64) {
		/// Rows the caret may be from `travel_row` before it is re-based.
		const REBASE_ROWS: u64 = 4096;
		let Some(m) = self.font.metrics else {
			return;
		};
		let style = if self.carets.focused {
			self.carets.cursor
		} else {
			self.carets.cursor.still()
		};
		let animated = style.glide_ms > 0 || style.effects();
		let head = self.sels.primary().head;
		let mut frame = self.rows.frame.borrow_mut();
		let primary = frame.carets.first().copied();
		if let Some(c) = primary {
			if c.row.abs_diff(self.carets.travel_row) > REBASE_ROWS {
				let dy = (self.carets.travel_row as f64 - c.row as f64) * f64::from(m.h);
				self.carets.travel.shift(dy as f32);
				self.carets.travel_row = c.row;
			}
			let y = (c.row as f64 - self.carets.travel_row as f64) * f64::from(m.h);
			let cell = gfx::Rect::from_origin_size(
				gfx::Vec2::new(c.col as f32 * m.w, y as f32),
				gfx::Size::new(m.w, m.h),
			);
			let to = crate::cursor::shaped(self.effective_cursor_shape(), cell);
			// The box lands a layout after the selection moved: compare the
			// head when it does. A new box under the same head (font, wrap,
			// focus) is the caret measured anew.
			if self.carets.travel.target() != Some(to) {
				let moved = self.carets.travel_head.replace(head) != Some(head);
				if animated && moved {
					self.carets.travel.moved(to, now);
				} else {
					self.carets.travel.jump(to);
				}
			}
		} else {
			self.carets.travel.hide();
		}
		let drew = frame.glide.is_some() || !frame.fx.is_empty();
		frame.glide = None;
		if let (Some(c), Some(to)) = (primary, self.carets.travel.target())
			&& self.carets.travel.gliding()
		{
			let at = self.carets.travel.place(to, now, style.glide_ms);
			if at != to {
				frame.glide = Some((c, at));
			}
		}
		self.carets.travel.effects(now, style, m.h, &mut frame.fx);
		frame.fx_row = self.carets.travel_row;
		let draws = frame.glide.is_some() || !frame.fx.is_empty();
		if drew || draws {
			ui.mark_paint(self.nodes.text);
		}
		if self.carets.travel.gliding() || draws {
			ui.wake_at(now);
		}
	}

	/// Reports the primary caret's rectangle for IME candidates: a focused
	/// view's only (no other view's is asked for), read off the last layout
	/// so no tick forces one for it.
	pub(crate) fn report_caret(&mut self, ui: &mut aiden_ui::Document) {
		if !self.carets.focused {
			return;
		}
		let rect = self.caret_viewport(ui);
		if rect != self.carets.rect {
			self.carets.rect = rect;
			if let Some(rect) = rect {
				ui.set_edit_caret(self.nodes.root, rect);
			}
		}
	}

	/// The primary caret in viewport px, when on screen.
	fn caret_viewport(&self, ui: &aiden_ui::Document) -> Option<gfx::Rect> {
		let m = self.font.metrics?;
		let frame = self.rows.frame.borrow();
		let c = frame.carets.first()?;
		let origin = ui.rect_now(self.nodes.text).raw();
		let y = (c.row as f64 - frame.first as f64).mul_add(f64::from(m.h), frame.top) as f32;
		let x = frame.gutter as f32 * m.w + c.col as f32 * m.w - frame.scroll_x;
		Some(gfx::Rect::from_origin_size(
			origin.origin() + gfx::Vec2::new(x, y),
			gfx::Size::new(2.0, m.h),
		))
	}

	/// Publishes the text window around the caret to assistive technology
	/// (the visible rows, capped at [`limits::A11Y_CHARS`]).
	pub(crate) fn publish_text(&self, ui: &mut aiden_ui::Document, doc: &Document) {
		let text = &doc.text;
		let frame = self.rows.frame.borrow();
		let (Some(first), Some(last)) = (
			frame
				.rows
				.iter()
				.find(|r| r.line != usize::MAX)
				.map(|r| r.line),
			frame
				.rows
				.iter()
				.rev()
				.find(|r| r.line != usize::MAX)
				.map(|r| r.line),
		) else {
			return;
		};
		let start = text.line_to_byte(first);
		let mut end = text.line_range(last).end;
		let mut window = String::new();
		window.extend(text.chunks_in(start..end));
		if window.chars().count() > limits::A11Y_CHARS {
			let cut = window
				.char_indices()
				.nth(limits::A11Y_CHARS)
				.map_or(window.len(), |(i, _)| i);
			window.truncate(cut);
			end = start + cut;
		}
		let p = self.sels.primary();
		let clamp = |at: usize| at.clamp(start, end) - start;
		let m = self.font.metrics;
		let line_rects = m.map_or_default(|m| {
			let x = frame.gutter as f32 * m.w;
			let mut rects: Vec<gfx::Rect> = Vec::new();
			let mut next = first;
			for (i, r) in frame.rows.iter().enumerate() {
				if r.sub != 0 || r.line == usize::MAX || r.ghost.is_some() || r.line < next {
					continue;
				}
				let y = (i as f64).mul_add(f64::from(m.h), frame.top) as f32;
				// Lines a fold hides: zero-height lines under their header.
				let under = rects.last().map_or(y, |above| above.y + above.h);
				for _ in next..r.line {
					rects.push(gfx::Rect::new(x, under, self.text.size[0], 0.0));
				}
				rects.push(gfx::Rect::new(x, y, self.text.size[0], m.h));
				next = r.line + 1;
			}
			rects
		});
		ui.set_edit_text(self.nodes.root, aiden_ui::AccessibleText {
			text: window,
			start_line: first,
			selection: (clamp(p.anchor), clamp(p.head)),
			line_rects,
		});
	}
}
