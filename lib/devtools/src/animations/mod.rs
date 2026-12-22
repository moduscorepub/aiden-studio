//! Animations: the agent side (model, requests, state).
//!
//! While the Animations drawer is open the agent records every effect the
//! inspected document runs — CSS transitions, `@keyframes` animations,
//! `animate()` animations ([`aiden_ui::Document::animations`]) — into
//! groups the way Chrome does: an effect starting within [`GROUP_GAP`] ms
//! of the previous one joins its group, so a hover's transitions, a
//! palette's entrance or a staggered list read as one. The latest
//! [`GROUPS`] groups are kept, finished transitions included (the document
//! keeps them while the drawer is open, so they replay). Times republish at
//! most every [`LIVE_MS`] ms while anything runs; a new effect, a request
//! or a finish republishes at once.
//!
//! Requests pause or play everything, a group, scrub a group (which pauses
//! it), replay it, and slow the inspected timeline to 25% or 10%
//! ([`Driver::timeline`](aiden_window::Driver::timeline)). [`detach`]
//! puts the speed back and resumes what the agent paused.

pub mod view;

use aiden_hash::{HashMap, HashSet};
use aiden_ui::{
	Document, NodeId,
	anim::{AnimControl, AnimId, AnimInfo, AnimKind, AnimPlayState, Direction, Fill},
	css::TimingFunction,
};
use aiden_window::Timeline;

use crate::{agent::Cx, link::DrawerTab, node};

/// An effect starting at most this many ms after the previous one joins
/// its group.
pub const GROUP_GAP: f64 = 50.0;

/// Groups kept (the oldest go first).
pub const GROUPS: usize = 100;

/// Live times republish at most this often (ms): 20 Hz.
pub const LIVE_MS: f64 = 50.0;

/// Iterations an infinite effect shows on the timeline.
const SHOWN_ITERATIONS: f64 = 3.0;

/// The inspected timeline's playback speed.
#[derive(
	Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Speed {
	/// Real time.
	#[default]
	Normal,
	/// A quarter of real time.
	Quarter,
	/// A tenth of real time.
	Tenth,
}

impl Speed {
	/// Every speed, fastest first.
	pub const ALL: [Self; 3] = [Self::Normal, Self::Quarter, Self::Tenth];

	/// Multiplier of real time.
	pub const fn rate(self) -> f64 {
		match self {
			Self::Normal => 1.0,
			Self::Quarter => 0.25,
			Self::Tenth => 0.1,
		}
	}

	/// The speed's percentage as shown in the controls.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Normal => aiden_i18n::tr!("inspect.animations.speed_normal"),
			Self::Quarter => aiden_i18n::tr!("inspect.animations.speed_quarter"),
			Self::Tenth => aiden_i18n::tr!("inspect.animations.speed_tenth"),
		}
	}

	/// Stable identifier for the speed control's options.
	pub(crate) const fn key(self) -> &'static str {
		match self {
			Self::Normal => "100%",
			Self::Quarter => "25%",
			Self::Tenth => "10%",
		}
	}
}

/// What the Animations panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:  u64,
	/// Recorded groups, oldest first.
	pub groups:   Vec<Group>,
	/// The group the timeline shows.
	pub selected: Option<u64>,
	/// Pause all is on: every animation, and every new one, is paused.
	pub paused:   bool,
	/// The inspected timeline's speed.
	pub speed:    Speed,
}

impl Model {
	/// Group `id`.
	pub fn group(&self, id: u64) -> Option<&Group> {
		self.groups.iter().find(|g| g.id == id)
	}

	/// The group the timeline shows.
	pub fn shown(&self) -> Option<&Group> {
		self.group(self.selected?)
	}
}

/// Effects that started together.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Group {
	/// Stable id (requests name groups by it).
	pub id:       u64,
	/// Document time (ms) its first effect started at.
	pub start:    f64,
	/// Its effects, by start then creation.
	pub effects:  Vec<Effect>,
	/// The time the timeline spans (ms from `start`): the latest end, with
	/// infinite effects shown for [`SHOWN_ITERATIONS`] iterations.
	pub span:     f64,
	/// The playhead (ms from `start`).
	pub time:     f64,
	/// Some effect still advances.
	pub running:  bool,
	/// Nothing advances and some effect is paused.
	pub paused:   bool,
	/// Some effect repeats forever.
	pub infinite: bool,
}

/// What started an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Kind {
	/// A CSS transition.
	Transition,
	/// A CSS `@keyframes` animation.
	Css,
	/// An `animate()` animation.
	Waapi,
}

