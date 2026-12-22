//! CSS-described snapshot transitions.
//!
//! An element's `-aiden-snapshot-transition`, `-aiden-snapshot-duration`
//! and `-aiden-snapshot-target` choose how its retained capture
//! ([`aiden_ui::snapshot`]) plays out over the document once the element
//! is gone ([`DocumentTransitions::transition_subtree`],
//! [`DocumentTransitions::transition_subtree_then`]).
//!
//! Retained snapshots also play
//! explicitly ([`DocumentTransitions::play_snapshot`]) on the document clock:
//! freeze and seek move them as they move CSS animations, and reduced motion
//! substitutes a fade of at most 150ms.
//!
//! Playing overlays draw after the document's scene, inside its window
//! corners; documents with nothing playing pay one empty-list test per frame.

use std::{
	cell::Cell,
	fmt::{self, Display, Formatter},
	rc::Rc,
	sync::OnceLock,
};

use aiden_ui::{
	Document, ElementExtension, ExtensionDesc, ExtensionId, NodeId,
	css::{
		self, Absolutize, Invalidation, Length, NativeValue, PResult, Parser, Property, PropertyDesc,
		Syntax, Value,
	},
	gfx, register_extension,
	snapshot::{Snapshot, SnapshotError, SnapshotStatus, WeakSnapshot},
};

use crate::grammar;

/// Direction in which a wipe removes pixels from the outgoing snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
	/// Reveal from right to left.
	Left,
	/// Reveal from left to right.
	Right,
	/// Reveal from bottom to top.
	Up,
	/// Reveal from top to bottom.
	Down,
}

/// Transitions built from a retained subtree, with no source-node dependency.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SnapshotTransition {
	/// Crossfade over the replacement.
	Fade,
	/// Fade while applying up to `sigma` CSS pixels of Gaussian blur.
	Blur {
		/// Maximum Gaussian sigma in CSS pixels.
		sigma: f32,
	},
	/// A hard directional reveal of replacement content.
	Wipe {
		/// Direction in which the reveal advances.
		direction: Direction,
	},
	/// A curved contraction from the source toward a scene-local target rect.
	Genie {
		/// Destination in the same coordinates as the drawn snapshot rect.
		target: gfx::Rect,
	},
	/// Deterministic spatial alpha erosion.
	Dissolve {
		/// Stable noise-pattern seed.
		seed: u32,
	},
	/// Expanding, blurring spatial erosion.
	Poof {
		/// Stable noise-pattern seed.
		seed:   u32,
		/// Fractional scale gain over the transition.
		spread: f32,
		/// Maximum Gaussian sigma in CSS pixels.
		blur:   f32,
	},
}

fn wipe_rect(rect: gfx::Rect, direction: Direction, t: f32) -> gfx::Rect {
	match direction {
		Direction::Right => gfx::Rect::new(rect.x + rect.w * t, rect.y, rect.w * (1.0 - t), rect.h),
		Direction::Left => gfx::Rect::new(rect.x, rect.y, rect.w * (1.0 - t), rect.h),
		Direction::Down => gfx::Rect::new(rect.x, rect.y + rect.h * t, rect.w, rect.h * (1.0 - t)),
		Direction::Up => gfx::Rect::new(rect.x, rect.y, rect.w, rect.h * (1.0 - t)),
	}
}

