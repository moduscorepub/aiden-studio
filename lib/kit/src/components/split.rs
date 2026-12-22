//! Resizable split view (`.sv`): two panes and a thin grip between them.
//! Custom multi-pane splits can use [`MultiSplit::panes`] for pane and
//! separator slots and [`PaneDrag`] for boundary geometry, with their own event
//! hooks.
//!
//! ```text
//! <div class="sv [col]">
//!   <div class="sv-pane a" style="flex-basis:F%"/>
//!   <div class="sv-grip" role="separator" tabindex="0" aria-valuenow="…"/>
//!   <div class="sv-pane b"/>
//! </div>
//! ```
//!
//! The first pane takes fraction F of the split; dragging the grip (a 1px
//! hairline with a 7px hit strip, accent while hovered or held) moves it
//! within the panes' minimum sizes, a double-click puts it back to the
//! default, and the keys move it too (←→ or ↑↓ by 2%, ⇧ by 10%, Home/End to
//! the limits, ⏎ to the default). The app persists what `on_resize`
//! reports.

use std::marker::PhantomData;

use aiden_math::Vec2;
use aiden_ui::{
	Document, EventKind, Handle, Key, NodeId, PointerButton, RetainedComponent, Sheet, Tag,
	css::{Length, Property as P},
	sheet,
};

/// The [`Split`] component sheet (`:host`/`::part`).
pub const SPLIT_SHEET: Sheet = sheet!("kit-split.css", "../../styles/kit-split.css");

/// What a [`Split`] reports: the first pane's fraction after a drag, reset or
/// key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SplitAction {
	/// The first pane's new fraction.
	Resize(f32),
}

/// How a [`Split`] divides its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Axis {
	/// Side by side (a vertical grip).
	#[default]
	Row,
	/// Stacked (a horizontal grip).
	Column,
}

/// A two-pane split view.
///
/// The retained split is [`Split<()>`], whose [`SplitAction::Resize`] carries
/// the first pane's fraction after a drag, reset or key.
pub struct Split<A: 'static = ()> {
	/// Direction.
	axis:     Axis,
	/// The first pane's fraction.
	fraction: f32,
	/// Where a double-click or ⏎ puts it.
	default:  Option<f32>,
	/// Minimum sizes of the first and second pane (px).
	min:      Vec2,
	/// The grip's accessible name.
	label:    String,
	_marker:  PhantomData<fn() -> A>,
}

impl<A: 'static> Default for Split<A> {
	fn default() -> Self {
		Self {
			axis:     Axis::Row,
			fraction: 0.5,
			default:  None,
			min:      Vec2::new(80.0, 80.0),
			label:    aiden_i18n::tr!("split.resize").into(),
			_marker:  PhantomData,
		}
	}
}

impl<A: 'static> Split<A> {
	/// Sets the direction.
	#[must_use]
	pub const fn axis(mut self, axis: Axis) -> Self {
		self.axis = axis;
		self
	}

	/// Sets the first pane's fraction of the split (`0..=1`).
	#[must_use]
	pub const fn fraction(mut self, fraction: f32) -> Self {
		self.fraction = fraction;
		self
	}

	/// Sets where a double-click or ⏎ puts the grip (default: the initial
	/// fraction).
	#[must_use]
	pub const fn default_fraction(mut self, fraction: f32) -> Self {
		self.default = Some(fraction);
		self
	}

	/// Sets the panes' minimum sizes in px.
	#[must_use]
	pub const fn min(mut self, first: f32, second: f32) -> Self {
		self.min = Vec2::new(first, second);
		self
	}

	/// Names the grip (`"Resize editor and results"`).
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = label.into();
		self
	}
}

/// A mounted [`Split`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitHandle {
	/// The `.sv` container.
	pub root:   NodeId,
	/// The first pane (left or top): mount content here.
	pub first:  NodeId,
	/// The second pane (right or bottom).
	pub second: NodeId,
	/// The grip.
	pub grip:   NodeId,
}

impl Handle for SplitHandle {
	fn root(&self) -> NodeId {
		self.root
	}
}

impl SplitHandle {
	/// The first pane's fraction.
	pub fn fraction(self, doc: &Document) -> f32 {
		doc.attr(self.grip, "data-f")
			.and_then(|v| v.text().and_then(|t| t.parse().ok()))
			.unwrap_or(0.5)
	}

