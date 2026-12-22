//! GPU-painted code minimap beside the scrollbar rail.
//!
//! Renders syntax-colored micro-bars for document lines alongside git diff
//! stripes, find-match ticks, diagnostic markers, and an interactive viewport
//! slider that smoothly scrubs [`CodeView`]'s `f64` scroll offset on click
//! and drag.

use std::{cell::RefCell, rc::Rc};

use smallvec::SmallVec;
use aiden_ui::{ComputedStyle, PaintCx, Painted, VarColor, color::Rgba, gfx};

use crate::{
	CodeView, Document, Layout,
	cells::advance,
	git,
	paint::{GIT_ADD, GIT_DEL, GIT_MOD, ink, token_ink},
};

/// Vertical pitch per minimap line (2px bar + 1px gap).
pub const LINE_PITCH: f32 = 3.0;
/// Height of each painted syntax micro-bar (px).
const BAR_HEIGHT: f32 = 2.0;
/// Maximum columns represented horizontally across the minimap.
const MAX_COLS: u32 = 110;
/// Left gutter width inside the minimap reserved for git change stripes (px).
const GIT_STRIPE_W: f32 = 2.5;
/// Right margin inside the minimap reserved for find/diagnostic ticks (px).
const MARK_TICK_W: f32 = 4.0;
/// Maximum lines sampled into a single minimap window (caps CPU work on huge
/// files; longer files slide their minimap window smoothly with scroll).
const MAX_WINDOW_LINES: usize = 600;

/// Token color vars read by the minimap painter (matches `paint::INK_VARS`
/// indices 0..=19).
const TOKEN_VARS: [&str; 20] = [
	"--ed-fg",
	"--tk-comment",
	"--tk-keyword",
	"--tk-function",
	"--tk-variable",
	"--tk-string",
	"--tk-number",
	"--tk-type",
	"--tk-operator",
	"--tk-punct",
	"--tk-inserted",
	"--tk-deleted",
	"--tk-doc",
	"--tk-macro",
	"--tk-property",
	"--tk-escape",
	"--tk-constant",
	"--tk-tag",
	"--tk-heading",
	"--tk-link",
];

/// Accent / overlay vars read by the minimap painter.
const ACCENT_VARS: [&str; 8] = [
	"--ed-git-add",
	"--ed-git-mod",
	"--ed-git-del",
	"--ed-mark",
	"--ed-diag-error",
	"--ed-diag-warn",
	"--ed-diag-info",
	"--ed-minimap-slider",
];

/// Compact representation of one line in the minimap.
#[derive(Clone, Debug, Default)]
pub struct MinimapLine {
	/// Syntax micro-bars: `(ink_slot, start_col, end_col)`.
	pub bars: SmallVec<[(u8, u8, u8); 8]>,
	/// Git change kind (`0`, `GIT_ADD`, `GIT_MOD`, `GIT_DEL`).
	pub git:  u8,
	/// Highest diagnostic severity on this line (`0` none, `1` error, `2` warn,
	/// `3` info).
	pub diag: u8,
	/// Whether a find match falls on this line.
	pub find: bool,
}

/// Cached colors for the minimap painter.
#[derive(Default)]
struct MinimapColors {
	vars:   Vec<VarColor>,
	tokens: [Rgba; 20],
	accent: [Rgba; 8],
}

impl MinimapColors {
	fn update(&mut self, style: &ComputedStyle) {
		let total = TOKEN_VARS.len() + ACCENT_VARS.len();
		if self.vars.len() != total {
			self.vars = vec![VarColor::default(); total];
		}
		let mut changed = false;
		for (i, name) in TOKEN_VARS.iter().chain(ACCENT_VARS.iter()).enumerate() {
			changed |= self.vars[i].sync(style, name);
		}
		if changed {
			self.tokens[0] = self.vars[0].get(Rgba::new(0.5, 0.5, 0.5, 1.0));
			for i in 1..TOKEN_VARS.len() {
				self.tokens[i] = self.vars[i].get(self.tokens[0]);
			}
			for i in 0..ACCENT_VARS.len() {
				let fallback = if i == 7 {
					Rgba::new(0.5, 0.5, 0.5, 0.14)
				} else {
					Rgba::new(0.0, 0.0, 0.0, 0.0)
				};
				self.accent[i] = self.vars[TOKEN_VARS.len() + i].get(fallback);
			}
		}
	}
}

