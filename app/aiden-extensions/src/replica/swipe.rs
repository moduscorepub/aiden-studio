//! Directional swipe actions (mail-style rows and cards). Only directions with
//! an action are claimed from the engine's gesture arena (`data-gesture-drag`);
//! the rest still scroll and tap. The node follows the finger natively
//! (`--swipe-x`/`--swipe-y`, `--swipe-progress`); the script hears only
//! semantic moments: `begin`, `open`, `close`, `commit`, `cancel`.

use std::{cell::RefCell, rc::Rc};

use serde::{Deserialize, Serialize};
use aiden_ui::{Document, EventKind, Key, NodeId, PointerButton, Tag, css::Length, gfx::Vec2};

use super::{Events, Listener, UiEvent};

/// A node's swipe actions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Swiping {
	/// Actions by direction: left, right, up, down; empty leaves it free.
	pub actions: [String; 4],
	/// Resting reveal width (CSS px) per direction; 0 has no resting state.
	pub reveal:  [u16; 4],
	/// Percent of the node's extent past which a release commits.
	pub commit:  u8,
	/// Close an open reveal now (no event).
	pub close:   bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
	Left,
	Right,
	Up,
	Down,
}
impl Dir {
	const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

	const fn name(self) -> &'static str {
		match self {
			Self::Left => "left",
			Self::Right => "right",
			Self::Up => "up",
			Self::Down => "down",
		}
	}

	const fn horizontal(self) -> bool {
		matches!(self, Self::Left | Self::Right)
	}

	/// Negative offsets (left, up).
	const fn back(self) -> bool {
		matches!(self, Self::Left | Self::Up)
	}

	fn along(self, offset: f32) -> Self {
		match (self.horizontal(), offset < 0.0) {
			(true, true) => Self::Left,
			(true, false) => Self::Right,
			(false, true) => Self::Up,
			(false, false) => Self::Down,
		}
	}
}

impl Swiping {
	fn action(&self, d: Dir) -> &str {
		&self.actions[d as usize]
	}

	fn reveal(&self, d: Dir) -> f32 {
		f32::from(self.reveal[d as usize])
	}

	/// The arena's eligibility list: exactly the directions with an action.
	fn eligibility(&self) -> String {
		Dir::ALL
			.into_iter()
			.filter(|&d| !self.action(d).is_empty())
			.map(Dir::name)
			.collect::<Vec<_>>()
			.join(" ")
	}
}

/// CSS px a press travels before its direction is decided.
const SLOP: f32 = 8.0;

struct Track {
	start:  Vec2,
	/// The node's resting offset when pressed (an open reveal).
	base:   f32,
	dir:    Option<Dir>,
	offset: f32,
	/// Past the reveal and commit points (for the crossing feel).
	shown:  bool,
	armed:  bool,
}

struct State {
	spec:  Swiping,
	track: Option<Track>,
	/// The open reveal, if resting open.
	open:  Option<Dir>,
	/// The scroller whose scroll closes the reveal (listened to once).
	heard: Option<NodeId>,
}

/// Host feedback for a threshold crossed (a light impact on phones).
pub(super) type Feel = Option<Rc<dyn Fn()>>;

pub(super) struct Swipe(Rc<RefCell<State>>);

struct Cx {
	node:     NodeId,
	key:      String,
	events:   Events,
	listener: Option<Listener>,
	feel:     Feel,
}
impl Cx {
	fn emit(&self, doc: &mut Document, value: &str) {
		super::emit(doc, &self.events, &self.listener, &UiEvent::named(&self.key, "swipe", value));
	}
}

fn paint(doc: &mut Document, node: NodeId, dir: Dir, offset: f32, progress: f32) {
	let (x, y) = if dir.horizontal() {
		(offset, 0.0)
	} else {
		(0.0, offset)
	};
	doc.style(node)
		.var("--swipe-x", Length::Px(x))
		.var("--swipe-y", Length::Px(y))
		.var("--swipe-progress", progress.clamp(0.0, 1.0));
}

fn clear(doc: &mut Document, node: NodeId) {
	for class in [
		"swiping",
		"swipe-armed",
		"swipe-open",
		"swipe-left",
		"swipe-right",
		"swipe-up",
		"swipe-down",
	] {
		doc.remove_class(node, class);
	}
	for var in ["--swipe-x", "--swipe-y", "--swipe-progress"] {
		doc.style(node).clear_var(var);
	}
}