	/// Moves the grip to `fraction` (clamped to `0..=1`; the panes' minimum
	/// sizes still hold in layout). No callback runs.
	pub fn set_fraction(self, doc: &mut Document, fraction: f32) {
		let f = fraction.clamp(0.0, 1.0);
		doc.style(self.first)
			.set(P::FlexBasis, Length::Percent(f * 100.0));
		doc.set_attr(self.grip, "data-f", format!("{f:.4}"));
		doc.set_attr(self.grip, "aria-valuenow", format!("{:.0}", f * 100.0));
	}

	/// Shows or hides the second pane (and the grip): a drawer folded away
	/// gives the first pane the whole split.
	pub fn set_second_shown(self, doc: &mut Document, shown: bool) {
		for n in [self.grip, self.second] {
			if shown {
				doc.remove_attr(n, "hidden");
			} else {
				doc.set_attr(n, "hidden", true);
			}
		}
		doc.toggle_class(self.root, "solo", !shown);
	}
}

fn pane(ui: &mut Document, root: NodeId) -> NodeId {
	let pane = ui.create(Tag::Div);
	ui.add_class(pane, "sv-pane");
	ui.set_attr(pane, "part", "pane");
	ui.append(root, pane);
	pane
}

fn separator(ui: &mut Document, root: NodeId) -> NodeId {
	let grip = ui.create(Tag::Div);
	ui.add_class(grip, "sv-grip");
	ui.set_attr(grip, "part", "grip");
	ui.set_attr(grip, "role", "separator");
	ui.append(root, grip);
	grip
}

/// Normalizes positive pane weights, filling missing weights equally.
#[expect(clippy::cast_precision_loss, reason = "pane fractions")]
pub fn pane_fractions(mut given: Vec<f32>, count: usize) -> Vec<f32> {
	given.truncate(count);
	let named = given.iter().filter(|&&f| f > 0.0).count();
	let sum: f32 = given.iter().sum();
	let rest = if named == count {
		0.0
	} else if sum < 1.0 {
		(1.0 - sum) / (count - named) as f32
	} else {
		sum / named as f32
	};
	given.resize(count, rest);
	for f in &mut given {
		if *f <= 0.0 {
			*f = rest;
		}
	}
	let total: f32 = given.iter().sum();
	if total > 0.0 {
		for f in &mut given {
			*f /= total;
		}
	}
	given
}

/// State and pointer interaction for a split with any number of pane slots.
#[derive(Default)]
pub struct MultiSplit {
	axis:  Axis,
	panes: Vec<NodeId>,
	grips: Vec<NodeId>,
	prop:  Option<Vec<f32>>,
	shown: Vec<f32>,
	drag:  Option<(PaneDrag, Vec<f32>)>,
}

impl MultiSplit {
	/// Creates the pane and separator slots in DOM order.
	pub fn panes(doc: &mut Document, root: NodeId, count: usize) -> (Vec<NodeId>, Vec<NodeId>) {
		let mut panes = Vec::with_capacity(count);
		let mut grips = Vec::with_capacity(count.saturating_sub(1));
		for i in 0..count {
			if i > 0 {
				grips.push(separator(doc, root));
			}
			panes.push(pane(doc, root));
		}
		(panes, grips)
	}

	/// Replaces the pane and separator slots, cancelling any ongoing drag.
	pub fn set_slots(&mut self, panes: Vec<NodeId>, grips: Vec<NodeId>) {
		self.panes = panes;
		self.grips = grips;
		self.drag = None;
	}

	/// Sets the direction.
	pub const fn set_axis(&mut self, axis: Axis) {
		self.axis = axis;
	}

	/// True when the supplied default differs from the previous default.
	#[must_use]
	pub fn default_changed(&self, prop: &[f32]) -> bool {
		self.prop.as_ref().is_some_and(|old| old != prop)
	}

	/// Applies the default and displayed fractions unless a drag is in progress.
	pub fn sync(
		&mut self,
		ui: &mut Document,
		prop: Vec<f32>,
		shown: Vec<f32>,
		tip: impl FnMut(&mut Document, usize, u32, u32),
	) {
		self.prop = Some(prop);
		if self.drag.is_none() {
			self.draw(ui, shown, tip);
		}
	}