/// Key describing when the minimap's sampled line bars must be rebuilt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SampleKey {
	version:    u64,
	first_line: usize,
	line_count: usize,
	hunks_len:  usize,
	diags_len:  usize,
	find_count: usize,
}

/// Shared paint state of the minimap element.
#[derive(Default)]
pub struct MinimapFrame {
	/// Whether the minimap is enabled and visible.
	pub enabled:       bool,
	/// Total lines in the document.
	pub total_lines:   usize,
	/// First document line in `lines`.
	pub first_line:    usize,
	/// Sampled lines for the current minimap window.
	pub lines:         Vec<MinimapLine>,
	/// First visible document line (fractional) in the editor viewport.
	pub view_top_line: f64,
	/// Number of document lines spanned by the editor viewport.
	pub view_lines:    f64,
	/// Pointer is hovering over the minimap.
	pub hovered:       bool,
	/// Pointer is actively dragging the minimap slider.
	pub dragging:      bool,
	/// Drag grab offset (fraction of slider height) when dragging the slider
	/// directly.
	pub drag_grab:     Option<f32>,
	/// Last rebuild key.
	key:               Option<SampleKey>,
	/// Paint-side cached colors.
	colors:            MinimapColors,
}

/// Painted element implementation for `.ed-minimap`.
pub struct MinimapPainted(pub Rc<RefCell<MinimapFrame>>);

impl Painted for MinimapPainted {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		paint_minimap(&mut self.0.borrow_mut(), cx);
	}

	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// Paints the minimap into `cx.content`.
fn paint_minimap(frame: &mut MinimapFrame, cx: &mut PaintCx<'_>) {
	if !frame.enabled || frame.lines.is_empty() {
		return;
	}
	let content = cx.content.raw();
	if content.w <= 4.0 || content.h <= 4.0 {
		return;
	}
	frame.colors.update(cx.style);
	let scale = cx.scale.max(1.0);
	let snap = |v: f32| (v * scale).round() / scale;

	cx.scene.push_clip(content, gfx::Radii::ZERO);

	let bar_left = content.x + GIT_STRIPE_W + 3.0;
	let bar_area_w = (content.w - GIT_STRIPE_W - MARK_TICK_W - 6.0).max(4.0);
	let col_w = bar_area_w / MAX_COLS as f32;

	let visible_slots = (content.h / LINE_PITCH).floor().max(1.0) as usize;
	let drawn = frame.lines.len().min(visible_slots);

	for (i, line) in frame.lines[..drawn].iter().enumerate() {
		let y = snap(content.y + i as f32 * LINE_PITCH);

		// Git diff stripe on the leading edge.
		if line.git != 0 {
			let color = match line.git {
				GIT_ADD => frame.colors.accent[0],
				GIT_MOD => frame.colors.accent[1],
				GIT_DEL => frame.colors.accent[2],
				_ => Rgba::new(0.0, 0.0, 0.0, 0.0),
			};
			if color.a() > 0.0 {
				cx.scene.fill(
					gfx::Rect::new(content.x + 1.0, y, GIT_STRIPE_W, LINE_PITCH),
					gfx::Radii::ZERO,
					&gfx::Paint::Solid(color.with_alpha(color.a() * 0.85)),
				);
			}
		}

		// Syntax-colored micro-bars.
		for &(slot, a, b) in &line.bars {
			let x0 = bar_left + f32::from(a) * col_w;
			let w = (f32::from(b.saturating_sub(a)) * col_w).max(1.5);
			let c = frame.colors.tokens[usize::from(slot).min(19)];
			let alpha = if slot == 1 || slot == 12 { 0.35 } else { 0.58 };
			cx.scene.fill(
				gfx::Rect::new(x0, y, w, BAR_HEIGHT),
				gfx::Radii::all(0.5),
				&gfx::Paint::Solid(c.with_alpha(c.a() * alpha)),
			);
		}

		// Find match tick on the trailing edge.
		if line.find {
			let c = frame.colors.accent[3];
			if c.a() > 0.0 {
				cx.scene.fill(
					gfx::Rect::new(content.right() - MARK_TICK_W - 1.0, y, MARK_TICK_W, BAR_HEIGHT),
					gfx::Radii::all(0.75),
					&gfx::Paint::Solid(c),
				);
			}
		}

		// Diagnostic highlight marker.
		if line.diag > 0 {
			let idx = match line.diag {
				1 => 4, // error
				2 => 5, // warn
				_ => 6, // info
			};
			let c = frame.colors.accent[idx];
			if c.a() > 0.0 {
				cx.scene.fill(
					gfx::Rect::new(bar_left, y, bar_area_w, BAR_HEIGHT),
					gfx::Radii::ZERO,
					&gfx::Paint::Solid(c.with_alpha(c.a() * 0.32)),
				);
				cx.scene.fill(
					gfx::Rect::new(content.right() - MARK_TICK_W - 1.0, y, MARK_TICK_W, BAR_HEIGHT),
					gfx::Radii::all(0.75),
					&gfx::Paint::Solid(c),
				);
			}
		}
	}

	// Viewport slider box.
	let (sy, sh) =
		slider_rect(frame.first_line, drawn, frame.view_top_line, frame.view_lines, content.h);
	let slider = frame.colors.accent[7];
	let boost = if frame.dragging {
		1.9
	} else if frame.hovered {
		1.45
	} else {
		1.0
	};
	let fill = slider.with_alpha((slider.a() * boost).clamp(0.06, 0.36));
	cx.scene.fill(
		gfx::Rect::new(content.x, snap(content.y + sy), content.w, snap(sh)),
		gfx::Radii::all(3.0),
		&gfx::Paint::Solid(fill),
	);

	cx.scene.pop_clip();
}