impl Kind {
	/// How the panel names the kind.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Transition => aiden_i18n::tr!("inspect.animations.css_transition"),
			Self::Css => aiden_i18n::tr!("inspect.animations.css_animation"),
			Self::Waapi => aiden_i18n::tr!("inspect.animations.web_animation"),
		}
	}

	/// The `data-kind` value styling its bar.
	pub const fn key(self) -> &'static str {
		match self {
			Self::Transition => "transition",
			Self::Css => "css",
			Self::Waapi => "waapi",
		}
	}
}

/// Where an effect stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Play {
	/// Advancing (its delay included).
	Running,
	/// Paused.
	Paused,
	/// Past its end.
	Finished,
	/// No longer on its element (removed, canceled, or its element left).
	Gone,
}

/// One effect of a [`Group`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Effect {
	/// Its id in the inspected document.
	pub id:         AnimId,
	/// The animated element.
	pub node:       NodeId,
	/// `div.card` (as the element was when the effect started).
	pub label:      String,
	/// What started it.
	pub kind:       Kind,
	/// The transitioned property, the animation's name, or `animate()`.
	pub name:       String,
	/// Start relative to the group's (ms).
	pub offset:     f64,
	/// Start delay (ms).
	pub delay:      f64,
	/// One iteration (ms).
	pub duration:   f64,
	/// Iteration count (infinite for `infinite`).
	pub iterations: f64,
	/// Playback direction.
	pub direction:  Direction,
	/// Fill mode.
	pub fill:       Fill,
	/// The easing (its `Display` is the CSS text).
	pub easing:     TimingFunction,
	/// The animated longhands.
	pub properties: Vec<String>,
	/// Current time (ms, delay included).
	pub current:    f64,
	/// Where it stands.
	pub play:       Play,
}

impl Effect {
	/// Local time it ends at (delay included; infinite for infinite
	/// iterations).
	pub fn end(&self) -> f64 {
		self.delay + self.duration * self.iterations
	}

	/// The active time the timeline shows: every iteration, or
	/// [`SHOWN_ITERATIONS`] of an infinite effect.
	pub fn shown_active(&self) -> f64 {
		self.duration * self.shown_iterations()
	}

	/// Iterations the timeline shows.
	pub const fn shown_iterations(&self) -> f64 {
		if self.iterations.is_finite() {
			self.iterations
		} else {
			SHOWN_ITERATIONS
		}
	}

	/// An effect first seen as `info`, `offset` ms into its group.
	fn new(doc: &Document, info: &AnimInfo, offset: f64) -> Self {
		let (kind, name) = match &info.kind {
			AnimKind::Transition { property } => (Kind::Transition, property.name().to_owned()),
			AnimKind::Css { name } => (Kind::Css, name.clone()),
			AnimKind::Waapi => (Kind::Waapi, String::from("animate()")),
		};
		let mut effect = Self {
			id: info.id,
			node: info.node,
			label: node::describe(doc, info.node),
			kind,
			name,
			offset,
			delay: 0.0,
			duration: 0.0,
			iterations: 1.0,
			direction: Direction::Normal,
			fill: Fill::None,
			easing: TimingFunction::Linear,
			properties: Vec::new(),
			current: 0.0,
			play: Play::Running,
		};
		effect.update(info);
		effect
	}

	/// Brings it in line with `info`; returns whether anything changed.
	fn update(&mut self, info: &AnimInfo) -> bool {
		let play = match info.state {
			AnimPlayState::Running => Play::Running,
			AnimPlayState::Paused => Play::Paused,
			AnimPlayState::Finished => Play::Finished,
		};
		let timing = &info.timing;
		let easing = info.easing;
		let changed = self.current != info.current
			|| self.play != play
			|| self.delay != timing.delay
			|| self.duration != timing.duration
			|| self.iterations != timing.iterations
			|| self.direction != timing.direction
			|| self.fill != timing.fill
			|| self.easing != easing
			|| self.properties.len() != info.properties.len();
		if changed {
			self.current = info.current;
			self.play = play;
			self.delay = timing.delay;
			self.duration = timing.duration;
			self.iterations = timing.iterations;
			self.direction = timing.direction;
			self.fill = timing.fill;
			self.easing = easing;
			self.properties = info
				.properties
				.iter()
				.map(|p| p.name().to_owned())
				.collect();
		}
		changed
	}
}

