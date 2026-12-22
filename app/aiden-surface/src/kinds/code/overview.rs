//! The overview strip above a `code` element's lines: the whole source at a
//! glance, one bar per line (or per bucket of lines), so the reader sees
//! where the hot lines are, why each was kept or cut, and which part of the
//! source is in view.
//!
//! - A bar's height is the line's mark heat (0–1; a sliver for 0), its colour
//!   the line's mark tone (`data-tone`). Lines inside a fold, open or not, draw
//!   faint when untoned; a toned folded line keeps its tone, which is how a
//!   line cut though hot (`error`) stands out.
//! - A band under the bars covers the runs of lines outside folds: what the
//!   reader of the folded view sees verbatim.
//! - A bracket spans the lines in view.
//! - [`Overview::line_at`] maps a pointer's x back to a line, so the owner
//!   scrolls there on click and drag.
//!
//! Bucketing ([`buckets`]): the strip holds at most one bar per
//! [`PX_PER_BAR`] px of its laid-out width ([`DEFAULT_SLOTS`] before it has
//! a box). With more lines than slots, consecutive lines share a bucket:
//! its height is the bucket's largest heat, its tone the most notable one
//! ([`notability`]: `error` > `accent` > `user` > `info` > `neutral` > other
//! tones > none), and it is folded only when every line in it is. The slot
//! count is read again on every [`Overview::draw`], which re-buckets when the
//! width has changed since the last draw even if the bars have not; the owner
//! calls it on every update and it is a no-op otherwise.
//!
//! DOM: `div.sf-code-map(aria-hidden)[.sf-hidden] > [div.sf-map-bars >
//! span.b[.f][data-tone] (one per bucket, `--h` = its heat 0–1),
//! div.sf-map-band > span.r (one per run of lines outside folds, `--a` =
//! where it starts and `--w` = how much it spans, fractions of the line
//! count), span.sf-map-view[.sf-hidden] (the bracket, `--a`/`--w` as the
//! runs)]`. The bars keep their elements across draws; the runs are rebuilt
//! (there are as many as folds, plus one).

use std::ops::Range;

use aiden_ui::{Document, NodeId, Tag};

/// The narrowest a bar is drawn, gap included, in px of the strip's box.
pub const PX_PER_BAR: f32 = 3.0;

/// The slot count before the strip has a box (a 720px strip).
pub const DEFAULT_SLOTS: usize = 240;

/// One line as the overview draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
	/// 0–1, 0 without a mark heat.
	pub heat:   f32,
	/// A `tokens::TONES` entry.
	pub tone:   Option<&'static str>,
	/// Inside a fold, open or not.
	pub folded: bool,
}

/// The overview strip of one `code` element.
pub struct Overview {
	/// `div.sf-code-map`.
	el:    NodeId,
	/// `div.sf-map-bars`.
	bars:  NodeId,
	/// `div.sf-map-band`.
	band:  NodeId,
	/// `span.sf-map-view`.
	frame: NodeId,
	/// The bucket elements under `bars`, in order.
	cells: Vec<NodeId>,
	/// The lines last drawn.
	drawn: Vec<Bar>,
	/// The slot count they were bucketed into.
	slots: usize,
	/// The lines in view, 0-based.
	view:  Range<usize>,
}

impl Overview {
	/// Builds the strip into `parent` before `before`, hidden until
	/// [`Self::show`] shows it.
	pub fn build(ui: &mut Document, parent: NodeId, before: NodeId) -> Self {
		let el = ui.create(Tag::Div);
		ui.add_class(el, "sf-code-map");
		ui.add_class(el, "sf-hidden");
		ui.set_attr(el, "aria-hidden", "true");
		let bars = ui.create(Tag::Div);
		ui.add_class(bars, "sf-map-bars");
		ui.append(el, bars);
		let band = ui.create(Tag::Div);
		ui.add_class(band, "sf-map-band");
		ui.append(el, band);
		let frame = ui.create(Tag::Span);
		ui.add_class(frame, "sf-map-view");
		ui.add_class(frame, "sf-hidden");
		ui.append(el, frame);
		ui.insert_before(parent, el, Some(before));
		Self { el, bars, band, frame, cells: Vec::new(), drawn: Vec::new(), slots: 0, view: 0..0 }
	}

	/// The strip's element (`div.sf-code-map`).
	pub const fn el(&self) -> NodeId {
		self.el
	}