/// Draws an outgoing snapshot over replacement content. Progress 0 is
/// intact, 1 is absent; reduced motion uses a fade without travel/blur.
///
/// `Genie::target` is in the same scene coordinates as `rect`. False unless
/// the snapshot is ready.
pub fn draw_transition(
	snapshot: &Snapshot,
	scene: &mut gfx::Scene,
	rect: gfx::Rect,
	transition: SnapshotTransition,
	progress: f32,
	reduced_motion: bool,
) -> bool {
	if snapshot.status() != SnapshotStatus::Ready {
		return false;
	}
	let t = progress.clamp(0.0, 1.0);
	if t >= 1.0 {
		return true;
	}
	let transition = if reduced_motion {
		SnapshotTransition::Fade
	} else {
		transition
	};
	let mut layer = gfx::Layer::new(rect);
	let mut clip = None;
	match transition {
		SnapshotTransition::Fade => layer.opacity = 1.0 - t,
		SnapshotTransition::Blur { sigma } => {
			layer.opacity = 1.0 - t;
			layer.filters.push(gfx::Filter::Blur(sigma.max(0.0) * t));
		},
		SnapshotTransition::Wipe { direction } => clip = Some(wipe_rect(rect, direction, t)),
		SnapshotTransition::Genie { target } => {
			layer
				.filters
				.push(crate::gpu::snapshot_warp(t, target, 0.35));
			layer.opacity = 1.0 - t * t;
		},
		SnapshotTransition::Dissolve { seed } => {
			layer.filters.push(crate::gpu::dissolve(t, seed));
		},
		SnapshotTransition::Poof { seed, spread, blur } => {
			layer.filters.push(crate::gpu::dissolve(t, seed));
			layer.filters.push(gfx::Filter::Blur(blur.max(0.0) * t));
			layer.opacity = 1.0 - t;
			let center = rect.center().extend(0.0);
			let scale = (1.0 + spread * t).max(0.01);
			layer.transform = aiden_math::Mat4::from_translation(center)
				* aiden_math::Mat4::from_scale(aiden_math::Vec3::new(scale, scale, 1.0))
				* aiden_math::Mat4::from_translation(-center);
		},
	}
	if let Some(clip) = clip {
		scene.push_clip(clip, gfx::Radii::ZERO);
	}
	scene.push_layer(layer);
	snapshot.draw(scene, rect, 1.0);
	scene.pop_layer();
	if clip.is_some() {
		scene.pop_clip();
	}
	true
}

/// Exact premultiplied crossfade (optionally blurred) from `snapshot` to
/// `next`, isolated so translucent pixels never double the backdrop. False
/// unless both are ready.
pub fn draw_replacement(
	snapshot: &Snapshot,
	next: &Snapshot,
	scene: &mut gfx::Scene,
	rect: gfx::Rect,
	progress: f32,
	blur: f32,
	reduced_motion: bool,
) -> bool {
	if snapshot.status() != SnapshotStatus::Ready || next.status() != SnapshotStatus::Ready {
		return false;
	}
	let t = progress.clamp(0.0, 1.0);
	let sigma = if reduced_motion { 0.0 } else { blur.max(0.0) };
	scene.push_layer(gfx::Layer::new(rect.outset(sigma * 3.0)));
	for (snapshot, weight, amount) in [(snapshot, 1.0 - t, t), (next, t, 1.0 - t)] {
		let mut layer = gfx::Layer::new(rect);
		layer.opacity = weight;
		layer.blend = gfx::BlendMode::Plus;
		if sigma > 0.0 {
			layer.filters.push(gfx::Filter::Blur(sigma * amount));
		}
		scene.push_layer(layer);
		snapshot.draw(scene, rect, 1.0);
		scene.pop_layer();
	}
	scene.pop_layer();
	true
}

/// Observable lifetime of an automatically composited snapshot transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackStatus {
	/// Still compositing on the document clock.
	Playing,
	/// Reached its duration and released the playback's image ownership.
	Finished,
	/// Explicitly cancelled or its snapshot was released.
	Cancelled,
}

#[derive(Debug)]
struct Playback {
	status:   Cell<PlaybackStatus>,
	/// What plays, to notice its release without owning it.
	snapshot: WeakSnapshot,
}

/// Cancellation/inspection handle. Dropping it does not interrupt playback.
#[derive(Clone, Debug)]
pub struct SnapshotPlayback(Rc<Playback>);

impl SnapshotPlayback {
	/// Whether the document is still compositing the transition.
	pub fn active(&self) -> bool {
		self.status() == PlaybackStatus::Playing
	}