impl Group {
	/// Recomputes span, playhead and play state from the effects; returns
	/// whether they changed.
	fn summarize(&mut self) -> bool {
		let mut span: f64 = 1.0;
		let mut time: f64 = 0.0;
		let (mut running, mut paused, mut infinite) = (false, false, false);
		for e in &self.effects {
			span = span.max(e.offset + e.delay + e.shown_active());
			time = time.max(e.offset + e.current);
			running |= e.play == Play::Running;
			paused |= e.play == Play::Paused;
			infinite |= !e.iterations.is_finite();
		}
		let paused = paused && !running;
		let changed = (span, time, running, paused, infinite)
			!= (self.span, self.time, self.running, self.paused, self.infinite);
		(self.span, self.time, self.running, self.paused, self.infinite) =
			(span, time, running, paused, infinite);
		changed
	}

	/// The latest start among its effects (document ms).
	fn latest_start(&self) -> f64 {
		self
			.effects
			.iter()
			.map(|e| self.start + e.offset)
			.fold(self.start, f64::max)
	}
}

/// What the Animations panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Forgets every recorded group (effects running now are not recorded
	/// again).
	Clear,
	/// Pauses every animation in the document, and every new one, or plays
	/// what that paused.
	PauseAll(bool),
	/// Sets the inspected timeline's speed.
	Speed(Speed),
	/// Shows a group in the timeline, or none.
	Select(Option<u64>),
	/// Pauses a group's effects, or plays them on from the playhead (from
	/// the start once it reached the end).
	Pause {
		/// The group.
		group: u64,
		/// Pause (else play).
		on:    bool,
	},
	/// Scrubs a group to `time` ms from its start, pausing it.
	Seek {
		/// The group.
		group: u64,
		/// The playhead's new time.
		time:  f64,
	},
	/// Plays a group again from its start.
	Replay(u64),
}

/// The agent's Animations state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// Recorded effects → their group.
	owner:   HashMap<AnimId, u64>,
	/// Effects [`Request::Clear`] dropped while they were still on the
	/// document: not recorded again.
	cleared: HashSet<AnimId>,
	/// Effects the agent paused (resumed by [`detach`]).
	held:    HashSet<AnimId>,
	/// The last group id issued.
	next:    u64,
	/// The drawer showed the panel at the last publish.
	open:    bool,
	/// Effects ever started and elements animating, at the last publish
	/// ([`aiden_ui::anim::AnimState::issued`], `running`): a change
	/// republishes at once.
	shape:   (u64, usize),
	/// When the last sync ran ([`Cx::now`]).
	last:    f64,
	/// A request changed something: republish now.
	dirty:   bool,
	/// Some recorded effect advances: keep republishing.
	live:    bool,
	/// The speed set (put back by [`detach`]).
	speed:   Speed,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	state.dirty = true;
	match request {
		Request::Clear => {
			model.groups.clear();
			model.selected = None;
			state.cleared.extend(state.owner.drain().map(|(id, _)| id));
		},
		Request::PauseAll(on) => {
			model.paused = on;
			let doc = cx.doc();
			let list = doc.animations();
			let mut controls = Vec::new();
			if on {
				for info in list.iter().filter(|a| a.state == AnimPlayState::Running) {
					controls.push((info.id, AnimControl::Pause));
					state.held.insert(info.id);
				}
			} else {
				for info in &list {
					if state.held.remove(&info.id) && info.state == AnimPlayState::Paused {
						resume(&mut controls, info.id, info.current);
					}
				}
				state.held.clear();
			}
			doc.anim_control_all(&controls);
		},
		Request::Speed(speed) => {
			cx.target.timeline(Timeline::Run { rate: speed.rate() });
			model.speed = speed;
			state.speed = speed;
		},
		Request::Select(group) => {
			model.selected = group.filter(|id| model.group(*id).is_some());
		},
		Request::Pause { group, on } => {
			let Some(g) = model.group(group) else {
				return;
			};
			if on {
				let controls: Vec<_> = g
					.effects
					.iter()
					.filter(|e| e.play == Play::Running)
					.map(|e| (e.id, AnimControl::Pause))
					.collect();
				state.held.extend(controls.iter().map(|(id, _)| *id));
				cx.doc().anim_control_all(&controls);
			} else {
				let time = if g.time >= g.span && !g.infinite {
					0.0
				} else {
					g.time
				};
				play_group(state, cx.doc(), g, time);
			}
		},
		Request::Seek { group, time } => {
			let Some(g) = model.group(group) else {
				return;
			};
			let time = time.clamp(0.0, g.span);
			let mut controls = Vec::with_capacity(g.effects.len() * 2);
			for e in &g.effects {
				let local = (time - e.offset).min(e.end());
				controls.push((e.id, AnimControl::Pause));
				controls.push((e.id, AnimControl::Seek(local)));
				state.held.insert(e.id);
			}
			cx.doc().anim_control_all(&controls);
		},
		Request::Replay(group) => {
			if let Some(g) = model.group(group) {
				play_group(state, cx.doc(), g, 0.0);
			}
		},
	}
}