	/// Shows or hides the strip.
	pub fn show(&self, ui: &mut Document, on: bool) {
		ui.toggle_class(self.el, "sf-hidden", !on);
	}

	/// Draws `bars`, one per line of the source; a no-op when they equal the
	/// last drawn and the strip's width gives the same slot count.
	pub fn draw(&mut self, ui: &mut Document, bars: &[Bar]) {
		let slots = slot_count(bars.len(), ui.rect_now(self.el).raw().w);
		if slots == self.slots && bars == self.drawn.as_slice() {
			return;
		}
		let buckets = buckets(bars, slots);
		for (i, b) in buckets.iter().enumerate() {
			let cell = self.cells.get(i).copied().unwrap_or_else(|| {
				let cell = ui.create(Tag::Span);
				ui.add_class(cell, "b");
				ui.append(self.bars, cell);
				self.cells.push(cell);
				cell
			});
			ui.style(cell).var("--h", b.heat);
			ui.toggle_class(cell, "f", b.folded);
			match b.tone {
				Some(tone) => ui.set_attr(cell, "data-tone", tone),
				None => ui.remove_attr(cell, "data-tone"),
			}
		}
		for cell in self.cells.drain(buckets.len()..) {
			ui.remove(cell);
		}
		for run in ui.children(self.band).to_vec() {
			ui.remove(run);
		}
		let n = bars.len() as f32;
		for run in runs(bars) {
			let r = ui.create(Tag::Span);
			ui.add_class(r, "r");
			ui.style(r)
				.var("--a", run.start as f32 / n)
				.var("--w", run.len() as f32 / n);
			ui.append(self.band, r);
		}
		self.drawn.clear();
		self.drawn.extend_from_slice(bars);
		self.slots = slots;
		self.place_view(ui);
	}

	/// Spans the bracket over lines `view` (0-based, of the lines last
	/// drawn); hidden when it covers none.
	pub fn view(&mut self, ui: &mut Document, view: Range<usize>) {
		if view == self.view {
			return;
		}
		self.view = view;
		self.place_view(ui);
	}

	/// The 0-based line under `x` (in the coordinates pointer events carry
	/// and `Document::rect` reports), clamped to the first and last; `None` when
	/// the strip has no box or nothing is drawn.
	pub fn line_at(&self, ui: &Document, x: f32) -> Option<usize> {
		let r = ui.rect_now(self.el).raw();
		if r.w <= 0.0 || self.drawn.is_empty() {
			return None;
		}
		Some(line_at_fraction((x - r.x) / r.w, self.drawn.len()))
	}

	/// Places the bracket over `self.view` within the lines last drawn.
	fn place_view(&self, ui: &mut Document) {
		let n = self.drawn.len();
		let end = self.view.end.min(n);
		let start = self.view.start.min(end);
		ui.toggle_class(self.frame, "sf-hidden", start == end);
		if start < end {
			ui.style(self.frame)
				.var("--a", start as f32 / n as f32)
				.var("--w", (end - start) as f32 / n as f32);
		}
	}
}

/// How many bars `lines` lines take in a strip `width` px wide (0 before
/// it has a box): one per line, at most one per [`PX_PER_BAR`] px.
fn slot_count(lines: usize, width: f32) -> usize {
	let cap = if width > 0.0 {
		((width / PX_PER_BAR).floor() as usize).max(1)
	} else {
		DEFAULT_SLOTS
	};
	lines.min(cap)
}

/// How notable a tone is when lines share a bucket: the most notable tone
/// colours it.
fn notability(tone: Option<&str>) -> u8 {
	match tone {
		Some("error") => 6,
		Some("accent") => 5,
		Some("user") => 4,
		Some("info") => 3,
		Some("neutral") => 2,
		Some(_) => 1,
		None => 0,
	}
}

/// `bars` aggregated into `slots` buckets of consecutive lines (one per
/// line when there are no more lines than slots), each drawn as one bar:
/// the largest heat (clamped to 0–1), the most notable tone (the first of
/// equals), folded only when every line is.
fn buckets(bars: &[Bar], slots: usize) -> Vec<Bar> {
	let n = bars.len();
	let slots = slots.min(n);
	(0..slots)
		.map(|i| {
			let lines = &bars[i * n / slots..(i + 1) * n / slots];
			let mut out = Bar { heat: 0.0, tone: None, folded: true };
			for b in lines {
				if b.heat.is_finite() {
					out.heat = out.heat.max(b.heat.clamp(0.0, 1.0));
				}
				if notability(b.tone) > notability(out.tone) {
					out.tone = b.tone;
				}
				out.folded &= b.folded;
			}
			out
		})
		.collect()
}