/// Computes `(y, height)` in px of the viewport slider inside the minimap.
#[must_use]
pub fn slider_rect(
	first_line: usize,
	drawn_lines: usize,
	view_top_line: f64,
	view_lines: f64,
	minimap_h: f32,
) -> (f32, f32) {
	let content_h = (drawn_lines as f32 * LINE_PITCH).min(minimap_h);
	if drawn_lines == 0 || content_h <= 0.0 {
		return (0.0, 0.0);
	}
	let rel_top = (view_top_line - first_line as f64).max(0.0) as f32;
	let raw_h = (view_lines as f32 * LINE_PITCH).max(16.0).min(content_h);
	let max_y = (content_h - raw_h).max(0.0);
	let y = (rel_top * LINE_PITCH).clamp(0.0, max_y);
	(y, raw_h)
}

/// Maps a pointer Y inside the minimap (`0..height`) to a `CodeView` scroll
/// offset (`0..=max_offset`) so click/drag scrubbing tracks smoothly.
#[must_use]
pub fn scrub_offset(
	pointer_y: f32,
	minimap_h: f32,
	drawn_lines: usize,
	total_lines: usize,
	view_h: f64,
	max_offset: f64,
	row_h: f64,
) -> f64 {
	if max_offset <= 0.0 || minimap_h <= 1.0 || total_lines == 0 {
		return 0.0;
	}
	let content_h = (drawn_lines as f32 * LINE_PITCH).min(minimap_h).max(1.0);
	if total_lines <= drawn_lines {
		// Entire file fits in minimap: direct 1:1 line mapping centered on
		// pointer.
		let target_line = f64::from(pointer_y.clamp(0.0, content_h) / LINE_PITCH);
		let offset = target_line.mul_add(row_h, -view_h * 0.5);
		return offset.clamp(0.0, max_offset);
	}
	// File taller than minimap: map pointer fraction linearly across scrollable
	// range.
	let frac = f64::from((pointer_y / content_h).clamp(0.0, 1.0));
	(frac * max_offset).clamp(0.0, max_offset)
}

