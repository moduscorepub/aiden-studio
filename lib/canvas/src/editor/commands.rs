//! [`Command`]s: names, menu labels, default keys, and running them.
//!
//! # Default keys
//!
//! In Aiden's keymap syntax (`cmd` is ⌘ on Apple keyboards and Ctrl on
//! PCs; `apple:`/`pc:` rows bind on one keyboard only):
//!
//! | Keys | Command |
//! |---|---|
//! | `v` `s` `h` `d` `shift+d` `e`/`x` `k` `a` `l` `p` `t` `r` `o` | select, lasso, hand, draw, highlight, eraser, laser, arrow, line, polygon, text, rectangle, ellipse |
//! | `q` | tool lock |
//! | `cmd+z`; `apple:shift+cmd+z`, `pc:ctrl+y` | undo; redo |
//! | `cmd+d`, `cmd+a` | duplicate, select all |
//! | `cmd+g` (a lone group: ungroup), `shift+cmd+g` | group, ungroup |
//! | `shift+l`, `shift+cmd+l` | lock |
//! | `]`, `[` | one step forward, one step back |
//! | `cmd+]`, `cmd+[` | to the front, to the back |
//! | `alt+a` `alt+h` `alt+d` | align left, centers, right |
//! | `alt+w` `alt+v` `alt+s` | align top, middles, bottom |
//! | `alt+shift+h`, `alt+shift+v` | distribute horizontally, vertically |
//! | `alt+f`, `alt+shift+f` | solid fill, pattern fill |
//! | `shift+h`, `shift+v` | flip horizontally, vertically |
//! | `shift+.`, `shift+,` | rotate 15° clockwise, counterclockwise |
//! | `shift+1`, `shift+2`, `shift+0` | fit all, fit selection, 100% |
//! | `cmd+=` `=`, `cmd+-` `-` | zoom in, zoom out |
//!
//! Mostly tldraw's keys. Paint order keeps the house keys (tldraw's `]`
//! goes to the front; here it steps, as in Keynote and Figma, with ⌘ for
//! all the way) and `x` stays an eraser beside tldraw's `e`. Digits alone
//! stay free. Delete, Backspace, the arrows (⌘: to the nearest shape that
//! way), Tab, Escape, Enter and Space are [`super::Editor::key_down`]'s,
//! not commands.

use aiden_math::DVec2;
use aiden_ui::{Key, KeyPress, Modifiers, Shortcut};

use super::{
	Command, Core, MenuFacts, Request, StyleEdit, Tool,
	arrange::{self, Edge, Order},
	clipboard, style,
	tools::Tools,
};
use crate::{
	camera::{self, Camera},
	geom::DRect,
	model::{Change, Kind, Meta, Op},
};

/// Padding around fitted content, view px.
const FIT_PAD: f64 = 64.0;

impl Command {
	/// The default chords on this platform's keyboard, as hosts report
	/// them (on PCs `cmd` and `ctrl` are the Ctrl key, reported as ⌘).
	fn chords(self) -> impl Iterator<Item = Shortcut> {
		let apple = cfg!(any(target_os = "macos", target_os = "ios"));
		self.keys().iter().filter_map(move |row| {
			let spelled = match (row.strip_prefix("apple:"), row.strip_prefix("pc:")) {
				(Some(keys), _) => apple.then_some(keys)?,
				(_, Some(keys)) => (!apple).then_some(keys)?,
				_ => row,
			};
			let mut chord: Shortcut = spelled.parse().ok()?;
			if !apple {
				chord.mods.primary |= chord.mods.secondary;
				chord.mods.secondary = false;
			}
			Some(chord)
		})
	}

	/// The first default chord as keycaps for this platform (`"⇧⌘Z"`,
	/// `"R"`); `None` without one.
	#[must_use]
	pub fn hint(self) -> Option<String> {
		let chord = self.chords().next()?;
		let apple = cfg!(any(target_os = "macos", target_os = "ios"));
		let caps = chord.caps();
		Some(if apple {
			caps.concat()
		} else {
			caps
				.iter()
				.map(|c| match c.as_ref() {
					"⌘" | "⌃" => aiden_i18n::tr!("shortcut.control"),
					"⇧" => aiden_i18n::tr!("shortcut.shift"),
					"⌥" => aiden_i18n::tr!("shortcut.alt"),
					other => std::borrow::Cow::Borrowed(other),
				})
				.collect::<Vec<_>>()
				.join("+")
		})
	}