/// Spring an open reveal back; `say` reports it to the script.
fn close(doc: &mut Document, s: &mut State, cx: &Cx, say: bool) {
	if let Some(dir) = s.open.take() {
		doc.end_outside_press(cx.node);
		clear(doc, cx.node);
		if say {
			cx.emit(doc, &format!("close {}", dir.name()));
		}
	}
}

/// A press on a control inside the node (a revealed action's button) is
/// that control's, not a tap that closes the reveal.
fn on_control(doc: &Document, target: NodeId, node: NodeId) -> bool {
	doc.inclusive_ancestors(target)
		.take_while(|&a| a != node)
		.any(|a| {
			matches!(doc.node(a).tag(), Some(Tag::Button | Tag::A | Tag::Input))
				|| doc
					.attr(a, "role")
					.and_then(|v| v.text())
					.is_some_and(|r| r == "button")
		})
}

impl Swipe {
	#[allow(clippy::too_many_lines, reason = "one gesture's handlers")]
	pub(super) fn install(
		doc: &mut Document,
		node: NodeId,
		key: String,
		events: Events,
		listener: Option<Listener>,
		feel: Feel,
	) -> Self {
		let state = Rc::new(RefCell::new(State {
			spec:  Swiping::default(),
			track: None,
			open:  None,
			heard: None,
		}));
		let cx = Rc::new(Cx { node, key, events, listener, feel });
		let s = state.clone();
		doc.on_event(node, EventKind::PointerDown, move |_, ev| {
			if ev.button != PointerButton::Primary {
				return;
			}
			let mut st = s.borrow_mut();
			let base = st.open.map_or(0.0, |d| {
				if d.back() {
					-st.spec.reveal(d)
				} else {
					st.spec.reveal(d)
				}
			});
			st.track = Some(Track {
				start: Vec2::new(ev.x, ev.y),
				base,
				dir: st.open,
				offset: base,
				shown: st.open.is_some(),
				armed: false,
			});
		});
		let (s, c) = (state.clone(), cx.clone());
		doc.on_event(node, EventKind::PointerMove, move |doc, ev| {
			let mut st = s.borrow_mut();
			let st = &mut *st;
			let Some(track) = st.track.as_mut() else {
				return;
			};
			let zoom = doc.current_zoom(node).max(0.01);
			let d = (Vec2::new(ev.x, ev.y) - track.start) / zoom;
			let dragging = doc.has_class(node, "swiping");
			if !dragging && d.x.abs().max(d.y.abs()) < SLOP {
				return;
			}
			let dir = match track.dir {
				Some(dir) => dir,
				None => {
					let dir = if d.x.abs() >= d.y.abs() {
						Dir::Left.along(d.x)
					} else {
						Dir::Up.along(d.y)
					};
					// The arena claims only what has an action; anything else
					// is the scroller's or the tap's.
					if st.spec.action(dir).is_empty() {
						st.track = None;
						return;
					}
					// Until the arena awards the press (its own slop), the node
					// stays put and the press may still turn out a tap.
					if !doc.gesture_won(node) {
						return;
					}
					track.dir = Some(dir);
					doc.add_class(node, "swiping");
					doc.add_class(node, &format!("swipe-{}", dir.name()));
					c.emit(doc, &format!("begin {}", dir.name()));
					dir
				},
			};
			if !dragging {
				// An open reveal pressed again: dragging it is a swipe too.
				doc.add_class(node, "swiping");
			}
			ev.stop();
			let moved = track.base + if dir.horizontal() { d.x } else { d.y };
			// Past the start, the opposite direction takes over only when it
			// has an action; otherwise the node holds at rest.
			let now = dir.along(moved);
			let (dir, offset) = if moved == 0.0 || now == dir {
				(dir, moved)
			} else if !st.spec.action(now).is_empty() {
				doc.remove_class(node, &format!("swipe-{}", dir.name()));
				doc.add_class(node, &format!("swipe-{}", now.name()));
				(now, moved)
			} else {
				(dir, 0.0)
			};
			track.dir = Some(dir);
			track.offset = offset;
			let r = doc.rect_now(node).raw();
			let extent = if dir.horizontal() { r.w } else { r.h } / zoom;
			let commit = (extent * f32::from(st.spec.commit.clamp(5, 95)) / 100.0).max(1.0);
			let reveal = st.spec.reveal(dir);
			let (shown, armed) = (reveal > 0.0 && offset.abs() >= reveal, offset.abs() >= commit);
			if (shown && !track.shown || armed && !track.armed)
				&& let Some(feel) = &c.feel
			{
				feel();
			}
			track.shown = shown;
			track.armed = armed;
			doc.toggle_class(node, "swipe-armed", armed);
			paint(doc, node, dir, offset, offset.abs() / commit);
		});
		let (s, c) = (state.clone(), cx.clone());
		doc.on_event(node, EventKind::PointerUp, move |doc, ev| {
			let mut st = s.borrow_mut();
			let st = &mut *st;
			let Some(track) = st.track.take() else { return };
			let Some(dir) = track.dir.filter(|_| doc.has_class(node, "swiping")) else {
				// A tap on an open reveal closes it, unless it pressed one of
				// the revealed controls.
				if st.open.is_some() && !on_control(doc, ev.target, node) {
					close(doc, st, &c, true);
				}
				return;
			};
			doc.remove_class(node, "swiping");
			let reveal = st.spec.reveal(dir);
			if track.armed && !st.spec.action(dir).is_empty() {
				if st.open.take().is_some() {
					doc.end_outside_press(node);
				}
				clear(doc, node);
				c.emit(doc, &format!("commit {} {}", dir.name(), st.spec.action(dir)));
			} else if reveal > 0.0 && track.offset.abs() >= reveal * 0.5 {
				clear(doc, node);
				doc.add_class(node, "swipe-open");
				doc.add_class(node, &format!("swipe-{}", dir.name()));
				paint(
					doc,
					node,
					dir,
					if dir.back() { -reveal } else { reveal },
					reveal / reveal.max(1.0),
				);
				if st.open != Some(dir) {
					if let Some(was) = st.open.replace(dir) {
						c.emit(doc, &format!("close {}", was.name()));
					}
					c.emit(doc, &format!("open {}", dir.name()));
					// Input anywhere else in the window, any pane, closes it,
					// and still reaches what it landed on.
					let (s, c) = (s.clone(), c.clone());
					doc.on_outside_press(node, move |doc| {
						if let Ok(mut st) = s.try_borrow_mut() {
							close(doc, &mut st, &c, true);
						}
					});
				}
				// Scrolling what holds the row closes it.
				let holder = doc
					.ancestors(node)
					.find(|&a| doc.user_scrollable(a).contains(&true));
				if let Some(scroller) = holder
					&& st.heard != Some(scroller)
				{
					st.heard = Some(scroller);
					let (s, c) = (s.clone(), c.clone());
					doc.on_event(scroller, EventKind::Scroll, move |doc, _| {
						if let Ok(mut st) = s.try_borrow_mut()
							&& st.track.is_none()
						{
							close(doc, &mut st, &c, true);
						}
					});
				}
			} else if st.open.is_some() {
				close(doc, st, &c, true);
			} else {
				clear(doc, node);
				c.emit(doc, &format!("cancel {}", dir.name()));
			}
		});
		for kind in [EventKind::PointerCancel, EventKind::LostPointerCapture, EventKind::KeyDown] {
			let (s, c) = (state.clone(), cx.clone());
			doc.on_event(node, kind, move |doc, ev| {
				if kind == EventKind::KeyDown && ev.key != Some(Key::Escape) {
					return;
				}
				let mut st = s.borrow_mut();
				let Some(Track { dir: Some(dir), .. }) = st.track.take() else {
					if kind == EventKind::KeyDown {
						close(doc, &mut st, &c, true);
					}
					return;
				};
				doc.remove_class(node, "swiping");
				if st.open.is_some() {
					// Back to the resting reveal.
					let reveal = st.spec.reveal(dir);
					paint(doc, node, dir, if dir.back() { -reveal } else { reveal }, 1.0);
				} else {
					clear(doc, node);
					c.emit(doc, &format!("cancel {}", dir.name()));
				}
			});
		}
		Self(state)
	}

	/// Replace the actions (the arena claims exactly the directions with
	/// one), or close an open reveal on request.
	pub(super) fn update(&self, doc: &mut Document, node: NodeId, spec: &Swiping) {
		let mut st = self.0.borrow_mut();
		if spec.close && st.open.take().is_some() {
			doc.end_outside_press(node);
			clear(doc, node);
		}
		if st.spec.actions != spec.actions {
			let claim = spec.eligibility();
			if claim.is_empty() {
				doc.remove_attr(node, "data-gesture-drag");
				st.track = None;
				if st.open.take().is_some() {
					doc.end_outside_press(node);
				}
				clear(doc, node);
			} else {
				doc.set_attr(node, "data-gesture-drag", claim);
			}
		}
		st.spec.clone_from(spec);
	}
}
