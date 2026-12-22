//! The Animations drawer: Chrome's Animations panel in the house style.
//!
//! ```text
//! ┌ .dt-toolbar ─ [⊘] [⏸] │ [100% 25% 10%] ──────────────── 3 groups ┐
//! ├ .an-groups: group previews, newest first ─────────────────────────┤
//! ├ .an-head: [⏸][↻] 120ms / 450ms │ 0 ─── 100ms ─── 200ms ──▼──     ┤
//! │ .an-rows:   div.card  opacity │   ┄┄┄█████▓▓▓▓▓░░░░░             │
//! │             div.list  fade-in │        ██████░░░░░░░░            │
//! └────────────────────────────────────────────────────────────────────┘
//! ```
//!
//! The group strip previews each recorded group (a bar per effect); the
//! timeline shows the selected one: a ruler with a draggable playhead
//! (scrubbing pauses; ←/→ step it, ⇧ for bigger steps, Home/End), and a
//! virtualized row per effect with its element (hover highlights it in the
//! inspected window, a click reveals it in Elements), its property or
//! name, and a bar from its delay to its end with iteration ticks and the
//! current progress filled in.

use std::rc::Rc;

use aiden_icons::Icon;
use aiden_kit::{
	ContinuousSlider, ContinuousSliderAction, ContinuousSliderHandle, Empty, Segmented,
	SegmentedAction, SegmentedHandle, rows::VirtualList,
};
use aiden_ui::{Document, Event, EventKind, Key, NodeId, Tag, css::Length, ui};

use super::{Effect, Group, Model, Play, Request, Speed, ms_text};
use crate::{
	link::{DrawerTab, Highlight, Shared},
	view::{FrontState, Hosts, with_front},
};

/// Row pitch in CSS px.
const ROW: f32 = 22.0;

/// Effects a group preview draws.
const PREVIEW_BARS: usize = 6;

/// Iteration ticks a row draws at most (more read as noise).
const TICKS: usize = 24;

/// Ruler ticks at most.
const RULER_TICKS: usize = 16;

/// A group preview in the strip.
struct Card {
	/// The group.
	id:   u64,
	/// `button.an-card`.
	node: NodeId,
	/// The preview's bars.
	bars: Vec<NodeId>,
	/// The caption.
	cap:  NodeId,
	/// What it shows: effects, span, selected, running.
	key:  (usize, u64, bool, bool),
}

/// One ruler tick: its line and label.
struct Mark {
	/// `.an-mark`.
	node:  NodeId,
	/// Its label.
	label: NodeId,
}

/// The mounted Animations panel.
pub struct Panel {
	/// Its root element.
	pub root:  NodeId,
	/// The pause-all toggle.
	pause:     NodeId,
	/// The speed control.
	speed:     SegmentedHandle,
	/// The toolbar's group count.
	count:     NodeId,
	/// The group strip.
	strip:     NodeId,
	/// Its previews, oldest first.
	cards:     Vec<Card>,
	/// The empty state.
	empty:     NodeId,
	/// The selected group's timeline.
	timeline:  NodeId,
	/// The group's play / pause button.
	play:      NodeId,
	/// The group's time over its span.
	clock:     NodeId,
	/// The ruler, containing the slider and its ticks.
	ruler:     NodeId,
	/// The playhead's slider.
	scrubber:  ContinuousSliderHandle,
	/// Its ticks.
	marks:     Vec<Mark>,
	/// The rows' scroller.
	rows:      NodeId,
	/// The effects' rows.
	list:      VirtualList,
	/// The playhead line.
	playhead:  NodeId,
	/// The model version last rendered.
	seen:      u64,
	/// The group the timeline shows, and the span its ruler marks.
	shown:     Option<(u64, u64)>,
	/// The speed last shown.
	speed_set: Speed,
}