	/// The command a key press runs by default on this platform.
	#[must_use]
	pub fn from_key(key: &Key, mods: Modifiers) -> Option<Self> {
		let mut presses = vec![KeyPress::new(*key, mods)];
		// Without the physical key, read a US keyboard's shifted digits and
		// symbols as their keys.
		if let Key::Char(c) = key
			&& let Some(base) = unshifted(*c)
		{
			presses.push(KeyPress::new(Key::Char(base), mods));
		}
		let chords: Vec<Shortcut> = presses.iter().flat_map(Shortcut::pressed).collect();
		Self::ALL
			.iter()
			.copied()
			.find(|c| c.chords().any(|k| chords.contains(&k)))
	}
}

/// The key a US keyboard types `c` on with Shift.
const fn unshifted(c: char) -> Option<char> {
	Some(match c {
		'!' => '1',
		'@' => '2',
		'#' => '3',
		'$' => '4',
		'%' => '5',
		'^' => '6',
		'&' => '7',
		'*' => '8',
		'(' => '9',
		')' => '0',
		'+' => '=',
		'_' => '-',
		'{' => '[',
		'}' => ']',
		'<' => ',',
		'>' => '.',
		_ => return None,
	})
}

/// What commands work on besides the core.
pub struct Cx<'a> {
	/// Shared state.
	pub core:   &'a mut Core,
	/// Tools.
	pub tools:  &'a mut Tools,
	/// The copied style.
	pub copied: &'a mut Option<Vec<StyleEdit>>,
}

/// Whether `command` would do something now.
#[must_use]
pub fn can(core: &Core, copied: bool, command: Command) -> bool {
	let selected = !core.selection.is_empty();
	let movable = || {
		core
			.roots(&core.selection)
			.into_iter()
			.filter(|&id| !core.locked(id))
			.count()
	};
	match command {
		Command::Tool(_)
		| Command::ToggleToolLock
		| Command::InsertImage
		| Command::ZoomIn
		| Command::ZoomOut
		| Command::ZoomReset => true,
		Command::Undo => core.history.can_undo() || core.editing.is_some(),
		Command::Redo => core.history.can_redo(),
		Command::Delete | Command::Duplicate | Command::CopyStyle | Command::ZoomToSelection => {
			selected
		},
		Command::Deselect => selected || core.focus.is_some(),
		Command::SelectAll => !core.doc.children(core.focus).is_empty(),
		Command::Group => {
			let ids = core.roots(&core.selection);
			lone_group(core).is_some()
				|| (ids.len() >= 2 && ids.iter().all(|&id| core.parent(id) == core.parent(ids[0])))
		},
		Command::Ungroup => core
			.selection
			.iter()
			.any(|&id| matches!(core.doc.shape(id).map(|s| &s.kind), Some(Kind::Group))),
		Command::ToggleLock => selected,
		Command::UnlockAll => arrange::any_locked(core),
		Command::PasteStyle => selected && copied,
		Command::BringToFront
		| Command::BringForward
		| Command::SendBackward
		| Command::SendToBack
		| Command::FlipH
		| Command::FlipV
		| Command::RotateCw
		| Command::RotateCcw => movable() > 0,
		Command::AlignLeft
		| Command::AlignCenter
		| Command::AlignRight
		| Command::AlignTop
		| Command::AlignMiddle
		| Command::AlignBottom
		| Command::StackH
		| Command::StackV
		| Command::Pack
		| Command::StretchH
		| Command::StretchV => movable() >= 2,
		Command::DistributeH | Command::DistributeV => movable() >= 3,
		Command::EditText => editable(core).is_some(),
		Command::Crop => super::crop::selected(core).is_some(),
		Command::ResetCrop => super::crop::cropped(core).is_some(),
		Command::ZoomToFit => !core.doc.children(None).is_empty(),
		Command::Look(look) => core.doc.meta().look != look,
		Command::Paper(paper) => core.doc.meta().paper != paper,
		Command::Fill(_) => true,
	}
}

/// The lone selected shape when it is an unlocked group ([`Command::Group`]
/// ungroups it).
fn lone_group(core: &Core) -> Option<crate::model::Id> {
	let [id] = core.selection.as_slice() else {
		return None;
	};
	let group = matches!(core.doc.shape(*id).map(|s| &s.kind), Some(Kind::Group));
	(group && !core.locked(*id)).then_some(*id)
}