	/// Current completion or cancellation state; releasing the snapshot
	/// cancels it.
	pub fn status(&self) -> PlaybackStatus {
		let playback = &*self.0;
		if playback.status.get() == PlaybackStatus::Playing
			&& playback
				.snapshot
				.upgrade()
				.is_none_or(|snapshot| snapshot.status() != SnapshotStatus::Ready)
		{
			playback.status.set(PlaybackStatus::Cancelled);
		}
		playback.status.get()
	}

	/// Stops the overlay at the next paint without changing the new DOM.
	pub fn cancel(&self) {
		if self.active() {
			self.0.status.set(PlaybackStatus::Cancelled);
		}
	}
}

#[derive(Debug)]
struct Playing {
	snapshot:    Snapshot,
	transition:  SnapshotTransition,
	start:       f64,
	duration:    f64,
	after_frame: u64,
	handle:      SnapshotPlayback,
}

impl Playing {
	fn progress(&self, now: f64, reduced_motion: bool) -> f32 {
		let duration = if reduced_motion {
			self.duration.min(150.0)
		} else {
			self.duration
		};
		if duration > 0.0 {
			((now - self.start) / duration).clamp(0.0, 1.0) as f32
		} else {
			1.0
		}
	}
}

/// `-aiden-snapshot-target`: `x y width height`, the size nonnegative;
/// percentages resolve against the viewport when the transition starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Target(pub [Length; 4]);

impl Display for Target {
	fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
		let [x, y, w, h] = &self.0;
		write!(f, "{x} {y} {w} {h}")
	}
}

impl css::Native for Target {
	fn interpolate(&self, other: &Self, t: f32) -> Option<Self> {
		Some(Self(std::array::from_fn(|i| css::lerp_length(&self.0[i], &other.0[i], t))))
	}

	fn absolutize(&mut self, cx: &mut dyn Absolutize) {
		for length in &mut self.0 {
			cx.length(length);
		}
	}
}

/// The transition keywords, `none` first.
const TRANSITIONS: &[&str] =
	&["none", "fade", "blur", "wipe-left", "wipe-right", "wipe-up", "wipe-down", "genie", "poof"];

/// `-aiden-snapshot-transition`, registered by [`crate::Effects`].
static TRANSITION: OnceLock<Property> = OnceLock::new();
/// `-aiden-snapshot-duration`, registered by [`crate::Effects`].
static DURATION: OnceLock<Property> = OnceLock::new();
/// `-aiden-snapshot-target`, registered by [`crate::Effects`].
static TARGET: OnceLock<Property> = OnceLock::new();
/// The transitions extension, registered by [`crate::Effects`].
static EXTENSION: OnceLock<ExtensionId> = OnceLock::new();

/// `-aiden-snapshot-transition` (registered by [`crate::Effects`]).
pub fn transition() -> Property {
	*TRANSITION
		.get()
		.expect("`aiden_effects::Effects` registers `-aiden-snapshot-transition`")
}

/// `-aiden-snapshot-duration` (registered by [`crate::Effects`]).
pub fn duration() -> Property {
	*DURATION
		.get()
		.expect("`aiden_effects::Effects` registers `-aiden-snapshot-duration`")
}

/// `-aiden-snapshot-target` (registered by [`crate::Effects`]).
pub fn target() -> Property {
	*TARGET
		.get()
		.expect("`aiden_effects::Effects` registers `-aiden-snapshot-target`")
}

fn extension() -> ExtensionId {
	*EXTENSION
		.get()
		.expect("`aiden_effects::Effects` registers the snapshot transitions")
}

fn parse_duration(input: &mut Parser<'_>) -> PResult<Value> {
	Ok(Value::Time(grammar::time(input, false)?))
}

fn parse_target(input: &mut Parser<'_>) -> PResult<Value> {
	Ok(Value::Native(NativeValue::new(Target(grammar::rect(input)?))))
}