impl Panel {
	/// Mounts the panel into its host.
	pub fn mount(ui: &mut Document, hosts: &Hosts) -> Self {
		let host = hosts.drawer(DrawerTab::Animations);
		let (
			mut bar,
			mut pause,
			mut strip,
			mut empty,
			mut timeline,
			mut play,
			mut clock,
			mut ruler,
			mut rows,
			mut playhead,
		) = Default::default();
		let root = ui!(retain ui, host =>
			<div class="dt-animations an">
				<div ref={&mut bar} class="dt-toolbar an-bar" role="toolbar" aria-label={aiden_i18n::tr!("inspect.animations.animations")}>
					<button class="dt-tool sm" title={aiden_i18n::tr!("inspect.animations.clear_all")} aria-label={aiden_i18n::tr!("inspect.animations.clear_all")}
						on:click={|doc, _| with_front(doc, |_, dt| send(dt, Request::Clear))}><i:slash-circle/></button>
					<button ref={&mut pause} class="dt-tool sm an-pause-all" title={aiden_i18n::tr!("inspect.animations.pause_all")}
						aria-label={aiden_i18n::tr!("inspect.animations.pause_all")} aria-pressed="false"
						on:click={|doc, _| with_front(doc, |_, dt| {
							let on = !dt.model().animations.paused;
							send(dt, Request::PauseAll(on));
						})}><i:pause class="pause"/><i:play class="play"/></button>
					<span class="dt-sep" aria-hidden="true"/>
					<span class="an-speed-label">{aiden_i18n::tr!("inspect.animations.speed")}</span>
				</div>
				<div ref={&mut strip} class="an-groups" role="listbox" aria-label={aiden_i18n::tr!("inspect.animations.animation_groups")}
					aria-orientation="horizontal"/>
				<div ref={&mut empty} class="dt-empty an-empty"/>
				<div ref={&mut timeline} class="an-timeline" hidden>
					<div class="an-head">
						<div class="an-who">
							<button ref={&mut play} class="dt-tool sm an-play" title={aiden_i18n::tr!("inspect.animations.pause_group")}
								aria-label={aiden_i18n::tr!("inspect.animations.pause_group")}
								on:click={|doc, _| with_front(doc, |_, dt| toggle_group(dt))}><i:pause class="pause"/><i:play class="play"/></button>
							<button class="dt-tool sm" title={aiden_i18n::tr!("inspect.animations.replay_group")} aria-label={aiden_i18n::tr!("inspect.animations.replay_group")}
								on:click={|doc, _| with_front(doc, |_, dt| {
									let selected = dt.model().animations.selected;
									if let Some(group) = selected {
										send(dt, Request::Replay(group));
									}
								})}><i:refresh/></button>
							<span ref={&mut clock} class="an-clock"/>
						</div>
						<div ref={&mut ruler} class="an-ruler" title={aiden_i18n::tr!("inspect.animations.drag_to_scrub")}/>
					</div>
					<div ref={&mut rows} class="an-rows" role="list" aria-label={aiden_i18n::tr!("inspect.animations.animations_in_group")}/>
					<div class="an-lane" aria-hidden="true"><i ref={&mut playhead} class="an-playhead"/></div>
				</div>
			</div>
		);
		Empty::default()
			.title(aiden_i18n::tr!("inspect.animations.listening_for_animations"))
			.body(aiden_i18n::tr!("inspect.animations.listening_description"))
			.skin(aiden_kit::EmptySkin {
				root: "an-empty",
				title: "an-empty-title",
				body: "an-empty-sub",
				..Default::default()
			})
			.mount_into(ui, empty);
		let speed_root = ui.mount_component::<Segmented<()>>(
			bar,
			Speed::ALL
				.iter()
				.fold(Segmented::<()>::default(), |seg, s| seg.option(s.key(), s.label()))
				.value(Speed::Normal.key()),
		);
		let speed = SegmentedHandle { root: speed_root, thumb: ui.children(speed_root)[0] };
		ui.on_action::<SegmentedAction>(speed_root, |doc, action| {
			let value = match action {
				SegmentedAction::Select(value) => value.clone(),
			};
			with_front(doc, |_, dt| {
				if let Some(speed) = Speed::ALL.into_iter().find(|s| s.key() == value) {
					dt.panels.animations.speed_set = speed;
					send(dt, Request::Speed(speed));
				}
			});
			true
		});
		ui.add_class(speed.root, "an-speed");
		ui.set_attr(speed.root, "aria-label", aiden_i18n::tr!("inspect.animations.playback_speed"));
		let fill = ui.create(Tag::Span);
		ui.add_class(fill, "dt-fill");
		ui.append(bar, fill);
		let count = ui.create(Tag::Span);
		ui.add_class(count, "an-count");
		ui.append(bar, count);

		ui.on(strip, EventKind::KeyDown, |doc, ev| {
			with_front(doc, |doc, dt| step_group(doc, dt, ev));
		});
		let scrubber_root = ui.mount_component::<ContinuousSlider<()>>(
			ruler,
			ContinuousSlider::<()>::default()
				.label(aiden_i18n::tr!("inspect.animations.playhead"))
				.range(0.0, 0.0),
		);
		let scrubber_track = ui.children(scrubber_root)[0];
		let scrubber_bar = ui.children(scrubber_track)[0];
		let scrubber = ContinuousSliderHandle {
			root:  scrubber_root,
			track: scrubber_track,
			bar:   scrubber_bar,
		};
		ui.on_action::<ContinuousSliderAction>(scrubber_root, |doc, action| {
			if let ContinuousSliderAction::Input(time) = *action {
				with_front(doc, |_, dt| {
					let selected = dt.model().animations.selected;
					if let Some(group) = selected {
						send(dt, Request::Seek { group, time });
					}
				});
			}
			true
		});
		let list = VirtualList::mount(ui, rows, ROW, "dt-rows", "tree-row", create_row, fill_row);
		Self {
			root,
			pause,
			speed,
			count,
			strip,
			cards: Vec::new(),
			empty,
			timeline,
			play,
			clock,
			ruler,
			scrubber,
			marks: Vec::new(),
			rows,
			list,
			playhead,
			seen: u64::MAX,
			shown: None,
			speed_set: Speed::Normal,
		}
	}