/// Plays every effect of `group` on from `time` ms after its start: each
/// one plays, then lands at its own local time (an effect that starts
/// later waits its turn; one already past its end finishes).
fn play_group(state: &mut State, doc: &mut Document, group: &Group, time: f64) {
	let mut controls = Vec::with_capacity(group.effects.len() * 2);
	for e in &group.effects {
		state.held.remove(&e.id);
		resume(&mut controls, e.id, time - e.offset);
	}
	doc.anim_control_all(&controls);
}

/// Plays effect `id` on from local time `at`: play (which rewinds a
/// finished one), then seek.
fn resume(controls: &mut Vec<(AnimId, AnimControl)>, id: AnimId, at: f64) {
	controls.push((id, AnimControl::Play));
	controls.push((id, AnimControl::Seek(at)));
}

/// Brings `model` up to date.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	let open = cx.view.drawer_shows(DrawerTab::Animations);
	if open != state.open {
		state.open = open;
		cx.doc().anim_retain_finished(open);
		state.dirty |= open;
	}
	if !open {
		return;
	}
	// Effects starting or ending republish at once, times at most every
	// LIVE_MS.
	let anim = cx.doc().anim();
	let shape = (anim.issued(), anim.running().len());
	let reshaped = std::mem::replace(&mut state.shape, shape) != shape;
	let forced = std::mem::take(&mut state.dirty) || reshaped;
	if !forced && (!(state.live || cx.changed) || !cx.due(&mut state.last, LIVE_MS)) {
		return;
	}
	state.last = cx.now;
	if sync(state, cx.doc(), model) {
		cx.bump(&mut model.version);
	}
	if state.live {
		cx.again(LIVE_MS);
	}
}

/// Records new effects into groups and refreshes the recorded ones from
/// the document; returns whether the model changed.
fn sync(state: &mut State, doc: &mut Document, model: &mut Model) -> bool {
	let list = doc.animations();
	let present: HashSet<AnimId> = list.iter().map(|a| a.id).collect();
	state.cleared.retain(|id| present.contains(id));
	let mut changed = false;
	let mut pause = Vec::new();
	for info in &list {
		if state.cleared.contains(&info.id) {
			continue;
		}
		if let Some(&group) = state.owner.get(&info.id) {
			let effect = model
				.groups
				.iter_mut()
				.find(|g| g.id == group)
				.and_then(|g| g.effects.iter_mut().find(|e| e.id == info.id));
			if let Some(effect) = effect {
				changed |= effect.update(info);
			}
			continue;
		}
		changed = true;
		let hold = model.paused && info.state == AnimPlayState::Running;
		if hold {
			pause.push((info.id, AnimControl::Pause));
			state.held.insert(info.id);
		}
		record(state, doc, model, info, hold);
	}
	for group in &mut model.groups {
		for e in &mut group.effects {
			if e.play != Play::Gone && !present.contains(&e.id) {
				e.play = Play::Gone;
				changed = true;
			}
		}
		changed |= group.summarize();
	}
	if !pause.is_empty() {
		doc.anim_control_all(&pause);
	}
	state.live = model.groups.iter().any(|g| g.running);
	changed
}