/// The selected shape whose text [`Command::EditText`] edits.
fn editable(core: &Core) -> Option<crate::model::Id> {
	let [id] = core.selection.as_slice() else {
		return None;
	};
	let shape = core.doc.shape(*id)?;
	(!core.locked(*id) && shape.kind.text().is_some()).then_some(*id)
}

/// What the object menu offers.
#[must_use]
pub fn menu(core: &Core, copied: bool) -> MenuFacts {
	let n = core.selection.len();
	MenuFacts {
		selected:   n > 0,
		several:    n >= 2,
		many:       n >= 3,
		group:      core
			.selection
			.iter()
			.any(|&id| matches!(core.doc.shape(id).map(|s| &s.kind), Some(Kind::Group))),
		locked:     n > 0
			&& core
				.selection
				.iter()
				.all(|&id| core.doc.shape(id).is_some_and(|s| s.locked)),
		unlockable: arrange::any_locked(core),
		style:      copied,
		shapes:     !core.doc.children(None).is_empty(),
		image:      super::crop::selected(core).is_some(),
		cropped:    super::crop::cropped(core).is_some(),
	}
}

/// Flies the camera to `target`.
fn fly(core: &mut Core, target: Camera) {
	let room = core.room();
	core
		.motion
		.fly(&core.camera, target, false, core.now, &room);
}

/// Flies the camera to fit page area `bounds` with [`FIT_PAD`] around it,
/// zooming in no further than `max_zoom`.
pub fn frame(core: &mut Core, bounds: DRect, max_zoom: f64) {
	let target = camera::fit(bounds, core.view, FIT_PAD, max_zoom);
	fly(core, target);
}