	/// Renders what the agent published.
	pub(crate) fn render(ui: &mut Document, dt: &mut FrontState) {
		if !dt.view().drawer_shows(DrawerTab::Animations) {
			return;
		}
		let link = Rc::clone(&dt.link);
		let link = link.borrow();
		let model = &link.model.animations;
		let panel = &mut dt.panels.animations;
		if panel.seen == model.version {
			return;
		}
		panel.seen = model.version;
		panel.render_bar(ui, model);
		panel.render_strip(ui, model);
		panel.render_timeline(ui, model);
		drop(link);
		dt.panels.animations.list.refill(ui, fill_row);
	}

	/// The toolbar: pause all, speed, group count.
	fn render_bar(&mut self, ui: &mut Document, model: &Model) {
		let paused = model.paused;
		ui.toggle_class(self.pause, "on", paused);
		ui.set_attr(self.pause, "aria-pressed", if paused { "true" } else { "false" });
		let label = if paused {
			aiden_i18n::tr!("inspect.animations.resume_all")
		} else {
			aiden_i18n::tr!("inspect.animations.pause_all")
		};
		ui.set_attr(self.pause, "title", label.clone());
		ui.set_attr(self.pause, "aria-label", label);
		if self.speed_set != model.speed {
			self.speed_set = model.speed;
			self.speed.set_value(ui, model.speed.key());
		}
		let count = match model.groups.len() {
			0 => String::new(),
			n => aiden_i18n::tr!("inspect.animations.group_count", count = n),
		};
		ui.set_text(self.count, &count);
		let any = !model.groups.is_empty();
		ui.set_attr(self.empty, "hidden", any);
		ui.set_attr(self.strip, "hidden", !any);
	}

	/// The group previews: drops forgotten groups' cards, adds new ones in
	/// front, redraws those whose content changed.
	fn render_strip(&mut self, ui: &mut Document, model: &Model) {
		self.cards.retain(|card| {
			let keep = model.group(card.id).is_some();
			if !keep {
				ui.remove(card.node);
			}
			keep
		});
		for group in &model.groups {
			let at = if let Some(at) = self.cards.iter().position(|c| c.id == group.id) {
				at
			} else {
				let card = card(ui, self.strip, group.id);
				self.cards.push(card);
				self.cards.len() - 1
			};
			let selected = model.selected == Some(group.id);
			paint_card(ui, &mut self.cards[at], group, selected);
		}
	}