/// The runs of consecutive lines outside folds, 0-based.
fn runs(bars: &[Bar]) -> Vec<Range<usize>> {
	let mut out: Vec<Range<usize>> = Vec::new();
	for (i, b) in bars.iter().enumerate() {
		if b.folded {
			continue;
		}
		match out.last_mut() {
			Some(run) if run.end == i => run.end = i + 1,
			_ => out.push(i..i + 1),
		}
	}
	out
}

/// The 0-based line at fraction `f` (0 = the left edge, 1 = the right) of
/// `n` lines laid side by side, clamped to the first and last.
fn line_at_fraction(f: f32, n: usize) -> usize {
	if n == 0 || !f.is_finite() || f <= 0.0 {
		return 0;
	}
	((f * n as f32) as usize).min(n - 1)
}

#[cfg(test)]
mod tests {
	use super::*;

	const fn bar(heat: f32, tone: Option<&'static str>, folded: bool) -> Bar {
		Bar { heat, tone, folded }
	}

	#[test]
	fn few_lines_draw_one_bar_each() {
		let bars =
			[bar(0.2, Some("accent"), false), bar(0.0, None, true), bar(1.0, Some("error"), true)];
		assert_eq!(buckets(&bars, 10), bars.to_vec());
		assert_eq!(buckets(&[], 10), Vec::new());
	}

	#[test]
	fn a_bucket_takes_the_hottest_line_and_the_most_notable_tone() {
		let bars = [
			bar(0.3, Some("neutral"), false),
			bar(0.9, None, false),
			bar(0.1, Some("user"), false),
			bar(0.5, Some("accent"), false),
			bar(0.4, Some("info"), false),
			bar(0.2, Some("error"), false),
		];
		let got = buckets(&bars, 2);
		assert_eq!(got.len(), 2);
		assert_eq!(got[0], bar(0.9, Some("user"), false));
		assert_eq!(got[1], bar(0.5, Some("error"), false));
		// Other tones beat none and lose to the named ones.
		let other = [bar(0.0, None, false), bar(0.0, Some("warning"), false)];
		assert_eq!(buckets(&other, 1)[0].tone, Some("warning"));
		let named = [bar(0.0, Some("warning"), false), bar(0.0, Some("neutral"), false)];
		assert_eq!(buckets(&named, 1)[0].tone, Some("neutral"));
		// Out-of-range and non-finite heats clamp.
		let wild = [bar(f32::NAN, None, false), bar(3.0, None, false), bar(-1.0, None, false)];
		assert_eq!(buckets(&wild, 3).iter().map(|b| b.heat).collect::<Vec<_>>(), [0.0, 1.0, 0.0]);
	}

	#[test]
	fn a_bucket_is_folded_only_when_every_line_is() {
		let bars =
			[bar(0.0, None, true), bar(0.0, None, true), bar(0.0, None, true), bar(0.0, None, false)];
		let got = buckets(&bars, 2);
		assert!(got[0].folded);
		assert!(!got[1].folded);
	}

	#[test]
	fn slots_are_capped_by_the_strip_width_and_cover_every_line() {
		assert_eq!(slot_count(50, 300.0), 50);
		assert_eq!(slot_count(1000, 300.0), 100);
		assert_eq!(slot_count(1000, 0.0), DEFAULT_SLOTS);
		assert_eq!(slot_count(1000, 1.0), 1);
		// Uneven splits still take every line exactly once: the last line's
		// heat lands in the last bucket.
		let mut bars = vec![bar(0.0, None, false); 1001];
		bars[1000].heat = 1.0;
		let got = buckets(&bars, slot_count(bars.len(), 300.0));
		assert_eq!(got.len(), 100);
		assert_eq!(got[99].heat, 1.0);
		assert!(got[..99].iter().all(|b| b.heat == 0.0));
	}