/// Runs `command`; whether it applied.
pub fn run(cx: &mut Cx<'_>, command: Command) -> bool {
	let Cx { core, tools, copied } = cx;
	let core: &mut Core = core;
	match command {
		Command::Tool(tool) => {
			tools.set_tool(core, tool);
			return true;
		},
		Command::ToggleToolLock => {
			tools.toggle_lock();
			return true;
		},
		Command::Undo | Command::Redo => {
			tools.finish(core);
			// An open edit ends first, so its typing is the step undone; one
			// that vanished (an emptied new box) was the whole undo.
			if super::edit::end(core) {
				return true;
			}
			return if command == Command::Undo {
				core.undo()
			} else {
				core.redo()
			};
		},
		_ => {},
	}
	if !can(core, copied.is_some(), command) {
		return false;
	}
	tools.finish(core);
	// Everything but the camera leaves crop mode first.
	if !matches!(
		command,
		Command::ZoomIn
			| Command::ZoomOut
			| Command::ZoomToFit
			| Command::ZoomToSelection
			| Command::ZoomReset
	) {
		super::crop::end(core);
	}
	let center = core.view * 0.5;
	match command {
		Command::Delete => {
			let ids: Vec<_> = core
				.roots(&core.selection)
				.into_iter()
				.filter(|&id| !core.locked(id))
				.collect();
			core.mark();
			core.delete(&ids);
			core.mark();
			!ids.is_empty()
		},
		Command::Duplicate => !clipboard::duplicate(core).is_empty(),
		Command::SelectAll => {
			if !matches!(tools.tool(), Tool::Select | Tool::Lasso) {
				tools.set_tool(core, Tool::Select);
			}
			let ids: Vec<_> = core
				.doc
				.children(core.focus)
				.iter()
				.copied()
				.filter(|&id| !core.locked(id))
				.collect();
			core.set_selection(ids);
			true
		},
		Command::Deselect => {
			if let Some(group) = core.focus {
				core.focus = core.parent(group);
				core.set_selection(vec![group]);
			} else {
				core.set_selection(Vec::new());
			}
			true
		},
		Command::Group if lone_group(core).is_some() => arrange::ungroup(core),
		Command::Group => arrange::group(core),
		Command::Ungroup => arrange::ungroup(core),
		Command::ToggleLock => arrange::toggle_lock(core),
		Command::UnlockAll => arrange::unlock_all(core),
		Command::CopyStyle => {
			let first = core.leaves(&core.selection).first().copied();
			**copied = first.and_then(|id| core.doc.shape(id)).map(style::edits);
			copied.is_some()
		},
		Command::PasteStyle => {
			if let Some(edits) = copied.as_ref() {
				style::paste(core, edits);
			}
			true
		},
		Command::BringToFront => arrange::reorder(core, Order::Front),
		Command::BringForward => arrange::reorder(core, Order::Forward),
		Command::SendBackward => arrange::reorder(core, Order::Backward),
		Command::SendToBack => arrange::reorder(core, Order::Back),
		Command::AlignLeft => arrange::align(core, Edge::Left),
		Command::AlignCenter => arrange::align(core, Edge::Center),
		Command::AlignRight => arrange::align(core, Edge::Right),
		Command::AlignTop => arrange::align(core, Edge::Top),
		Command::AlignMiddle => arrange::align(core, Edge::Middle),
		Command::AlignBottom => arrange::align(core, Edge::Bottom),
		Command::DistributeH => arrange::distribute(core, true),
		Command::DistributeV => arrange::distribute(core, false),
		Command::StackH => arrange::stack(core, true),
		Command::StackV => arrange::stack(core, false),
		Command::Pack => arrange::pack(core),
		Command::StretchH => arrange::stretch(core, true),
		Command::StretchV => arrange::stretch(core, false),
		Command::RotateCw => arrange::rotate(core, true),
		Command::RotateCcw => arrange::rotate(core, false),
		Command::FlipH => arrange::flip(core, true),
		Command::FlipV => arrange::flip(core, false),
		Command::Crop => {
			if !matches!(tools.tool(), Tool::Select | Tool::Lasso) {
				tools.set_tool(core, Tool::Select);
			}
			super::crop::selected(core).is_some_and(|id| super::crop::begin(core, id))
		},
		Command::ResetCrop => super::crop::reset(core),
		Command::EditText => match editable(core) {
			Some(id) => {
				core.begin_edit(id, false);
				true
			},
			None => false,
		},
		Command::InsertImage => {
			let at = core.page(center);
			core.request(Request::PickImage { at });
			true
		},
		Command::ZoomIn | Command::ZoomOut => {
			let zoom = camera::step(core.camera.zoom, command == Command::ZoomIn);
			let target = core.camera.zoomed_about(center, zoom);
			fly(core, target);
			true
		},
		Command::ZoomReset => {
			let target = core.camera.zoomed_about(center, 1.0);
			fly(core, target);
			true
		},
		Command::ZoomToFit => {
			let all: Vec<_> = core.doc.children(None).to_vec();
			let bounds = all
				.iter()
				.map(|&id| core.doc.bounds(id))
				.reduce(|a, b| a.union(&b));
			match bounds {
				Some(bounds) => {
					frame(core, bounds, 1.0);
					true
				},
				None => false,
			}
		},
		Command::ZoomToSelection => {
			let sel = core.selection.clone();
			let bounds = sel
				.iter()
				.map(|&id| core.doc.bounds(id))
				.reduce(|a, b| a.union(&b));
			match bounds {
				Some(bounds) => {
					frame(core, bounds, 4.0);
					true
				},
				None => false,
			}
		},
		Command::Look(look) => set_meta(core, Meta { look, ..*core.doc.meta() }),
		Command::Paper(paper) => set_meta(core, Meta { paper, ..*core.doc.meta() }),
		// A fill style never refits text, so no measure is needed.
		Command::Fill(fill) => {
			style::set(core, tools.tool(), StyleEdit::FillStyle(fill), None);
			true
		},
		Command::Tool(_) | Command::ToggleToolLock | Command::Undo | Command::Redo => true,
	}
}

/// Replaces the document settings as one undo step.
fn set_meta(core: &mut Core, meta: Meta) -> bool {
	core.mark();
	core.commit(Change::from(Op::Meta(meta)));
	core.mark();
	true
}

/// The camera a smart magnify goes to: fit everything when at 100%, else
/// 100% about `at`.
#[must_use]
pub fn smart_target(core: &Core, at: DVec2) -> Camera {
	let room = core.room();
	if room.frame.is_some() {
		let (fit, most) = room.zooms();
		return if core.camera.zoom <= fit * 1.001 {
			core.camera.zoomed_about(at, (fit * 2.0).max(1.0).min(most))
		} else {
			Camera { zoom: fit, ..core.camera }
		};
	}
	let all: Vec<_> = core.doc.children(None).to_vec();
	let bounds = all
		.iter()
		.map(|&id| core.doc.bounds(id))
		.reduce(|a, b| a.union(&b));
	match bounds {
		Some(b) if (core.camera.zoom - 1.0).abs() < 1e-3 => camera::fit(b, core.view, FIT_PAD, 1.0),
		_ => core.camera.zoomed_about(at, 1.0),
	}
}