	/// The selected group's head, ruler, rows and playhead.
	fn render_timeline(&mut self, ui: &mut Document, model: &Model) {
		let Some(group) = model.shown() else {
			ui.set_attr(self.timeline, "hidden", true);
			self.shown = None;
			self.list.set_len(ui, 0);
			return;
		};
		ui.set_attr(self.timeline, "hidden", false);
		let shown = (group.id, group.span.to_bits());
		if self.shown != Some(shown) {
			if self.shown.is_none_or(|(id, _)| id != group.id) {
				ui.scroll_to(self.rows, 0.0, 0.0, aiden_ui::ScrollBehavior::Auto);
			}
			self.shown = Some(shown);
			self.scrubber.set_range(ui, 0.0, group.span);
			self.mark_ruler(ui, group.span);
		}
		let playing = group.running;
		ui.toggle_class(self.play, "on", !playing);
		let label = if playing {
			aiden_i18n::tr!("inspect.animations.pause_group")
		} else if group.time >= group.span && !group.infinite {
			aiden_i18n::tr!("inspect.animations.replay_group")
		} else {
			aiden_i18n::tr!("inspect.animations.play_group")
		};
		ui.set_attr(self.play, "title", label.clone());
		ui.set_attr(self.play, "aria-label", label);
		let time = playhead(group);
		ui.set_text(
			self.clock,
			&aiden_i18n::tr!(
				"inspect.animations.timeline_clock",
				elapsed = ms_text(time),
				duration = ms_text(group.span)
			),
		);
		self.scrubber.set_value(ui, time);
		ui.set_attr(self.scrubber.track, "aria-valuemax", format!("{}", group.span.round()));
		ui.set_attr(self.scrubber.track, "aria-valuenow", format!("{}", time.round()));
		ui.set_attr(self.scrubber.track, "aria-valuetext", ms_text(time));
		ui.style(self.playhead)
			.set(aiden_ui::css::Property::Left, Length::Percent(percent(time, group.span)));
		ui.toggle_class(self.timeline, "running", playing);
		self.list.set_len(ui, group.effects.len());
	}

	/// Places the ruler's ticks for a timeline spanning `span` ms.
	fn mark_ruler(&mut self, ui: &mut Document, span: f64) {
		let step = tick_step(span);
		let n = ((span / step).floor() as usize + 1).min(RULER_TICKS);
		while self.marks.len() < n {
			let node = ui.create(Tag::Span);
			ui.add_class(node, "an-mark");
			ui.set_attr(node, "aria-hidden", "true");
			let label = ui.create(Tag::Span);
			ui.append(node, label);
			ui.append(self.ruler, node);
			self.marks.push(Mark { node, label });
		}
		for (i, mark) in self.marks.iter().enumerate() {
			ui.set_attr(mark.node, "hidden", i >= n);
			if i < n {
				let at = step * i as f64;
				ui.style(mark.node)
					.set(aiden_ui::css::Property::Left, Length::Percent(percent(at, span)));
				ui.set_text(mark.label, &ms_text(at));
			}
		}
	}
}

/// Queues an Animations request.
fn send(dt: &mut FrontState, request: Request) {
	dt.send(crate::Request::Animations(request));
}

/// The group play / pause button: pauses a running group, else plays it
/// on (from the start once it ended).
fn toggle_group(dt: &mut FrontState) {
	let (group, on) = {
		let model = dt.model();
		let Some(group) = model.animations.shown() else {
			return;
		};
		(group.id, group.running)
	};
	send(dt, Request::Pause { group, on });
}