	#[test]
	fn runs_cover_the_lines_outside_folds() {
		let bars = [
			bar(0.0, None, false),
			bar(0.0, None, false),
			bar(0.0, None, true),
			bar(0.0, None, false),
			bar(0.0, None, true),
			bar(0.0, None, true),
		];
		assert_eq!(runs(&bars), [0..2, 3..4]);
		assert!(runs(&[bar(0.0, None, true)]).is_empty());
	}

	#[test]
	fn fractions_map_to_lines_clamped_at_both_ends() {
		assert_eq!(line_at_fraction(0.0, 10), 0);
		assert_eq!(line_at_fraction(0.05, 10), 0);
		assert_eq!(line_at_fraction(0.15, 10), 1);
		assert_eq!(line_at_fraction(0.99, 10), 9);
		assert_eq!(line_at_fraction(1.0, 10), 9);
		assert_eq!(line_at_fraction(-0.5, 10), 0);
		assert_eq!(line_at_fraction(7.0, 10), 9);
		assert_eq!(line_at_fraction(f32::NAN, 10), 0);
		assert_eq!(line_at_fraction(0.5, 0), 0);
	}

	/// A UI laid out by the strip's own rules from `content.css` in a 300px
	/// wide viewport: from the overview section to the end of the `@scope`
	/// block holding it, in a scope of their own whose root the strip is
	/// built under ([`strip`]), as the app's regions are.
	fn laid_out() -> Document {
		let css = include_str!("../../../styles/content.css");
		let start = css
			.find("/* ---------- code overview")
			.expect("the overview block");
		let end = start
			+ css[start..]
				.find("\n@scope")
				.expect("the next scope block after it");
		let sheet = format!("@scope (.sf-region) {{\n{}", &css[start..end]);
		let mut ui = Document::new();
		#[expect(clippy::literal_string_with_formatting_args, reason = "CSS braces, not format args")]
		let errors = ui.add_sheet("base.css", "html,body{margin:0} .sf-hidden{display:none}");
		assert!(errors.is_empty(), "{errors:?}");
		let errors = ui.add_sheet("content.css", &sheet);
		assert!(errors.is_empty(), "{errors:?}");
		ui.set_viewport(300.0, 200.0, 1.0);
		ui
	}

	/// The strip built at the top of a `.sf-region` (a scope root of the
	/// sheet, as in the app) filling the body, before an empty line box.
	fn strip(ui: &mut Document) -> Overview {
		let body = ui.body();
		let region = ui.create(Tag::Div);
		ui.add_class(region, "sf-region");
		ui.append(body, region);
		let lines = ui.create(Tag::Div);
		ui.append(region, lines);
		Overview::build(ui, region, lines)
	}

	/// The scope root [`strip`] builds into.
	fn region(ui: &Document) -> NodeId {
		ui.children(ui.body())[0]
	}

	#[test]
	fn the_strip_draws_buckets_tones_and_folds() {
		let mut ui = laid_out();
		let mut map = strip(&mut ui);
		let el = map.el();
		assert_eq!(ui.parent(el), Some(region(&ui)));
		assert_eq!(ui.children(region(&ui))[0], el, "the strip sits before the lines");
		assert!(ui.has_class(el, "sf-hidden"), "hidden until shown");
		assert_eq!(ui.attr(el, "aria-hidden").and_then(|a| a.text()).as_deref(), Some("true"));
		let bars =
			[bar(1.0, Some("accent"), false), bar(0.5, Some("error"), true), bar(0.0, None, true)];
		map.draw(&mut ui, &bars);
		let cells = ui.children(map.bars).to_vec();
		assert_eq!(cells.len(), 3);
		let tone = |ui: &Document, c: NodeId| {
			ui.attr(c, "data-tone")
				.and_then(|a| a.text())
				.map(|t| t.into_owned())
		};
		assert_eq!(tone(&ui, cells[0]).as_deref(), Some("accent"));
		assert_eq!(tone(&ui, cells[1]).as_deref(), Some("error"));
		assert_eq!(tone(&ui, cells[2]), None);
		assert!(!ui.has_class(cells[0], "f"));
		assert!(ui.has_class(cells[1], "f") && ui.has_class(cells[2], "f"));
		// Drawing the same lines again keeps every element.
		map.draw(&mut ui, &bars);
		assert_eq!(ui.children(map.bars), cells.as_slice());
		// A redraw keeps the bar elements it still needs and updates them.
		map.draw(&mut ui, &[bar(0.2, None, false), bar(0.0, Some("user"), false)]);
		assert_eq!(ui.children(map.bars), &cells[..2]);
		assert_eq!(tone(&ui, cells[0]), None);
		assert_eq!(tone(&ui, cells[1]).as_deref(), Some("user"));
		assert!(!ui.has_class(cells[1], "f"));
	}