/// Extracts compact syntax-colored micro-bars for one source line.
#[must_use]
pub fn sample_line_bars(
	text: &str,
	spans: Option<&[(aiden_highlight::Token, std::ops::Range<u32>)]>,
	tab: u32,
) -> SmallVec<[(u8, u8, u8); 8]> {
	let mut bars: SmallVec<[(u8, u8, u8); 8]> = SmallVec::new();
	if text.is_empty() {
		return bars;
	}
	let tab = tab.max(1);
	let mut col = 0u32;
	let mut span_idx = 0usize;
	let mut cur: Option<(u8, u8, u8)> = None;

	for (at, ch) in text.char_indices() {
		if col >= MAX_COLS {
			break;
		}
		if ch == ' ' || ch == '\t' {
			if let Some(bar) = cur.take() {
				bars.push(bar);
				if bars.len() >= 12 {
					break;
				}
			}
			let mut buf = [0u8; 4];
			col += advance(ch.encode_utf8(&mut buf), col, tab);
			continue;
		}
		let ink_slot = match spans {
			Some(list) => {
				let at = at as u32;
				while let Some((_, r)) = list.get(span_idx) {
					if r.end > at {
						break;
					}
					span_idx += 1;
				}
				match list.get(span_idx) {
					Some((tok, r)) if r.start <= at => token_ink(*tok),
					_ => ink::FG,
				}
			},
			None => ink::FG,
		};
		let c_start = col.min(MAX_COLS) as u8;
		let c_end = (col + 1).min(MAX_COLS) as u8;
		match &mut cur {
			Some((s, _, end)) if *s == ink_slot => *end = c_end,
			Some(bar) => {
				bars.push(*bar);
				if bars.len() >= 12 {
					cur = None;
					break;
				}
				cur = Some((ink_slot, c_start, c_end));
			},
			None => cur = Some((ink_slot, c_start, c_end)),
		}
		col += 1;
	}
	if let Some(bar) = cur {
		bars.push(bar);
	}
	bars
}

impl CodeView {
	/// Whether the code minimap is enabled.
	pub const fn minimap(&self) -> bool {
		self.minimap_on
	}

	/// Shows or hides the code minimap beside the scrollbar rail.
	pub fn set_minimap(&mut self, ui: &mut aiden_ui::Document, doc: &Document, on: bool) {
		let on = on && self.layout == Layout::Block;
		if self.minimap_on == on {
			return;
		}
		self.minimap_on = on;
		ui.toggle_class(self.nodes.root, "has-minimap", on);
		{
			let mut mm = self.minimap.borrow_mut();
			mm.enabled = on;
			if !on {
				mm.lines.clear();
				mm.key = None;
			}
		}
		self.apply_wrap(doc);
		self.rows.stale = true;
		self.layout(ui, doc);
	}