#[cfg(test)]
mod tests {
	use std::f64::consts::PI;

	use aiden_math::DVec2;
	use aiden_ui::{Key, Modifiers};

	use super::Command;
	use crate::{
		editor::{Editor, Tool},
		geom::DRect,
		model::{
			Arrow, Bind, FORMAT, Form, Geo, Heads, Id, Kind, Label, Route, Shape, Snapshot, Stroke,
			Terminal, ZIndex,
		},
	};

	const NONE: Modifiers = Modifiers {
		shift:     false,
		secondary: false,
		alt:       false,
		primary:   false,
		alt_right: false,
	};
	const SHIFT: Modifiers = Modifiers { shift: true, ..NONE };
	const ALT: Modifiers = Modifiers { alt: true, ..NONE };
	const CMD: Modifiers = Modifiers { primary: true, ..NONE };
	const SHIFT_CMD: Modifiers = Modifiers { shift: true, primary: true, ..NONE };

	/// Rectangle `id` (from 1) for each `(x, y, w, h)`, in paint order.
	fn rects(rects: &[(f64, f64, f64, f64)]) -> Vec<Shape> {
		let keys = ZIndex::n_between(None, None, rects.len());
		rects
			.iter()
			.zip(keys)
			.enumerate()
			.map(|(i, (&(x, y, w, h), index))| {
				let geo = Geo {
					form: Form::Rect,
					w,
					h,
					stroke: Stroke::default(),
					fill: None,
					label: Label::default(),
					fill_style: Default::default(),
					grown: DVec2::ZERO,
				};
				Shape { x, y, ..Shape::new(Id(i as u64 + 1), index, Kind::Geo(geo)) }
			})
			.collect()
	}

	fn editor(shapes: Vec<Shape>) -> Editor {
		Editor::new(Snapshot { format: FORMAT, shapes, ..Snapshot::default() }, 7)
	}

	/// Group `id` around `members` (their records rebased into it at 0, 0).
	fn grouped(mut shapes: Vec<Shape>, id: u64, members: &[u64]) -> Vec<Shape> {
		let top = shapes.iter().map(|s| s.index.clone()).max();
		let index = ZIndex::between(top.as_ref(), None);
		for s in &mut shapes {
			if members.contains(&s.id.0) {
				s.parent = Some(Id(id));
			}
		}
		shapes.push(Shape::new(Id(id), index, Kind::Group));
		shapes
	}

	fn frame(ed: &Editor, id: u64) -> DRect {
		ed.frame(Id(id)).expect("shape exists")
	}

	fn selected(ed: &Editor) -> Vec<u64> {
		ed.selection().iter().map(|id| id.0).collect()
	}

	fn close(a: f64, b: f64) -> bool {
		(a - b).abs() < 1e-6
	}

	fn select(ed: &mut Editor, ids: &[u64]) {
		ed.select(&ids.iter().map(|&id| Id(id)).collect::<Vec<_>>());
	}

	#[test]
	fn distributing_evens_the_gaps_and_leaves_a_spanning_shape_out() {
		let mut ed = editor(rects(&[
			(0.0, 0.0, 100.0, 50.0),
			(110.0, 0.0, 20.0, 50.0),
			(400.0, 0.0, 60.0, 50.0),
			(-50.0, 100.0, 600.0, 20.0),
		]));
		select(&mut ed, &[1, 2, 3, 4]);
		assert!(ed.run(Command::DistributeH));
		// The banner spans the rest, so 1 and 3 bound it: 300 between them
		// less 20 of shape is two gaps of 140.
		assert!(close(frame(&ed, 2).x, 240.0), "{:?}", frame(&ed, 2));
		assert!(close(frame(&ed, 4).x, -50.0), "the spanning shape stays");
		assert!(close(frame(&ed, 1).x, 0.0) && close(frame(&ed, 3).x, 400.0));
	}