	#[test]
	fn the_strip_lays_out_heights_runs_and_the_bracket() {
		let mut ui = laid_out();
		let mut map = strip(&mut ui);
		map.show(&mut ui, true);
		// Ten lines: two shown, three folded, five shown.
		let mut bars = [bar(0.0, None, false); 10];
		bars[0].heat = 1.0;
		bars[1].heat = 0.5;
		for b in &mut bars[2..5] {
			b.folded = true;
		}
		map.draw(&mut ui, &bars);
		map.view(&mut ui, 5..10);
		ui.update(ui.now);
		let strip = ui.rect_now(map.el()).raw();
		assert_eq!(strip.w, 300.0);
		let cells = ui.children(map.bars).to_vec();
		let (hot, half, cold) =
			(ui.rect_now(cells[0]).raw(), ui.rect_now(cells[1]).raw(), ui.rect_now(cells[2]).raw());
		assert!(hot.h > 40.0, "a full-heat bar fills the bars' height: {hot:?}");
		assert!((half.h - hot.h / 2.0).abs() < 1.0, "heat 0.5 is half as tall: {half:?}");
		assert!(cold.h > 0.0 && cold.h < 3.0, "heat 0 is a sliver: {cold:?}");
		assert!((hot.y + hot.h - (cold.y + cold.h)).abs() < 0.5, "bars stand on one baseline");
		let runs = ui.children(map.band).to_vec();
		assert_eq!(runs.len(), 2);
		let (a, b) = (ui.rect_now(runs[0]).raw(), ui.rect_now(runs[1]).raw());
		assert!((a.x - strip.x).abs() < 0.5 && (a.w - 60.0).abs() < 0.5, "lines 1–2: {a:?}");
		assert!(
			(b.x - strip.x - 150.0).abs() < 0.5 && (b.w - 150.0).abs() < 0.5,
			"lines 6–10: {b:?}"
		);
		assert!(a.y >= hot.y + hot.h, "the band sits under the bars");
		let frame = ui.rect_now(map.frame).raw();
		assert!(
			(frame.x - strip.x - 150.0).abs() < 0.5 && (frame.w - 150.0).abs() < 0.5,
			"{frame:?}"
		);
		assert!((frame.h - strip.h).abs() < 0.5, "the bracket spans the strip's height");
		// A one-line view is still visible; an empty one hides the bracket.
		map.view(&mut ui, 3..4);
		ui.update(ui.now);
		assert!(ui.rect_now(map.frame).raw().w >= 3.0);
		map.view(&mut ui, 4..4);
		assert!(ui.has_class(map.frame, "sf-hidden"));
	}

	#[test]
	fn pointer_x_maps_to_lines_across_the_strip() {
		let mut ui = laid_out();
		let mut map = strip(&mut ui);
		assert_eq!(map.line_at(&ui, 10.0), None, "nothing drawn");
		map.show(&mut ui, true);
		map.draw(&mut ui, &[bar(0.0, None, false); 10]);
		ui.update(ui.now);
		let r = ui.rect_now(map.el()).raw();
		assert_eq!(map.line_at(&ui, r.x + 1.0), Some(0));
		assert_eq!(map.line_at(&ui, r.x + 45.0), Some(1));
		assert_eq!(map.line_at(&ui, r.x + 299.0), Some(9));
		assert_eq!(map.line_at(&ui, r.x - 50.0), Some(0));
		assert_eq!(map.line_at(&ui, r.x + 900.0), Some(9));
	}

	#[test]
	fn many_lines_rebucket_to_the_strip_width() {
		let mut ui = laid_out();
		let mut map = strip(&mut ui);
		let bars = vec![bar(0.0, None, false); 1000];
		// Hidden, the strip has no box: the default slot count.
		map.draw(&mut ui, &bars);
		assert_eq!(ui.children(map.bars).len(), DEFAULT_SLOTS);
		map.show(&mut ui, true);
		ui.update(ui.now);
		// The same lines in a 300px strip: one bar per 3px.
		map.draw(&mut ui, &bars);
		assert_eq!(ui.children(map.bars).len(), 100);
	}
}