	/// Synchronizes the minimap's sampled lines and viewport slider with the
	/// current document and scroll offset.
	pub(crate) fn sync_minimap(&self, ui: &mut aiden_ui::Document, doc: &Document) {
		if !self.minimap_on || self.layout == Layout::Inline {
			return;
		}
		let total_lines = doc.text.len_lines();
		let h = self.row_h();
		let view_h = f64::from(self.text.size[1]);
		let view_lines = (view_h / h).max(1.0);
		let top_line = self.scroll.anchor.line as f64 + f64::from(self.scroll.anchor.px) / h;

		let mm_h = ui.box_size(self.nodes.minimap).h.max(self.text.size[1]);
		let capacity = ((mm_h / LINE_PITCH).floor().max(1.0) as usize).min(MAX_WINDOW_LINES);
		let first_line = if total_lines <= capacity {
			0
		} else {
			let max_top = (total_lines as f64 - view_lines).max(1.0);
			let frac = (top_line / max_top).clamp(0.0, 1.0);
			let max_first = total_lines.saturating_sub(capacity);
			(frac * max_first as f64).round() as usize
		};
		let line_count = total_lines.saturating_sub(first_line).min(capacity);

		let hunks = self.git.changes.hunks();
		let find_matches = self.search.find.visible();
		let key = SampleKey {
			version: doc.version,
			first_line,
			line_count,
			hunks_len: hunks.len(),
			diags_len: self.diags.list.len(),
			find_count: find_matches.len(),
		};

		let mut mm = self.minimap.borrow_mut();
		mm.enabled = true;
		mm.total_lines = total_lines;
		mm.first_line = first_line;
		mm.view_top_line = top_line;
		mm.view_lines = view_lines;

		if mm.key != Some(key) {
			mm.lines.clear();
			mm.lines.reserve(line_count);
			let tab = self.text.map.tab();
			// Build a quick lookup of lines containing diagnostics or find matches
			// in this window.
			let win_start_byte = doc
				.text
				.line_to_byte(first_line.min(total_lines.saturating_sub(1)));
			let win_end_line = (first_line + line_count).min(total_lines);
			let win_end_byte = if win_end_line >= total_lines {
				doc.text.len()
			} else {
				doc.text.line_to_byte(win_end_line)
			};

			let mut diag_lines: SmallVec<[(usize, u8); 16]> = SmallVec::new();
			for d in &self.diags.list {
				if d.range.end >= win_start_byte && d.range.start < win_end_byte {
					let l = doc.text.byte_to_line(d.range.start.min(doc.text.len()));
					let sev = d.severity.code() + 1;
					diag_lines.push((l, sev));
				}
			}

			for offset in 0..line_count {
				let line = first_line + offset;
				let range = doc.text.line_range(line);
				let cap_end = range.start + range.len().min(256);
				let cap_end = doc.text.floor_char(cap_end);
				let line_str = doc.text.text(range.start..cap_end);
				let spans = self.spans(doc, line).map(|(s, _)| s);
				let bars = sample_line_bars(&line_str, spans, tab);

				let git_mark = match git::find(hunks, line).map(|i| hunks[i].kind) {
					Some(git::Kind::Added) => GIT_ADD,
					Some(git::Kind::Modified) => GIT_MOD,
					Some(git::Kind::Deleted) => GIT_DEL,
					None => 0,
				};

				let diag = diag_lines
					.iter()
					.filter(|&&(l, _)| l == line)
					.map(|&(_, s)| s)
					.min()
					.unwrap_or(0);

				let find = find_matches
					.iter()
					.any(|r| r.start < range.end && r.end > range.start);

				mm.lines
					.push(MinimapLine { bars, git: git_mark, diag, find });
			}
			mm.key = Some(key);
		}
		drop(mm);
		ui.mark_paint(self.nodes.minimap);
	}

	/// Scrubs scroll offset from a pointer event on the minimap at viewport `y`.
	pub(crate) fn scrub_minimap(&mut self, ui: &mut aiden_ui::Document, doc: &Document, y: f32) {
		let rect = ui.rect(self.nodes.minimap).raw();
		let local_y = y - rect.y;
		let (drawn, total) = {
			let mm = self.minimap.borrow();
			(mm.lines.len(), mm.total_lines)
		};
		let target = scrub_offset(
			local_y,
			rect.h,
			drawn,
			total,
			f64::from(self.text.size[1]),
			self.max_offset(),
			self.row_h(),
		);
		self.clear_wheel();
		self.set_offset(target);
		self.layout(ui, doc);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn samples_syntax_micro_bars_skipping_whitespace() {
		let bars = sample_line_bars("    let x = 42;", None, 4);
		assert_eq!(bars.len(), 4);
		assert_eq!(bars[0], (ink::FG, 4, 7)); // "let"
		assert_eq!(bars[1], (ink::FG, 8, 9)); // "x"
		assert_eq!(bars[2], (ink::FG, 10, 11)); // "="
		assert_eq!(bars[3], (ink::FG, 12, 15)); // "42;"
	}

	#[test]
	fn scrub_offset_maps_edges_and_middle() {
		let off_top = scrub_offset(0.0, 300.0, 100, 1000, 300.0, 17_000.0, 17.0);
		assert!((off_top - 0.0).abs() < 1e-3);
		let off_mid = scrub_offset(150.0, 300.0, 100, 1000, 300.0, 17_000.0, 17.0);
		assert!((off_mid - 8_500.0).abs() < 1.0);
		let off_bot = scrub_offset(300.0, 300.0, 100, 1000, 300.0, 17_000.0, 17.0);
		assert!((off_bot - 17_000.0).abs() < 1e-3);
	}

	#[test]
	fn slider_rect_stays_within_content_bounds() {
		let (y, h) = slider_rect(0, 50, 45.0, 20.0, 300.0);
		assert!(y >= 0.0);
		assert!(y + h <= 50.0 * LINE_PITCH + 0.01);
	}
}