/// ←/→ in the strip select the previous or next group (strip order:
/// newest first).
fn step_group(ui: &mut Document, dt: &mut FrontState, ev: &mut Event) {
	let by: isize = match ev.key {
		Some(Key::Left) => 1,
		Some(Key::Right) => -1,
		_ => return,
	};
	let target = {
		let model = dt.model();
		let groups = &model.animations.groups;
		let at = model
			.animations
			.selected
			.and_then(|id| groups.iter().position(|g| g.id == id));
		let next =
			at.map_or_else(|| Some(groups.len().saturating_sub(1)), |at| at.checked_add_signed(by));
		next.and_then(|i| groups.get(i)).map(|g| g.id)
	};
	if let Some(id) = target {
		send(dt, Request::Select(Some(id)));
		if let Some(card) = dt.panels.animations.cards.iter().find(|c| c.id == id) {
			ui.focus(card.node);
		}
		ev.prevent();
		ev.stop();
	}
}

/// The effect a row element shows, for its handlers.
fn row_effect(ui: &Document, dt: &FrontState, node: NodeId) -> Option<NodeId> {
	let row = dt.panels.animations.list.row_at(ui, node)?;
	let model = dt.model();
	model.animations.shown()?.effects.get(row).map(|e| e.node)
}

/// A new preview for group `id`, in front of the strip.
fn card(ui: &mut Document, strip: NodeId, id: u64) -> Card {
	let node = ui.create(Tag::Button);
	ui.add_class(node, "an-card");
	ui.set_attr(node, "role", "option");
	let first = ui.children(strip).first().copied();
	ui.insert_before(strip, node, first);
	let mini = ui.create(Tag::Span);
	ui.add_class(mini, "an-mini");
	ui.set_attr(mini, "aria-hidden", "true");
	ui.append(node, mini);
	let cap = ui.create(Tag::Span);
	ui.add_class(cap, "an-cap");
	ui.append(node, cap);
	ui.on(node, EventKind::Click, move |doc, _| {
		with_front(doc, |_, dt| send(dt, Request::Select(Some(id))));
	});
	let bars = (0..PREVIEW_BARS)
		.map(|i| {
			let bar = ui.create(Tag::I);
			ui.add_class(bar, "an-mini-bar");
			ui.style(bar)
				.set(aiden_ui::css::Property::Top, 1.0 + 5.0 * i as f32);
			ui.append(mini, bar);
			bar
		})
		.collect();
	Card { id, node, bars, cap, key: (usize::MAX, 0, false, false) }
}

/// Redraws `card` for `group` when what it shows changed.
fn paint_card(ui: &mut Document, card: &mut Card, group: &Group, selected: bool) {
	let key = (group.effects.len(), group.span.to_bits(), selected, group.running);
	if card.key == key {
		return;
	}
	card.key = key;
	ui.toggle_class(card.node, "on", selected);
	ui.toggle_class(card.node, "running", group.running);
	ui.set_attr(card.node, "aria-selected", if selected { "true" } else { "false" });
	let n = group.effects.len();
	let what = aiden_i18n::tr!("inspect.animations.animation_count", count = n);
	let duration = ms_text(group.span);
	ui.set_attr(
		card.node,
		"title",
		aiden_i18n::tr!("inspect.animations.group_tooltip", summary = &what, duration = &duration),
	);
	ui.set_attr(
		card.node,
		"aria-label",
		aiden_i18n::tr!("inspect.animations.group_label", summary = &what, duration = &duration),
	);
	ui.set_text(
		card.cap,
		&aiden_i18n::tr!("inspect.animations.group_caption", count = n, duration = &duration),
	);
	for (i, &bar) in card.bars.iter().enumerate() {
		let Some(e) = group.effects.get(i) else {
			ui.set_attr(bar, "hidden", true);
			continue;
		};
		ui.set_attr(bar, "hidden", false);
		ui.set_attr(bar, "data-kind", e.kind.key());
		let left = percent(e.offset + e.delay, group.span);
		let width = percent(e.shown_active(), group.span).max(3.0);
		ui.style(bar)
			.set(aiden_ui::css::Property::Left, Length::Percent(left.min(97.0)))
			.set(aiden_ui::css::Property::Width, Length::Percent(width));
	}
}