	#[test]
	fn stacking_lines_shapes_up_a_gap_apart_in_their_order() {
		let mut ed = editor(rects(&[
			(300.0, 0.0, 50.0, 50.0),
			(0.0, 40.0, 100.0, 30.0),
			(120.0, 90.0, 20.0, 20.0),
		]));
		select(&mut ed, &[1, 2, 3]);
		assert!(ed.run(Command::StackH));
		let gap = super::arrange::GAP;
		assert!(close(frame(&ed, 2).x, 0.0), "the first stays");
		assert!(close(frame(&ed, 3).x, 100.0 + gap));
		assert!(close(frame(&ed, 1).x, 120.0 + 2.0 * gap));
		assert!(close(frame(&ed, 3).y, 90.0), "the other axis stays");
		assert!(ed.run(Command::StackV));
		// Now 1 (top 0, 50 tall), 2 (top 40, 30 tall), 3 (top 90).
		assert!(close(frame(&ed, 1).y, 0.0));
		assert!(close(frame(&ed, 2).y, 50.0 + gap) && close(frame(&ed, 3).y, 80.0 + 2.0 * gap));
		select(&mut ed, &[1]);
		assert!(!ed.can(Command::StackV), "one shape is no stack");
	}

	#[test]
	fn a_bound_arrow_follows_its_shapes_instead_of_taking_a_place() {
		let mut shapes = rects(&[(0.0, 0.0, 50.0, 50.0), (300.0, 0.0, 50.0, 50.0)]);
		let end = |target: u64| Terminal {
			point: DVec2::ZERO,
			bind:  Some(Bind { target: Id(target), anchor: DVec2::splat(0.5), precise: false }),
		};
		let arrow = Arrow {
			start:     end(1),
			end:       end(2),
			route:     Route::Straight,
			bend:      None,
			waypoints: Vec::new(),
			stroke:    Stroke::default(),
			heads:     Heads::default(),
			label:     String::new(),
			label_at:  0.5,
		};
		shapes.push(Shape::new(
			Id(3),
			ZIndex::between(Some(&shapes[1].index), None),
			Kind::Arrow(arrow),
		));
		let mut ed = editor(shapes);
		select(&mut ed, &[1, 2, 3]);
		assert!(ed.run(Command::StackH));
		assert!(close(frame(&ed, 2).x, 50.0 + super::arrange::GAP), "{:?}", frame(&ed, 2));
		let Some(Kind::Arrow(a)) = ed.core.doc.shape(Id(3)).map(|s| &s.kind) else {
			panic!("the arrow stays");
		};
		assert!(a.end.bind.is_some(), "still bound");
	}

	#[test]
	fn packing_tiles_without_overlap_about_the_old_center() {
		let mut ed = editor(rects(&[
			(0.0, 0.0, 100.0, 100.0),
			(500.0, 0.0, 100.0, 50.0),
			(0.0, 500.0, 50.0, 50.0),
			(500.0, 500.0, 100.0, 100.0),
		]));
		let center = DVec2::splat(300.0);
		select(&mut ed, &[1, 2, 3, 4]);
		assert!(ed.run(Command::Pack));
		let boxes: Vec<DRect> = (1..=4).map(|id| frame(&ed, id)).collect();
		for (i, a) in boxes.iter().enumerate() {
			for b in &boxes[i + 1..] {
				assert!(!a.outset(-0.5).touches(&b.outset(-0.5)), "{a:?} overlaps {b:?}");
			}
		}
		let all = boxes
			.iter()
			.copied()
			.reduce(|a, b| a.union(&b))
			.expect("boxes");
		assert!(all.center().distance(center) < 1e-6, "{all:?}");
		assert!(all.w < 600.0 && all.h < 600.0, "tighter than before: {all:?}");
	}

	#[test]
	fn stretching_fills_the_union_span_but_leaves_turned_shapes() {
		let mut shapes =
			rects(&[(0.0, 0.0, 100.0, 50.0), (150.0, 100.0, 50.0, 50.0), (0.0, 300.0, 40.0, 40.0)]);
		shapes[2].rotation = 0.3;
		let turned = shapes[2].clone();
		let mut ed = editor(shapes);
		select(&mut ed, &[1, 2, 3]);
		let span = ed.core.union_frame(&[Id(1), Id(2), Id(3)]).expect("boxes");
		assert!(ed.run(Command::StretchH));
		for id in [1, 2] {
			let r = frame(&ed, id);
			assert!(close(r.x, span.x) && close(r.w, span.w), "{id}: {r:?}");
		}
		assert!(close(frame(&ed, 1).h, 50.0), "the height stays");
		assert_eq!(ed.core.doc.shape(Id(3)), Some(&turned), "a turned shape would shear");
	}