/// Registers the snapshot longhands and the transitions extension.
pub(crate) fn register() {
	let properties = [
		(&TRANSITION, PropertyDesc {
			name:         "-aiden-snapshot-transition",
			syntax:       Syntax::Ident(TRANSITIONS),
			initial:      "none",
			inherited:    false,
			animatable:   false,
			invalidation: Invalidation::Paint,
		}),
		(&DURATION, PropertyDesc {
			name:         "-aiden-snapshot-duration",
			syntax:       Syntax::Native { parse: parse_duration, interpolate: None },
			initial:      "300ms",
			inherited:    false,
			animatable:   true,
			invalidation: Invalidation::Paint,
		}),
		(&TARGET, PropertyDesc {
			name:         "-aiden-snapshot-target",
			syntax:       Syntax::Native { parse: parse_target, interpolate: None },
			initial:      "0 0 0 0",
			inherited:    false,
			animatable:   true,
			invalidation: Invalidation::Paint,
		}),
	];
	for (slot, desc) in properties {
		if slot.set(css::register_property(desc)).is_err() {
			unreachable!("`Effects` registers once");
		}
	}
	let id = register_extension(ExtensionDesc {
		name:       "snapshot-transitions",
		properties: Vec::new(),
		paints:     None,
		transforms: None,
		prepare:    None,
		finish:     None,
		create:     |_| -> Box<dyn ElementExtension> { Box::new(Transitions::default()) },
	});
	if EXTENSION.set(id).is_err() {
		unreachable!("`Effects` registers once");
	}
}

/// Resolves a CSS-described exit at the capture boundary, after restyle/layout.
fn css_transition(doc: &Document, node: NodeId) -> Option<(SnapshotTransition, f64)> {
	if !doc.contains(node) {
		return None;
	}
	let style = &doc.node(node).style().computed;
	let Value::Ident(kind) = style.get(transition()) else {
		return None;
	};
	let transition = match *kind {
		"fade" => SnapshotTransition::Fade,
		"blur" => SnapshotTransition::Blur { sigma: 12.0 },
		"wipe-left" => SnapshotTransition::Wipe { direction: Direction::Left },
		"wipe-right" => SnapshotTransition::Wipe { direction: Direction::Right },
		"wipe-up" => SnapshotTransition::Wipe { direction: Direction::Up },
		"wipe-down" => SnapshotTransition::Wipe { direction: Direction::Down },
		"poof" => SnapshotTransition::Poof { seed: 0, spread: 0.2, blur: 6.0 },
		"genie" => {
			let target = if let Some(Target([x, y, w, h])) = style.get(target()).native::<Target>() {
				let cx = style.length_context(doc.viewport.w);
				let cy = style.length_context(doc.viewport.h);
				gfx::Rect::new(
					x.resolve(&cx),
					y.resolve(&cy),
					w.resolve(&cx).max(0.0),
					h.resolve(&cy).max(0.0),
				)
			} else {
				gfx::Rect::default()
			};
			SnapshotTransition::Genie { target }
		},
		_ => return None,
	};
	let duration = match style.get(duration()) {
		Value::Time(seconds) => f64::from(*seconds) * 1000.0,
		_ => 300.0,
	};
	Some((transition, duration))
}

/// A document's transition requests and playing snapshots.
#[derive(Debug, Default)]
struct Transitions {
	/// CSS transition requests whose capture the next scene completes.
	requests: Vec<(WeakSnapshot, NodeId)>,
	/// The playback CSS selected for each capture, while it lives.
	selected: Vec<(WeakSnapshot, SnapshotPlayback)>,
	playing:  Vec<Playing>,
}