	/// Captures a boundary press, with minimums expressed in window pixels.
	pub fn press(
		&mut self,
		ui: &mut Document,
		host: NodeId,
		at: usize,
		mins: Vec<f32>,
		pos: f32,
		held_class: &str,
	) -> bool {
		let Some(&grip) = self.grips.get(at) else {
			return false;
		};
		let col = self.axis == Axis::Column;
		let (starts, sizes): (Vec<f32>, Vec<f32>) = self
			.panes
			.iter()
			.map(|&pane| {
				let r = ui.rect(pane).raw();
				if col { (r.y, r.h) } else { (r.x, r.w) }
			})
			.unzip();
		self.drag = Some((PaneDrag::new(at, starts, sizes, mins, pos), self.shown.clone()));
		ui.set_pointer_capture(grip);
		ui.add_class(grip, held_class);
		ui.add_class(host, held_class);
		true
	}

	/// Moves a held boundary and updates the pane and separator slots.
	pub fn move_to(
		&mut self,
		ui: &mut Document,
		pos: f32,
		tip: impl FnMut(&mut Document, usize, u32, u32),
	) -> bool {
		let Some((drag, _)) = &self.drag else {
			return false;
		};
		let Some(fractions) = drag.fractions(pos) else {
			return false;
		};
		self.draw(ui, fractions, tip);
		true
	}

	/// Releases the boundary and returns changed fractions, if any.
	pub fn release(
		&mut self,
		ui: &mut Document,
		host: NodeId,
		held_class: &str,
	) -> Option<Vec<f32>> {
		let (drag, before) = self.drag.take()?;
		ui.remove_class(host, held_class);
		if let Some(&grip) = self.grips.get(drag.index()) {
			ui.remove_class(grip, held_class);
		}
		(self.shown != before).then(|| self.shown.clone())
	}

	/// Restores the default; returns whether it changed and the default
	/// fractions.
	pub fn reset(
		&mut self,
		ui: &mut Document,
		tip: impl FnMut(&mut Document, usize, u32, u32),
	) -> Option<(bool, Vec<f32>)> {
		if self.drag.is_some() {
			return None;
		}
		let prop = self.prop.clone()?;
		let changed = self.shown != prop;
		self.draw(ui, prop.clone(), tip);
		Some((changed, prop))
	}

	fn draw(
		&mut self,
		ui: &mut Document,
		fractions: Vec<f32>,
		mut tip: impl FnMut(&mut Document, usize, u32, u32),
	) {
		for (&pane, &f) in self.panes.iter().zip(&fractions) {
			ui.style(pane).set(P::FlexGrow, f * 1000.0);
		}
		for (i, &grip) in self.grips.iter().enumerate() {
			let a = percentage(fractions[i]);
			let b = percentage(fractions[i + 1]);
			ui.set_attr(grip, "aria-valuenow", a.to_string());
			tip(ui, i, a, b);
		}
		self.shown = fractions;
	}
}