/// Adds the new effect `info` to the newest group when it starts within
/// [`GROUP_GAP`] of that group's latest start, else to a new group (the
/// oldest go past [`GROUPS`]); `held` records it paused (pause all is on).
fn record(state: &mut State, doc: &Document, model: &mut Model, info: &AnimInfo, held: bool) {
	let joins = model
		.groups
		.last()
		.is_some_and(|g| (info.start - g.latest_start()).abs() <= GROUP_GAP);
	if !joins {
		state.next += 1;
		model.groups.push(Group {
			id:       state.next,
			start:    info.start,
			effects:  Vec::new(),
			span:     0.0,
			time:     0.0,
			running:  false,
			paused:   false,
			infinite: false,
		});
		if model.groups.len() > GROUPS {
			let gone = model.groups.remove(0);
			for e in &gone.effects {
				state.owner.remove(&e.id);
			}
			if model.selected == Some(gone.id) {
				model.selected = None;
			}
		}
	}
	let Some(group) = model.groups.last_mut() else {
		return;
	};
	if info.start < group.start {
		let earlier = group.start - info.start;
		group.start = info.start;
		for e in &mut group.effects {
			e.offset += earlier;
		}
	}
	let mut effect = Effect::new(doc, info, info.start - group.start);
	if held {
		effect.play = Play::Paused;
	}
	let at = group
		.effects
		.partition_point(|e| (e.offset, e.id) <= (effect.offset, effect.id));
	group.effects.insert(at, effect);
	state.owner.insert(info.id, group.id);
	if model.selected.is_none() {
		model.selected = Some(group.id);
	}
}

/// Undoes what the domain changed in the inspected document: the speed
/// goes back to real time, what the agent paused plays on, finished
/// transitions are no longer kept.
pub(crate) fn detach(state: &mut State, cx: &mut Cx<'_>) {
	if state.speed != Speed::Normal {
		cx.target.timeline(Timeline::Run { rate: 1.0 });
	}
	let doc = cx.doc();
	let mut controls = Vec::new();
	for info in doc.animations() {
		if state.held.contains(&info.id) && info.state == AnimPlayState::Paused {
			resume(&mut controls, info.id, info.current);
		}
	}
	doc.anim_control_all(&controls);
	doc.anim_retain_finished(false);
	*state = State::default();
}

/// A duration as the panel writes it: `0`, `250ms`, `1.2s`, `∞`.
pub fn ms_text(ms: f64) -> String {
	if !ms.is_finite() {
		return String::from("∞");
	}
	if ms == 0.0 {
		return String::from("0");
	}
	if ms.abs() < 1000.0 {
		return aiden_i18n::tr!(
			"inspect.animations.milliseconds",
			value = round_to(ms, 1.0).to_string()
		);
	}
	aiden_i18n::tr!("inspect.animations.seconds", value = round_to(ms / 1000.0, 0.01).to_string())
}