/// The playhead's time in `group`: wraps around the span while an
/// infinite effect repeats past it.
fn playhead(group: &Group) -> f64 {
	if group.infinite && group.time > group.span {
		group.time % group.span
	} else {
		group.time.min(group.span)
	}
}

/// `at` as a percentage of `span`.
fn percent(at: f64, span: f64) -> f32 {
	if span <= 0.0 {
		return 0.0;
	}
	((at / span).clamp(0.0, 1.0) * 100.0) as f32
}

/// A ruler step for `span` ms: 1, 2 or 5 × 10ⁿ ms, about six to a span.
fn tick_step(span: f64) -> f64 {
	let raw = (span / 6.0).max(1.0);
	let magnitude = 10f64.powf(raw.log10().floor());
	[1.0, 2.0, 5.0, 10.0]
		.into_iter()
		.map(|m| m * magnitude)
		.find(|step| *step >= raw)
		.unwrap_or(10.0 * magnitude)
}

/// One pooled row's elements and what they show.
pub struct Slot {
	/// The element link.
	label:  NodeId,
	/// The property or name.
	name:   NodeId,
	/// The delay line.
	delay:  NodeId,
	/// The active bar.
	bar:    NodeId,
	/// The progress inside it.
	fill:   NodeId,
	/// The iteration ticks' container.
	ticks:  NodeId,
	/// The effect it shows.
	effect: Option<aiden_ui::anim::AnimId>,
	/// The iterations its ticks were drawn for (`f64` bits).
	ticked: u64,
}

/// Builds a row's children.
fn create_row(ui: &mut Document, node: NodeId) -> Slot {
	ui.add_class(node, "an-row");
	ui.set_attr(node, "role", "listitem");
	let who = ui.create(Tag::Div);
	ui.append(node, who);
	let (mut label, mut name) = Default::default();
	ui!(patch ui, who =>
		<div class="an-who">
			<button ref={&mut label} class="an-el dt-tag" title={aiden_i18n::tr!("inspect.animations.reveal_in_elements")}/>
			<span ref={&mut name} class="an-name"/>
		</div>
	);
	let track = ui.create(Tag::Div);
	ui.append(node, track);
	let (mut delay, mut bar, mut fill, mut ticks) = Default::default();
	ui!(patch ui, track =>
		<div class="an-track">
			<i ref={&mut delay} class="an-delay" aria-hidden="true"/>
			<span ref={&mut bar} class="an-span">
				<i ref={&mut fill} class="an-fill" aria-hidden="true"/>
				<span ref={&mut ticks} class="an-ticks" aria-hidden="true"/>
			</span>
		</div>
	);
	ui.on(label, EventKind::PointerEnter, |doc, ev| {
		let current = ev.current;
		with_front(doc, |doc, dt| {
			if let Some(node) = row_effect(doc, dt, current) {
				dt.send(crate::Request::Highlight(Some(Highlight::Node(node))));
			}
		});
	});
	ui.on(label, EventKind::PointerLeave, |doc, _| {
		with_front(doc, |_, dt| dt.send(crate::Request::Highlight(None)));
	});
	ui.on(label, EventKind::Click, |doc, ev| {
		let current = ev.current;
		with_front(doc, |doc, dt| {
			if let Some(node) = row_effect(doc, dt, current) {
				dt.send(crate::Request::Highlight(None));
				dt.reveal_node(doc, node);
			}
		});
	});
	Slot { label, name, delay, bar, fill, ticks, effect: None, ticked: u64::MAX }
}