#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0..=100")]
fn percentage(f: f32) -> u32 {
	(f.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// A multi-pane boundary drag measured in window pixels at pointer press.
pub struct PaneDrag {
	at:     usize,
	starts: Vec<f32>,
	sizes:  Vec<f32>,
	mins:   Vec<f32>,
	offset: f32,
}

impl PaneDrag {
	/// Captures pane positions, lengths and minimums at a separator press.
	#[must_use]
	pub fn new(at: usize, starts: Vec<f32>, sizes: Vec<f32>, mins: Vec<f32>, pos: f32) -> Self {
		let offset = pos - (starts[at] + sizes[at]);
		Self { at, starts, sizes, mins, offset }
	}

	/// The separator index.
	#[must_use]
	pub const fn index(&self) -> usize {
		self.at
	}

	/// Fractions after moving the pointer, or `None` for a zero-sized split.
	#[must_use]
	pub fn fractions(&self, pos: f32) -> Option<Vec<f32>> {
		let sizes =
			resize_panes(&self.sizes, &self.mins, self.at, pos - self.offset - self.starts[self.at]);
		let total: f32 = sizes.iter().sum();
		(total > 0.0).then(|| sizes.into_iter().map(|size| size / total).collect())
	}
}

/// Moves one boundary in pane lengths, preserving the other panes and the
/// adjacent pair's total while respecting their minimum lengths.
pub fn resize_panes(sizes: &[f32], mins: &[f32], at: usize, want: f32) -> Vec<f32> {
	let mut out = sizes.to_vec();
	let pair = sizes[at] + sizes[at + 1];
	let (lo, hi) = (mins[at], pair - mins[at + 1]);
	let first = if lo > hi {
		let both = mins[at] + mins[at + 1];
		if both > 0.0 {
			pair * mins[at] / both
		} else {
			pair / 2.0
		}
	} else {
		want.clamp(lo, hi)
	};
	out[at] = first;
	out[at + 1] = pair - first;
	out
}

/// The fraction the grip may take in a split `size` px long with pane
/// minimums `min`: `f` clamped so both panes keep their minimum (the middle
/// when they cannot).
pub fn clamp_fraction(f: f32, size: f32, min: Vec2) -> f32 {
	if size <= 0.0 {
		return f.clamp(0.0, 1.0);
	}
	let lo = (min.x / size).clamp(0.0, 1.0);
	let hi = (1.0 - min.y / size).clamp(0.0, 1.0);
	if lo > hi {
		0.5_f32.clamp(hi, lo)
	} else {
		f.clamp(lo, hi)
	}
}

/// The split's start, length (window px) and own length (its px) along its
/// axis.
fn along(doc: &mut Document, root: NodeId, col: bool) -> (f32, f32, f32) {
	let r = doc.rect(root).raw();
	let z = doc.current_zoom(root);
	if col {
		(r.y, r.h, r.h / z)
	} else {
		(r.x, r.w, r.w / z)
	}
}

/// The private binding sites of a split's grip.
struct SplitDown;
struct SplitMove;
struct SplitUp;
struct SplitCancel;
struct SplitDbl;
struct SplitKeys;

/// What a mounted [`Split`] keeps: its handle and whether a drag is live.
pub struct SplitState {
	handle:   SplitHandle,
	dragging: bool,
	col:      bool,
	min:      Vec2,
	initial:  f32,
	reset:    f32,
}

/// Ends a grip drag: clears the held state and reports the new fraction.
fn split_end(doc: &mut Document, root: NodeId, handle: SplitHandle) {
	let dragging = doc
		.update_component::<Split<()>, _>(root, |_, s| std::mem::replace(&mut s.dragging, false))
		.unwrap_or(false);
	if !dragging {
		return;
	}
	doc.remove_class(handle.grip, "dragging");
	doc.remove_class(root, "resizing");
	doc.emit(handle.grip, SplitAction::Resize(handle.fraction(doc)));
}

impl Split<()> {
	/// The handle of a mounted retained split (its panes and grip), read
	/// without a DOM scan.
	pub fn handle(doc: &Document, root: NodeId) -> Option<SplitHandle> {
		doc.component_state::<Split<()>>(root)
			.map(|state| state.handle)
	}
}

impl RetainedComponent for Split<()> {
	type Action = SplitAction;
	type Props<'a> = Split<()>;
	type State = SplitState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("split", &SPLIT_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Split<()>) -> (NodeId, SplitState) {
		let root = doc.create(Tag::Div);
		doc.add_class(root, "sv");
		let col = props.axis == Axis::Column;
		doc.toggle_class(root, "col", col);
		let first = pane(doc, root);
		let grip = separator(doc, root);
		let second = pane(doc, root);
		doc.add_class(first, "a");
		doc.add_class(second, "b");
		doc.set_attr(grip, "tabindex", "0");
		doc.set_attr(grip, "aria-label", props.label.clone());
		doc.set_attr(grip, "title", aiden_i18n::tr!("split.reset", label = props.label.as_str()));
		doc.set_attr(grip, "aria-orientation", if col { "horizontal" } else { "vertical" });
		doc.set_attr(grip, "aria-valuemin", "0");
		doc.set_attr(grip, "aria-valuemax", "100");
		let dim = if col { P::MinHeight } else { P::MinWidth };
		doc.style(first).set(dim, props.min[0]);
		doc.style(second).set(dim, props.min[1]);
		doc.append(parent, root);
		let handle = SplitHandle { root, first, second, grip };
		handle.set_fraction(doc, props.fraction);
		doc.bind_event::<SplitDown, _>(grip, EventKind::PointerDown, move |doc, ev| {
			if ev.button != PointerButton::Primary {
				return;
			}
			doc.set_pointer_capture(grip);
			doc.add_class(grip, "dragging");
			doc.add_class(root, "resizing");
			doc.update_component::<Split<()>, _>(root, |_, s| s.dragging = true);
			ev.prevent();
		});
		doc.bind_event::<SplitMove, _>(grip, EventKind::PointerMove, move |doc, ev| {
			let Some(state) = doc.component_state::<Self>(root).filter(|s| s.dragging) else {
				return;
			};
			let (col, min) = (state.col, state.min);
			let (start, size, own) = along(doc, root, col);
			let at = if col { ev.y } else { ev.x };
			handle.set_fraction(doc, clamp_fraction((at - start) / size.max(1.0), own, min));
		});
		doc.bind_event::<SplitUp, _>(grip, EventKind::PointerUp, move |doc, _| {
			split_end(doc, root, handle);
		});
		doc.bind_event::<SplitCancel, _>(grip, EventKind::PointerCancel, move |doc, _| {
			split_end(doc, root, handle);
		});
		doc.bind_event::<SplitDbl, _>(grip, EventKind::DblClick, move |doc, ev| {
			ev.prevent();
			let Some(state) = doc.component_state::<Self>(root) else {
				return;
			};
			let (col, min, reset) = (state.col, state.min, state.reset);
			let (.., own) = along(doc, root, col);
			let f = clamp_fraction(reset, own, min);
			handle.set_fraction(doc, f);
			doc.emit(grip, SplitAction::Resize(f));
		});
		doc.bind_event::<SplitKeys, _>(grip, EventKind::KeyDown, move |doc, ev| {
			if ev.mods.primary || ev.mods.secondary || ev.mods.alt {
				return;
			}
			let Some(state) = doc.component_state::<Self>(root) else {
				return;
			};
			let (col, min, default) = (state.col, state.min, state.reset);
			let step = if ev.mods.shift { 0.1 } else { 0.02 };
			let f = handle.fraction(doc);
			let next = match (ev.key, col) {
				(Some(Key::Left), false) | (Some(Key::Up), true) => f - step,
				(Some(Key::Right), false) | (Some(Key::Down), true) => f + step,
				(Some(Key::Home), _) => 0.0,
				(Some(Key::End), _) => 1.0,
				(Some(Key::Enter), _) => default,
				_ => return,
			};
			ev.prevent();
			ev.stop();
			let (.., own) = along(doc, root, col);
			let f = clamp_fraction(next, own, min);
			handle.set_fraction(doc, f);
			doc.emit(grip, SplitAction::Resize(f));
		});
		(root, SplitState {
			handle,
			dragging: false,
			col,
			min: props.min,
			initial: props.fraction,
			reset: props.default.unwrap_or(props.fraction),
		})
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut SplitState, props: Split<()>) {
		let col = props.axis == Axis::Column;
		doc.toggle_class(root, "col", col);
		let (dim, other) = if col {
			(P::MinHeight, P::MinWidth)
		} else {
			(P::MinWidth, P::MinHeight)
		};
		for (i, pane) in [state.handle.first, state.handle.second]
			.into_iter()
			.enumerate()
		{
			if col != state.col {
				doc.style(pane).clear(other);
			}
			doc.style(pane).set(dim, props.min[i]);
		}
		state.col = col;
		state.min = props.min;
		state.reset = props.default.unwrap_or(state.initial);
		let grip = state.handle.grip;
		doc.set_attr(grip, "aria-orientation", if col { "horizontal" } else { "vertical" });
		doc.set_attr(grip, "aria-label", props.label.clone());
		doc.set_attr(grip, "title", aiden_i18n::tr!("split.reset", label = props.label.as_str()));
		if !state.dragging {
			state.handle.set_fraction(doc, props.fraction);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{Vec2, clamp_fraction};

	#[test]
	fn fraction_keeps_both_minimums() {
		assert!((clamp_fraction(0.05, 1000.0, Vec2::new(120.0, 80.0)) - 0.12).abs() < 1e-6);
		assert!((clamp_fraction(0.99, 1000.0, Vec2::new(120.0, 80.0)) - 0.92).abs() < 1e-6);
		assert!((clamp_fraction(0.4, 1000.0, Vec2::new(120.0, 80.0)) - 0.4).abs() < 1e-6);
		// Too small for both: the middle of what is left.
		let f = clamp_fraction(0.9, 150.0, Vec2::new(100.0, 100.0));
		assert!((f - 0.5).abs() < 1e-6, "{f}");
	}
}