impl Transitions {
	fn play(
		&mut self,
		doc: &mut Document,
		snapshot: Snapshot,
		transition: SnapshotTransition,
		duration_ms: f64,
	) -> Result<SnapshotPlayback, SnapshotError> {
		if snapshot.status() != SnapshotStatus::Ready {
			return Err(SnapshotError::NotReady);
		}
		let handle = SnapshotPlayback(Rc::new(Playback {
			status:   Cell::new(PlaybackStatus::Playing),
			snapshot: snapshot.downgrade(),
		}));
		let duration = if duration_ms.is_finite() {
			duration_ms.max(0.0)
		} else {
			0.0
		};
		let duration = if doc.reduced_motion {
			duration.min(150.0)
		} else {
			duration
		};
		self.playing.push(Playing {
			snapshot,
			transition,
			start: doc.now,
			duration,
			after_frame: doc.painted_frames(),
			handle: handle.clone(),
		});
		doc.request_scene();
		Ok(handle)
	}

	/// Releases completed overlays even when the driver is not painting;
	/// whether any went.
	fn retire(&mut self, now: f64, reduced_motion: bool) -> bool {
		let count = self.playing.len();
		self.playing.retain(|playing| {
			if !playing.handle.active() {
				return false;
			}
			if playing.snapshot.status() != SnapshotStatus::Ready {
				playing.handle.cancel();
				return false;
			}
			if playing.progress(now, reduced_motion) >= 1.0 {
				playing.handle.0.status.set(PlaybackStatus::Finished);
				return false;
			}
			true
		});
		count != self.playing.len()
	}

	/// Retires finished overlays and keeps the scene current while any plays.
	fn advance(&mut self, doc: &mut Document) {
		let retired = self.retire(doc.now, doc.reduced_motion);
		if retired || !self.playing.is_empty() {
			doc.request_scene();
		}
	}
}

impl ElementExtension for Transitions {
	fn tick(&mut self, doc: &mut Document) {
		self.advance(doc);
	}

	fn seek(&mut self, doc: &mut Document, ms: f64) {
		for playing in &mut self.playing {
			playing.start = doc.now - ms.max(0.0);
		}
		self.advance(doc);
	}

	fn active(&self, _doc: &Document) -> bool {
		!self.playing.is_empty()
	}

	/// Plays the transitions CSS selected for this scene's completed
	/// captures, then composites every playing exit.
	fn end_scene(&mut self, doc: &mut Document, scene: &mut gfx::Scene) {
		self.advance(doc);
		if !self.requests.is_empty() {
			for (weak, node) in std::mem::take(&mut self.requests) {
				let Some(snapshot) = weak.upgrade() else {
					continue;
				};
				match snapshot.status() {
					SnapshotStatus::Pending => self.requests.push((weak, node)),
					SnapshotStatus::Ready => {
						let Some((transition, duration)) = css_transition(doc, node) else {
							continue;
						};
						if let Ok(playback) = self.play(doc, snapshot, transition, duration) {
							self.selected.push((weak, playback));
						}
					},
					SnapshotStatus::Failed(_) | SnapshotStatus::Released => {},
				}
			}
		}
		if !self.selected.is_empty() {
			self.selected.retain(|(weak, _)| weak.upgrade().is_some());
		}
		if self.playing.is_empty() {
			return;
		}
		let corners = doc.window_corners().map(|c| c.shape(doc.viewport));
		if let Some((rect, radii)) = corners {
			scene.push_clip(rect, radii);
		}
		let frame = doc.painted_frames();
		for playing in &self.playing {
			// The capture frame still contains the source DOM. Its callback will
			// mutate that DOM before the following frame; do not double it here.
			if frame <= playing.after_frame {
				continue;
			}
			let t = playing.progress(doc.now, doc.reduced_motion);
			if let Some(info) = playing.snapshot.info() {
				draw_transition(
					&playing.snapshot,
					scene,
					info.viewport_bounds,
					playing.transition,
					t,
					doc.reduced_motion,
				);
			}
		}
		if corners.is_some() {
			scene.pop_clip();
		}
	}
}

impl Drop for Transitions {
	fn drop(&mut self) {
		for playing in &self.playing {
			playing.handle.cancel();
		}
	}
}