/// Shows effect `row` of the shown group in `node`.
fn fill_row(ui: &mut Document, node: NodeId, slot: &mut Slot, row: usize) {
	let Some(link) = ui.state::<Shared>(ui.root()).cloned() else {
		return;
	};
	let link = link.borrow();
	let Some(group) = link.model.animations.shown() else {
		return;
	};
	let Some(e) = group.effects.get(row) else {
		return;
	};
	let span = group.span;
	if slot.effect != Some(e.id) {
		slot.effect = Some(e.id);
		ui.set_text(slot.label, &e.label);
		ui.set_text(slot.name, &e.name);
		ui.set_attr(node, "data-kind", e.kind.key());
		ui.set_attr(
			node,
			"aria-label",
			aiden_i18n::tr!(
				"inspect.animations.animation_label",
				element = &e.label,
				name = &e.name,
				kind = e.kind.label()
			),
		);
		ui.set_attr(slot.bar, "title", describe(e));
	}
	let p = aiden_ui::css::Property::Left;
	let w = aiden_ui::css::Property::Width;
	ui.style(slot.delay)
		.set(p, Length::Percent(percent(e.offset, span)))
		.set(w, Length::Percent(percent(e.delay.max(0.0), span)));
	ui.set_attr(slot.delay, "hidden", e.delay <= 0.0);
	let active = e.shown_active();
	ui.style(slot.bar)
		.set(p, Length::Percent(percent(e.offset + e.delay, span)))
		.set(w, Length::Percent(percent(active, span)));
	let into = e.current - e.delay;
	let done = if active <= 0.0 || into <= 0.0 {
		0.0
	} else if e.iterations.is_finite() || into <= active {
		(into / active).min(1.0)
	} else {
		(into % active) / active
	};
	ui.style(slot.fill)
		.set(w, Length::Percent((done * 100.0) as f32));
	let iterations = e.shown_iterations();
	if slot.ticked != iterations.to_bits() {
		slot.ticked = iterations.to_bits();
		let ticks = (iterations.ceil() as usize).saturating_sub(1);
		let ticks = if ticks > TICKS { 0 } else { ticks };
		ui.reconcile_children(
			slot.ticks,
			(1..=ticks).map(|k| (slot.ticks, k, (k as f64 / iterations) * 100.0)),
			|doc, parent, _, &pct| {
				let tick = doc.create(Tag::I);
				doc.add_class(tick, "an-tick");
				doc.style(tick).set(p, Length::Percent(pct as f32));
				doc.append(parent, tick);
				tick
			},
			|doc, tick, _, &pct| {
				doc.style(tick).set(p, Length::Percent(pct as f32));
			},
		);
	}
	ui.toggle_class(node, "paused", e.play == Play::Paused);
	ui.toggle_class(node, "done", matches!(e.play, Play::Finished | Play::Gone));
	ui.toggle_class(node, "gone", e.play == Play::Gone);
	ui.toggle_class(node, "infinite", !e.iterations.is_finite());
}

/// A row bar's tooltip: `opacity · 200ms ease-out · delay 50ms · ×3
/// alternate · fill both`.
fn describe(e: &Effect) -> String {
	use std::fmt::Write as _;

	use aiden_ui::anim::{Direction, Fill};
	let mut out = aiden_i18n::tr!(
		"inspect.animations.effect_summary",
		name = &e.name,
		duration = ms_text(e.duration),
		easing = e.easing.to_string()
	);
	if e.delay != 0.0 {
		out.push_str(&aiden_i18n::tr!("inspect.animations.delay", duration = ms_text(e.delay)));
	}
	if e.iterations != 1.0 {
		if e.iterations.is_finite() {
			let _ = write!(out, " · ×{}", e.iterations);
		} else {
			out.push_str(" · ×∞");
		}
	}
	match e.direction {
		Direction::Normal => {},
		Direction::Reverse => out.push_str(&aiden_i18n::tr!("inspect.animations.reverse")),
		Direction::Alternate => out.push_str(&aiden_i18n::tr!("inspect.animations.alternate")),
		Direction::AlternateReverse => {
			out.push_str(&aiden_i18n::tr!("inspect.animations.alternate_reverse"));
		},
	}
	match e.fill {
		Fill::None => {},
		Fill::Forwards => out.push_str(&aiden_i18n::tr!("inspect.animations.fill_forwards")),
		Fill::Backwards => out.push_str(&aiden_i18n::tr!("inspect.animations.fill_backwards")),
		Fill::Both => out.push_str(&aiden_i18n::tr!("inspect.animations.fill_both")),
	}
	out
}