/// `x` rounded to a multiple of `step`, without float noise in its text.
fn round_to(x: f64, step: f64) -> f64 {
	let n = (x / step).round() * step;
	(n * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
	use aiden_ui::{NodeId, Tag};
	use aiden_window::{Driver as _, Timeline};

	use super::{Play, Request as Anim, Speed};
	use crate::{DrawerTab, Request, testing::Pair};

	const SHEET: &str = ".a{opacity:0;transition:opacity 200ms linear}.a.on{opacity:1}
		@keyframes spin{to{transform:rotate(1turn)}}.k.on{animation:spin 400ms ease-out 2}";

	/// A pair with the Animations drawer open over one `div.<class>` per
	/// class.
	fn pair(classes: &[&str]) -> (Pair, Vec<NodeId>) {
		let mut p = Pair::default();
		let doc = p.target.document();
		assert!(doc.add_sheet("test.css", SHEET).is_empty());
		let body = doc.body();
		let nodes = classes
			.iter()
			.map(|class| {
				let node = doc.create(Tag::Div);
				doc.add_class(node, class);
				doc.append(body, node);
				node
			})
			.collect();
		p.front.show_drawer(Some(DrawerTab::Animations));
		p.settle();
		(p, nodes)
	}

	fn opacity(p: &mut Pair, node: NodeId) -> f32 {
		let doc = p.target.document();
		doc.node(node)
			.style()
			.computed
			.number(aiden_ui::css::Property::Opacity)
			.unwrap()
	}

	#[test]
	fn effects_starting_together_form_one_group_and_later_ones_another() {
		let (mut p, nodes) = pair(&["a", "a", "k"]);
		let doc = p.target.document();
		doc.add_class(nodes[0], "on");
		doc.add_class(nodes[1], "on");
		p.settle();
		for _ in 0..4 {
			p.settle();
		}
		p.target.document().add_class(nodes[2], "on");
		p.settle();

		let model = p.front.model();
		let model = &model.animations;
		assert_eq!(model.groups.len(), 2);
		let first = &model.groups[0];
		assert_eq!(first.effects.len(), 2);
		assert!(
			first
				.effects
				.iter()
				.all(|e| e.name == "opacity" && e.offset == 0.0)
		);
		assert_eq!(first.span, 200.0);
		let second = &model.groups[1];
		assert_eq!(second.effects.len(), 1);
		let spin = &second.effects[0];
		assert_eq!((spin.name.as_str(), spin.duration, spin.iterations), ("spin", 400.0, 2.0));
		assert_eq!(spin.easing.to_string(), "ease-out");
		assert_eq!(spin.label, "div.k.on");
		assert_eq!(model.selected, Some(first.id), "the first group shows");
		assert!(second.start - first.start > super::GROUP_GAP);
	}

	#[test]
	fn scrubbing_a_group_pauses_its_transition_at_that_time_and_replay_plays_it_again() {
		let (mut p, nodes) = pair(&["a"]);
		p.target.document().add_class(nodes[0], "on");
		p.settle();
		let group = p.front.model().animations.groups[0].id;

		p.send(Request::Animations(Anim::Seek { group, time: 50.0 }));
		p.settle();
		p.settle();
		assert!((opacity(&mut p, nodes[0]) - 0.25).abs() < 1e-4);
		{
			let model = p.front.model();
			let g = &model.animations.groups[0];
			assert_eq!(g.effects[0].play, Play::Paused);
			assert!(g.paused && !g.running);
			assert_eq!(g.time, 50.0);
		}

		p.send(Request::Animations(Anim::Replay(group)));
		p.settle();
		let model = p.front.model();
		assert_eq!(model.animations.groups[0].effects[0].play, Play::Running);
		drop(model);
		assert!(opacity(&mut p, nodes[0]) < 0.25, "back near the start");
	}

	#[test]
	fn a_finished_transition_stays_recorded_and_replays() {
		let (mut p, nodes) = pair(&["a"]);
		p.target.document().add_class(nodes[0], "on");
		for _ in 0..16 {
			p.settle();
		}
		let group = {
			let model = p.front.model();
			let g = &model.animations.groups[0];
			assert_eq!(g.effects[0].play, Play::Finished);
			assert!(!g.running);
			g.id
		};
		assert_eq!(opacity(&mut p, nodes[0]), 1.0);
		p.send(Request::Animations(Anim::Pause { group, on: false }));
		p.settle();
		assert!(opacity(&mut p, nodes[0]) < 0.2, "playing a finished group replays it");
		assert!(p.front.model().animations.groups[0].running);
	}

	#[test]
	fn pause_all_holds_new_animations_and_detach_resumes_them_and_the_speed() {
		let (mut p, nodes) = pair(&["a"]);
		p.send(Request::Animations(Anim::PauseAll(true)));
		p.send(Request::Animations(Anim::Speed(Speed::Tenth)));
		p.settle();
		assert_eq!(p.target.clock, Some(Timeline::Run { rate: 0.1 }));
		p.target.document().add_class(nodes[0], "on");
		p.settle();
		p.settle();
		assert_eq!(p.front.model().animations.groups[0].effects[0].play, Play::Paused);

		p.inspector.detach(&mut p.target);
		assert_eq!(p.target.clock, Some(Timeline::Run { rate: 1.0 }));
		let doc = p.target.document();
		let list = doc.animations();
		assert_eq!(list[0].state, aiden_ui::anim::AnimPlayState::Running);
	}

	#[test]
	fn clear_forgets_groups_and_does_not_record_running_effects_again() {
		let (mut p, nodes) = pair(&["a"]);
		p.target.document().add_class(nodes[0], "on");
		p.settle();
		p.send(Request::Animations(Anim::Clear));
		p.settle();
		p.settle();
		let model = p.front.model();
		assert!(model.animations.groups.is_empty());
		assert_eq!(model.animations.selected, None);
	}

	#[test]
	fn the_panel_draws_a_row_per_effect_of_the_shown_group() {
		let (mut p, nodes) = pair(&["a", "a"]);
		let doc = p.target.document();
		doc.add_class(nodes[0], "on");
		doc.add_class(nodes[1], "on");
		p.settle();
		p.settle();
		let rows = p.front.ui.query_all(".an-row:not([hidden])").unwrap();
		assert_eq!(rows.len(), 2);
		let cards = p.front.ui.query_all(".an-card").unwrap();
		assert_eq!(cards.len(), 1);
	}

	#[test]
	fn durations_read_as_css_writes_them() {
		use super::ms_text;
		assert_eq!(ms_text(0.0), "0");
		assert_eq!(ms_text(250.0), "250ms");
		assert_eq!(ms_text(1200.0), "1.2s");
		assert_eq!(ms_text(f64::INFINITY), "∞");
	}
}