	#[test]
	fn rotating_steps_fifteen_degrees_landing_on_the_steps() {
		let step = PI / 12.0;
		let mut shapes = rects(&[(0.0, 0.0, 100.0, 50.0)]);
		shapes[0].rotation = 0.1;
		let mut ed = editor(shapes);
		select(&mut ed, &[1]);
		let center = frame(&ed, 1).center();
		let rotation = |ed: &Editor| ed.core.doc.shape(Id(1)).expect("shape").rotation;
		assert!(ed.run(Command::RotateCw));
		assert!(close(rotation(&ed), step), "onto the next step");
		assert!(ed.run(Command::RotateCw));
		assert!(close(rotation(&ed), 2.0 * step));
		assert!(ed.run(Command::RotateCcw));
		assert!(close(rotation(&ed), step));
		assert!(frame(&ed, 1).center().distance(center) < 1e-6, "about its center");
		assert_eq!(Command::from_key(&Key::Char('>'), SHIFT), Some(Command::RotateCw));
		assert_eq!(Command::from_key(&Key::Char('<'), SHIFT), Some(Command::RotateCcw));
	}

	#[test]
	fn the_group_command_ungroups_a_lone_group() {
		let shapes = rects(&[(0.0, 0.0, 50.0, 50.0), (100.0, 0.0, 50.0, 50.0)]);
		let mut ed = editor(grouped(shapes, 10, &[1, 2]));
		select(&mut ed, &[10]);
		assert!(ed.can(Command::Group));
		assert!(ed.run(Command::Group));
		assert!(ed.core.doc.shape(Id(10)).is_none());
		assert_eq!(selected(&ed), [1, 2], "the members stay selected");
		assert!(ed.run(Command::Group), "and group again");
		assert_eq!(ed.selection().len(), 1);
		assert_ne!(selected(&ed), [10], "a new group");
	}

	#[test]
	fn unlock_all_frees_every_locked_shape() {
		let mut shapes = rects(&[(0.0, 0.0, 50.0, 50.0), (100.0, 0.0, 50.0, 50.0)]);
		shapes[0].locked = true;
		shapes[1].locked = true;
		let mut ed = editor(shapes);
		assert!(ed.menu().unlockable && ed.can(Command::UnlockAll));
		assert!(ed.run(Command::UnlockAll));
		assert!(ed.core.doc.records().shapes().all(|s| !s.locked));
		assert!(!ed.can(Command::UnlockAll), "nothing left locked");
		assert!(ed.run(Command::Undo));
		assert!(ed.core.doc.records().shapes().all(|s| s.locked), "one undo step");
	}

	#[test]
	fn select_all_takes_up_the_select_tool() {
		let mut ed = editor(rects(&[(0.0, 0.0, 50.0, 50.0)]));
		ed.run(Command::Tool(Tool::Draw));
		assert!(ed.run(Command::SelectAll));
		assert_eq!(ed.tool(), Tool::Select);
		assert_eq!(selected(&ed), [1]);
		ed.run(Command::Tool(Tool::Lasso));
		ed.run(Command::SelectAll);
		assert_eq!(ed.tool(), Tool::Lasso, "the lasso selects too");
	}

	#[test]
	fn tab_steps_through_shapes_in_reading_order_and_wraps() {
		// Two rows (centers within 100 of each other read as one).
		let mut shapes = rects(&[
			(400.0, 10.0, 50.0, 50.0),
			(0.0, 300.0, 50.0, 50.0),
			(0.0, 0.0, 50.0, 50.0),
			(200.0, 40.0, 50.0, 50.0),
		]);
		shapes[3].locked = true;
		let mut ed = editor(shapes);
		let mut order = Vec::new();
		for _ in 0..5 {
			assert!(ed.key_down(&Key::Tab, NONE));
			order.extend(selected(&ed));
		}
		assert_eq!(order, [3, 4, 1, 2, 3], "locked shapes are reachable, to unlock");
		assert!(ed.key_down(&Key::Tab, SHIFT));
		assert_eq!(selected(&ed), [2]);
		ed.run(Command::Tool(Tool::Draw));
		assert!(!ed.key_down(&Key::Tab, NONE), "drawing tools let Tab move focus");
		assert!(!editor(Vec::new()).key_down(&Key::Tab, NONE), "nothing to step to");
	}