/// Snapshot transitions on a [`Document`].
pub trait DocumentTransitions {
	/// Captures `node` and plays the transition described by its computed
	/// `-aiden-snapshot-transition`, `-aiden-snapshot-duration` and
	/// `-aiden-snapshot-target` at capture time. Target coordinates are
	/// viewport CSS pixels; percentages resolve against the viewport.
	/// Keep the source unchanged until ready, then mutate/remove it. The
	/// callback form ([`Self::transition_subtree_then`]) sequences
	/// that boundary without visual Rust parameters.
	fn transition_subtree(&mut self, node: NodeId) -> Snapshot;

	/// Runs `then` after capturing the source and selecting its CSS-described
	/// transition ([`DocumentTransitions::snapshot_playback`] has it then).
	/// Remove/change the source here; no painter or Rust visual effect
	/// configuration is needed. Releasing the handle cancels the callback.
	fn transition_subtree_then(
		&mut self,
		node: NodeId,
		then: impl FnOnce(&mut Document, Snapshot) + 'static,
	) -> Snapshot;

	/// Plays an outgoing retained subtree over the document in its original
	/// viewport rectangle. Duration is document milliseconds; freeze and seek
	/// use the same clock as CSS animations. Reduced motion substitutes a
	/// fade capped at 150ms. Other plays remain independent and cancellable.
	fn play_snapshot(
		&mut self,
		snapshot: Snapshot,
		transition: SnapshotTransition,
		duration_ms: f64,
	) -> Result<SnapshotPlayback, SnapshotError>;

	/// Playback selected by `-aiden-snapshot-transition` for a
	/// [`Self::transition_subtree`] capture once it completed; `none` (or a
	/// capture that failed) produces none.
	fn snapshot_playback(&self, snapshot: &Snapshot) -> Option<SnapshotPlayback>;
}

impl DocumentTransitions for Document {
	fn transition_subtree(&mut self, node: NodeId) -> Snapshot {
		let snapshot = self.capture_subtree(node);
		if snapshot.status() == SnapshotStatus::Pending {
			let weak = snapshot.downgrade();
			self.with_extension(extension(), |transitions: &mut Transitions, _| {
				transitions.requests.push((weak, node));
			});
		}
		snapshot
	}

	fn transition_subtree_then(
		&mut self,
		node: NodeId,
		then: impl FnOnce(&mut Document, Snapshot) + 'static,
	) -> Snapshot {
		let snapshot = self.transition_subtree(node);
		self.then_captured(snapshot.clone(), then);
		snapshot
	}

	fn play_snapshot(
		&mut self,
		snapshot: Snapshot,
		transition: SnapshotTransition,
		duration_ms: f64,
	) -> Result<SnapshotPlayback, SnapshotError> {
		self
			.with_extension(extension(), |transitions: &mut Transitions, doc| {
				transitions.play(doc, snapshot, transition, duration_ms)
			})
			.unwrap_or(Err(SnapshotError::NotReady))
	}

	fn snapshot_playback(&self, snapshot: &Snapshot) -> Option<SnapshotPlayback> {
		let transitions = self.extension::<Transitions>(extension())?;
		transitions
			.selected
			.iter()
			.find(|(weak, _)| weak.upgrade().is_some_and(|s| s.ptr_eq(snapshot)))
			.map(|(_, playback)| playback.clone())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn directional_wipes_preserve_the_opposite_edge() {
		let rect = gfx::Rect::new(10.0, 20.0, 80.0, 60.0);
		assert_eq!(wipe_rect(rect, Direction::Right, 0.25), gfx::Rect::new(30.0, 20.0, 60.0, 60.0));
		assert_eq!(wipe_rect(rect, Direction::Up, 0.25), gfx::Rect::new(10.0, 20.0, 80.0, 45.0));
		assert_eq!(wipe_rect(rect, Direction::Down, 1.0).h, 0.0);
	}
}