	#[test]
	fn tab_brings_a_shape_out_of_view_into_it() {
		let mut ed = editor(rects(&[(0.0, 0.0, 50.0, 50.0), (5000.0, 5000.0, 50.0, 50.0)]));
		ed.set_view(DVec2::new(800.0, 600.0));
		select(&mut ed, &[1]);
		ed.key_down(&Key::Tab, NONE);
		assert_eq!(selected(&ed), [2]);
		ed.tick(10_000.0);
		let r = frame(&ed, 2);
		let (lo, hi) = (ed.core.page(DVec2::ZERO), ed.core.page(ed.core.view));
		assert!(DRect::from_corners(lo, hi).contains_rect(&r));
	}

	#[test]
	fn command_arrows_select_the_nearest_shape_that_way() {
		let mut ed = editor(rects(&[
			(0.0, 0.0, 50.0, 50.0),
			(300.0, 10.0, 50.0, 50.0),
			(150.0, 150.0, 50.0, 50.0),
			(0.0, 400.0, 50.0, 50.0),
		]));
		select(&mut ed, &[1]);
		let before = ed.core.doc.shape(Id(1)).cloned();
		assert!(ed.key_down(&Key::Right, CMD));
		assert_eq!(selected(&ed), [2], "in line beats nearer but diagonal");
		assert_eq!(ed.core.doc.shape(Id(1)).cloned(), before, "no nudge");
		assert!(ed.key_down(&Key::Left, CMD));
		assert_eq!(selected(&ed), [1]);
		assert!(ed.key_down(&Key::Down, CMD));
		assert_eq!(selected(&ed), [4]);
		assert!(!ed.key_down(&Key::Down, CMD), "nothing further down");
		assert_eq!(selected(&ed), [4]);
	}

	#[test]
	fn command_shift_arrows_go_into_a_group_and_back_out() {
		let shapes = rects(&[(0.0, 0.0, 50.0, 50.0), (100.0, 0.0, 50.0, 50.0)]);
		let mut ed = editor(grouped(shapes, 10, &[1, 2]));
		select(&mut ed, &[10]);
		assert!(ed.key_down(&Key::Down, SHIFT_CMD));
		assert_eq!(selected(&ed), [1], "the first child");
		assert!(ed.key_down(&Key::Tab, NONE));
		assert_eq!(selected(&ed), [2], "Tab stays inside the group");
		assert!(ed.key_down(&Key::Up, SHIFT_CMD));
		assert_eq!(selected(&ed), [10]);
		assert!(!ed.key_down(&Key::Up, SHIFT_CMD), "already at the top");
	}

	#[test]
	fn default_keys_follow_tldraw() {
		let key = |c: char, m: Modifiers| Command::from_key(&Key::Char(c), m);
		assert_eq!(key('h', NONE), Some(Command::Tool(Tool::Hand)));
		assert_eq!(key('d', SHIFT), Some(Command::Tool(Tool::Highlight)));
		assert_eq!(key('e', NONE), Some(Command::Tool(Tool::Eraser)));
		assert_eq!(key('x', NONE), Some(Command::Tool(Tool::Eraser)));
		assert_eq!(key('l', SHIFT), Some(Command::ToggleLock));
		assert_eq!(key('a', ALT), Some(Command::AlignLeft));
		assert_eq!(key('h', ALT), Some(Command::AlignCenter));
		assert_eq!(key('v', ALT), Some(Command::AlignMiddle));
		assert_eq!(key('h', Modifiers { shift: true, ..ALT }), Some(Command::DistributeH));
		assert_eq!(key('h', SHIFT), Some(Command::FlipH));
		assert_eq!(key('v', SHIFT), Some(Command::FlipV));
		assert_eq!(key('=', NONE), Some(Command::ZoomIn));
		assert_eq!(key('-', NONE), Some(Command::ZoomOut));
		assert_eq!(key('l', NONE), Some(Command::Tool(Tool::Line)), "Shift makes the difference");
		assert_eq!(key('n', NONE), Some(Command::Tool(Tool::Geo(Form::Note))));
		for command in Command::ALL {
			for row in command.keys() {
				let spelled = row.trim_start_matches("apple:").trim_start_matches("pc:");
				assert!(spelled.parse::<aiden_ui::Shortcut>().is_ok(), "{row}");
			}
		}
		if cfg!(target_os = "macos") {
			assert_eq!(Command::Tool(Tool::Highlight).hint().as_deref(), Some("⇧D"));
			assert_eq!(Command::AlignLeft.hint().as_deref(), Some("⌥A"));
		}
	}
}
