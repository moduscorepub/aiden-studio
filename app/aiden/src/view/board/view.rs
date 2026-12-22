//! A board block's mounted renderer: `board.luau` in the pane body over the
//! unified `board` capability (`ui.cap`), through the shared bundled-UI route
//! (a local VM on native/iOS clients, the block's own host's connection-private
//! VM in the browser). Focus and scrolling stay native: `.bd-lanes` takes the
//! board's keys through Aiden's keymap ([`super::applies`]), and focus/scroll
//! requests land here once the renderer's nodes exist.

use serde_json::{Map, Value, json};
use aiden_board::LaneId;
use aiden_i18n::tr;
use aiden_ui::{Document, EventKind, NodeId, ScrollBlock};
use aiden_extensions::replica::{UiEvent, cap::Access};

use super::{BOARD, model::Phase};
use crate::{
	plugins::ops::lua_id,
	session::{Pane, board::BoardBlock, hosts},
	view::{Aiden, bundled::BundledView, keymap::BoardChord},
};

/// One board block's mounted renderer.
pub struct BoardView {
	/// The block.
	pub id:   u64,
	/// The pane body it renders into.
	body:     NodeId,
	/// The bundle, once the first sync mounted it.
	bundle:   Option<BundledView>,
	/// The model revision last pushed to `bundle`.
	shown:    Option<u64>,
	/// The inline edit whose field last took focus.
	focused:  Option<String>,
	/// The cards' area the scroll listener is on.
	scroller: Option<NodeId>,
	/// The lane last reported as onscreen to `board.luau`.
	onscreen: Option<LaneId>,
}

/// How far under the top of the cards' area a section must reach to count
/// as the one on screen (px): the lane chips' shadow covers the rest.
const SECTION_SLACK: f32 = 24.0;

impl BoardView {
	/// An empty renderer in pane body `body`; the next sync mounts it.
	pub(super) const fn new(id: u64, body: NodeId) -> Self {
		Self { id, body, bundle: None, shown: None, focused: None, scroller: None, onscreen: None }
	}

	/// The renderer's root node.
	fn root(&self) -> Option<NodeId> {
		self.bundle.as_ref().map(BundledView::root)
	}

	/// The first node under the renderer matching `selector`.
	pub(super) fn node(&self, ui: &Document, selector: &str) -> Option<NodeId> {
		ui.query_all_in(self.root()?, selector)
			.ok()?
			.first()
			.copied()
	}

	/// Whether the renderer shows a node matching `selector`.
	#[cfg(native)]
	pub(super) fn holds_nodes(&self, ui: &Document, selector: &str) -> bool {
		self.node(ui, selector).is_some()
	}

	/// Whether keyboard focus is inside the block.
	pub fn holds_focus(&self, ui: &Document) -> bool {
		self.root().is_some_and(|root| {
			ui.focused()
				.is_some_and(|f| f == root || ui.ancestors(f).any(|a| a == root))
		})
	}

	/// Whether the cards' area (no field in it) holds the keys.
	pub(super) fn cards_hold_keys(&self, ui: &Document) -> bool {
		let (Some(f), Some(lanes)) = (ui.focused(), self.node(ui, ".bd-lanes")) else {
			return false;
		};
		(f == lanes || ui.ancestors(f).any(|a| a == lanes))
			&& ui.closest(f, "input,textarea").is_none()
	}

	/// Gives the cards' area keyboard focus.
	pub fn focus(&self, ui: &mut Document) {
		if let Some(lanes) = self.node(ui, ".bd-lanes") {
			ui.focus(lanes);
		}
	}
}

/// Labels passed to `board.luau` at mount/update (absent optionals omitted).
pub(super) fn labels() -> Value {
	let titled = |chord: BoardChord| super::chord_title(chord);
	json!({
		"board": tr!("blocks.board.board"),
		"boardMenu": tr!("blocks.board.board_menu"),
		"filter": tr!("blocks.board.filter"),
		"filterCards": tr!("blocks.board.filter_cards"),
		"newFile": tr!("blocks.board.new_file"),
		"newFileHint": tr!("blocks.board.written_with_the_first_change"),
		"lanes": tr!("blocks.board.lanes"),
		"addLane": tr!("blocks.board.add_lane"),
		"addCard": tr!("blocks.board.add_card"),
		"cardDetails": tr!("blocks.board.card_details"),
		"close": tr!("blocks.board.close_esc"),
		"closeDetails": tr!("blocks.board.close_details"),
		"done": tr!("blocks.board.done"),
		"title": tr!("blocks.board.title"),
		"cardTitle": tr!("blocks.board.card_title"),
		"laneTitle": tr!("blocks.board.lane_title"),
		"newLane": tr!("blocks.board.new_lane"),
		"subtasks": tr!("blocks.board.subtasks"),
		"addSubtask": tr!("blocks.board.add_subtask"),
		"notes": tr!("blocks.board.notes"),
		"notesHint": tr!("blocks.board.notes_in_markdown_lines_are_subtasks"),
		"loading": tr!("blocks.board.loading"),
		"retry": tr!("blocks.board.retry"),
		"openMarkdown": tr!("blocks.board.open_as_markdown"),
		"fold": tr!("blocks.board.fold_section"),
		"doneLane": tr!("blocks.board.done_lane_cards_moved_here_are_marked_done"),
		"newCardTop": tr!("blocks.board.new_card_at_the_top"),
		"laneMenu": tr!("blocks.board.lane_menu"),
		"lane": tr!("blocks.board.lane"),
		"noLanes": tr!("blocks.board.no_lanes_yet"),
		"noLanesHint": tr!("blocks.board.lanes_are_the_file_s_headings_cards_are_the"),
		"template": tr!("blocks.board.todo_doing_done"),
		"tags": tr!("blocks.board.tags"),
		"newTag": tr!("blocks.board.new_tag"),
		"tagHint": tr!("blocks.board.docs"),
		"remove": tr!("blocks.board.remove"),
		"due": tr!("blocks.board.due_date"),
		"today": tr!("blocks.board.today"),
		"tomorrow": tr!("blocks.board.tomorrow"),
		"yesterday": tr!("blocks.board.yesterday"),
		"week": tr!("blocks.board.in_a_week"),
		"noDue": tr!("blocks.board.no_due_date"),
		"move": tr!("blocks.board.move"),
		"moveCard": tr!("blocks.board.move_card"),
		"toTop": tr!("blocks.board.to_the_top"),
		"toBottom": tr!("blocks.board.to_the_bottom"),
		"delete": tr!("blocks.board.delete"),
		"markDone": tr!("blocks.board.mark_done"),
		"markOpen": tr!("blocks.board.mark_open"),
		"markDoneSpace": tr!("blocks.board.mark_done_space"),
		"markOpenSpace": tr!("blocks.board.mark_open_space"),
		"untitled": tr!("blocks.board.untitled"),
		"tasks": tr!("blocks.board.tasks"),
		"hasNotes": tr!("blocks.board.has_notes"),
		"showAs": tr!("blocks.board.show_as"),
		"viewBoard": crate::session::board::View::Board.label(),
		"viewList": crate::session::board::View::List.label(),
		"hideDone": titled(BoardChord::HideDone),
		"switchView": titled(BoardChord::SwitchView),
		"newCard": tr!("blocks.board.new_card"),
		"inLane": tr!("blocks.board.in_lane", lane = "__VAL__"),
		"tagTitle": tr!("blocks.board.tag_2", tag = "__VAL__"),
		"dueTitle": tr!("blocks.board.due_due", due = "__VAL__"),
		"countOpenDone": tr!("blocks.board.open_open_done_done", open = "__OPEN__", done = "__DONE__"),
		"countHidden": tr!("blocks.board.open_open_done_done_hidden", open = "__OPEN__", done = "__DONE__"),
		"subsCount": tr!("blocks.board.done_all", done = "__DONE__", all = "__ALL__"),
		"subsTitle": tr!("blocks.board.done_of_all_subtasks_done", done = "__DONE__", all = "__ALL__"),
	})
}

/// Builds the thin metadata props `board.luau` reads on mount/update.
pub(super) fn props_json(
	id: u64,
	phase: &Phase,
	block: &BoardBlock,
	phone: bool,
	mirror: Option<Value>,
) -> Value {
	let d = super::api::today();
	let path = crate::session::display_path(&block.path);
	let dir = block
		.path
		.parent()
		.map(crate::session::display_path)
		.filter(|d| !d.is_empty())
		.map(|d| format!("{d}/"))
		.unwrap_or_default();
	let view = if phone {
		crate::session::board::View::List
	} else {
		block.view
	};
	let mut map = Map::new();
	map.insert("pane".into(), json!(lua_id(id)));
	map.insert("path".into(), json!(path));
	map.insert("dir".into(), json!(dir));
	map.insert("name".into(), json!(block.name()));
	map.insert("view".into(), json!(view.code()));
	map.insert("hideDone".into(), json!(block.hide_done));
	map.insert("phone".into(), json!(phone));
	map.insert("phase".into(), json!(phase.code()));
	map.insert("today".into(), json!({ "year": d.year, "month": d.month, "day": d.day }));
	map.insert("labels".into(), labels());
	if let Phase::Failed(reason) = phase {
		map.insert(
			"errorTitle".into(),
			json!(tr!(
				"blocks.board.can_t_open_name",
				name = aiden_i18n::Arg::display(&block.name())
			)),
		);
		map.insert("error".into(), json!(reason));
	}
	if let Some(mirror) = mirror {
		map.insert("mirror".into(), mirror);
	}
	Value::Object(map)
}

/// Delivers a host-initiated UI event to block `id`'s `board.luau` instance
/// and immediately drains any synchronous UI mirror/effect responses.
pub(super) fn dispatch_event(app: &mut Aiden, id: u64, key: &str, name: &str, value: &str) -> bool {
	let ev = UiEvent::named(key, name, value);
	let Aiden { ui, stage, session, .. } = app;
	let sent = stage
		.registered_mut::<BoardView>(id)
		.and_then(|view| view.bundle.as_mut())
		.is_some_and(|bundle| bundle.event(ui, session, &ev));
	if sent {
		super::model::drain(app);
	}
	sent
}

/// Brings block `id`'s renderer up to its model: mounts the bundle with a
/// leased `board`/`board.write` capability, updates props when the model
/// moved on, and lands focus and scroll requests.
pub(super) fn sync(app: &mut Aiden, id: u64) {
	let Some(block) = app.session.pane(id).and_then(Pane::board).cloned() else {
		return;
	};
	let phone = crate::view::phone::on(app);
	let sink = app.boards.models.sink(id);
	let (revision, phase, mirror_json, edit_sig) = {
		let Some(m) = app.boards.models.get(id) else {
			return;
		};
		let edit_sig = m.mirror.editing.as_ref().map(|kind| {
			format!("{kind}:{:?}:{:?}:{:?}", m.mirror.edit_card, m.mirror.edit_lane, m.mirror.edit_at)
		});
		(m.revision, m.phase.clone(), m.mirror.to_json(), edit_sig)
	};
	let Aiden { ui, stage, session, boards, capabilities, replica_feel, .. } = app;
	boards.models.ensure_cap(capabilities);
	let Some(view) = stage.registered_mut::<BoardView>(id) else {
		return;
	};
	if view.shown != Some(revision) {
		let _span = tracing::trace_span!("board_render", id).entered();
		let mirror = view.bundle.is_none().then_some(mirror_json);
		let props = props_json(id, &phase, &block, phone, mirror);
		match &mut view.bundle {
			Some(bundle) => bundle.update(ui, session, props),
			None => {
				let host = hosts::host_of(id);
				let access = Access::new("aiden.board", "board", u64::from(host), Some(id), vec![
					String::from("board"),
					String::from("board.write"),
				]);
				let caps = capabilities.lease(access);
				match BundledView::mount(
					ui,
					session,
					host,
					view.body,
					&BOARD,
					props,
					sink,
					crate::view::replica::host(Default::default(), caps, replica_feel),
				) {
					Ok(bundle) => {
						ui.attach_component_sheets(bundle.root(), "board", [&super::SHEET]);
						view.bundle = Some(bundle);
					},
					Err(error) => tracing::warn!(id, %error, "board renderer did not mount"),
				}
			},
		}
		view.shown = Some(revision);
	}
	let lanes = view.node(ui, ".bd-lanes");
	if let Some(lanes) = lanes
		&& view.scroller != Some(lanes)
	{
		let queue = boards.models.queue.clone();
		let wake = boards.models.wake.clone();
		ui.on_event(lanes, EventKind::Scroll, move |_, _| {
			let mut q = queue.borrow_mut();
			if !q
				.iter()
				.any(|(pane, op, _)| *pane == id && op == "scrolled")
			{
				q.push_back((id, String::from("scrolled"), String::new()));
				wake.wake();
			}
		});
		view.scroller = Some(lanes);
	}
	let Some(m) = boards.models.get_mut(id) else {
		return;
	};
	if let Some(lane) = m.jump
		&& let Some(section) = view.node(ui, &format!(".bd-lane[data-lane=\"{}\"]", lane.0))
	{
		ui.scroll_into_view(section, ScrollBlock::Start);
		m.jump = None;
	}
	if edit_sig.is_none() {
		view.focused = None;
	} else if view.focused != edit_sig
		&& let Some(field) = view.node(ui, ".bd-edit")
	{
		ui.focus(field);
		ui.select_input(field);
		view.focused = edit_sig;
		m.refocus = false;
	}
	if m.refocus && m.mirror.editing.is_none() && (ui.focused().is_none() || view.holds_focus(ui)) {
		if let Some(lanes) = view.node(ui, ".bd-lanes") {
			ui.focus(lanes);
			m.refocus = false;
		}
	} else if m.refocus && m.mirror.editing.is_none() {
		m.refocus = false;
	}
	if m.reveal
		&& let Some(node) = view
			.node(ui, ".bd-card.cur")
			.or_else(|| view.node(ui, ".bd-lane.cur"))
	{
		ui.scroll_into_view(node, ScrollBlock::Nearest);
		m.reveal = false;
	}
}

/// The cards' area scrolled: notifies `board.luau` when the section under the
/// lane chips changed.
pub(super) fn follow_scroll(app: &mut Aiden, id: u64) {
	let Some(view) = app.stage.registered::<BoardView>(id) else {
		return;
	};
	let Some(lanes) = view.node(&app.ui, ".bd-lanes") else {
		return;
	};
	let sections = app
		.ui
		.query_all_in(lanes, ".bd-lane[data-lane]")
		.unwrap_or_default();
	let top = app.ui.rect(lanes).raw().y + SECTION_SLACK;
	let mut on = None;
	for section in sections {
		let r = app.ui.rect(section).raw();
		if r.y + r.h > top {
			on = app
				.ui
				.attr(section, "data-lane")
				.and_then(|v| v.text()?.parse::<u64>().ok())
				.map(LaneId);
			break;
		}
	}
	if let Some(lane) = on
		&& app
			.stage
			.registered::<BoardView>(id)
			.is_some_and(|v| v.onscreen != Some(lane))
	{
		if let Some(view) = app.stage.registered_mut::<BoardView>(id) {
			view.onscreen = Some(lane);
		}
		dispatch_event(app, id, "board", "scroll", &lane.0.to_string());
	}
}

/// Takes block `id`'s renderer down (the block left this window's stage);
/// the model and its file stay with the provider.
pub(super) fn detach(app: &mut Aiden, id: u64) {
	let Aiden { ui, stage, session, .. } = app;
	if let Some(bundle) = stage
		.registered_mut::<BoardView>(id)
		.and_then(|view| view.bundle.take())
	{
		bundle.unmount(ui, session);
	}
}

/// The block took focus: its cards take the keys unless something in the
/// block (the inline editor, the filter, the details) holds them.
pub(super) fn focus(app: &mut Aiden, id: u64) {
	let Aiden { ui, stage, .. } = app;
	if let Some(view) = stage.registered::<BoardView>(id)
		&& !view.holds_focus(ui)
	{
		view.focus(ui);
	}
}

/// Lane `lane`'s ⋯ button in block `id`'s renderer.
pub(super) fn lane_button(app: &Aiden, id: u64, lane: LaneId) -> Option<NodeId> {
	app.stage
		.registered::<BoardView>(id)?
		.node(&app.ui, &format!(".bd-lane[data-lane=\"{}\"] .bd-lmore", lane.0))
}

/// Focuses block `id`'s filter, its text selected.
pub(super) fn focus_filter(app: &mut Aiden, id: u64) {
	let Some(filter) = app
		.stage
		.registered::<BoardView>(id)
		.and_then(|view| view.node(&app.ui, ".bd-find input"))
	else {
		return;
	};
	app.ui.focus(filter);
	app.ui.select_input(filter);
}

#[cfg(all(test, native))]
mod tests {
	use std::{cell::Cell, rc::Rc};

	use aiden_ui::InputEvent;
	use aiden_extensions::replica::{
		Instance,
		cap::{Access, Caps},
	};

	use super::{
		super::{
			BOARD,
			cap::BoardCap,
			model::{BoardModel, Phase},
		},
		props_json,
	};
	use crate::{
		session::{Session, board::BoardBlock, hosts},
		settings::Settings,
		view::Aiden,
	};

	fn app() -> Aiden {
		Aiden::new(Session::new(Settings::default(), std::env::temp_dir(), true))
	}

	fn one(app: &Aiden, root: aiden_ui::NodeId, selector: &str) -> aiden_ui::NodeId {
		let found = app.ui.query_all_in(root, selector).unwrap();
		assert_eq!(found.len(), 1, "{selector}");
		found[0]
	}

	fn mount_with_cap(
		app: &mut Aiden,
		m: &BoardModel,
		block: &BoardBlock,
	) -> (Instance, Rc<BoardCap>) {
		let body = app.ui.body();
		let cap = Rc::new(BoardCap::default());
		cap.refresh(std::iter::once(m));
		let caps = Caps::default();
		caps.grant("board", cap.clone());
		let host = u64::from(hosts::host_of(m.id));
		let access = Access::new("aiden.board", "board", host, Some(m.id), vec![
			String::from("board"),
			String::from("board.write"),
		]);
		let host = crate::view::replica::host(
			Default::default(),
			caps.lease(access),
			&Rc::new(Cell::new(false)),
		);
		let props = props_json(m.id, &Phase::Ready, block, false, Some(m.mirror.to_json()));
		let instance = Instance::mount_with(BOARD.script(), &mut app.ui, body, props, host).unwrap();
		assert!(instance.enabled(), "{}", app.ui.text_content(instance.root()));
		(instance, cap)
	}

	#[test]
	fn board_luau_keeps_a_composing_card_editor_across_a_lane_move() {
		let mut app = app();
		let block = BoardBlock::new("tasks.md".into());
		let mut m = BoardModel::ready("## First\n- [ ] One\n- [ ] Two\n## Next\n- [ ] Three\n");
		let card = m.board.lanes[0].cards[0].id;
		m.mirror.editing = Some(String::from("card"));
		m.mirror.edit_card = Some(card);
		m.mirror.draft = Some(String::from("One"));
		m.refresh(&block, false);
		let (instance, cap) = mount_with_cap(&mut app, &m, &block);
		let root = instance.root();
		let node = one(&app, root, &format!(".bd-card[data-card=\"{}\"]", card.0));
		let input = one(&app, root, ".bd-edit");
		app.ui.focus(input);
		app.ui
			.handle_input(InputEvent::Preedit { text: "に".into(), cursor: None });
		m.board.move_card(card, 1, 0).unwrap();
		m.rev += 1;
		m.refresh(&block, false);
		cap.refresh(std::iter::once(&m));
		let props = props_json(m.id, &Phase::Ready, &block, false, None);
		instance.update(&mut app.ui, props).unwrap();
		let next = m.board.lanes[1].id.0;
		let cards = one(&app, root, &format!(".bd-lane[data-lane=\"{next}\"] .bd-cards"));
		assert_eq!(app.ui.parent(node), Some(cards), "the card's node moved, not a copy");
		assert_eq!(one(&app, root, ".bd-edit"), input);
		assert_eq!(app.ui.focused(), Some(input));
		assert_eq!(
			app.ui
				.node(input)
				.input()
				.preedit()
				.map(|p| p.text.as_str()),
			Some("に")
		);
	}

	#[test]
	fn board_luau_shows_a_remote_hosts_block() {
		let mut app = app();
		let block = BoardBlock::new("tasks.md".into());
		let mut m = BoardModel::ready("## Todo\n- [ ] One\n- [ ] Two\n");
		// Tagged past 2^53: a Luau number would round the low bits away.
		m.id = hosts::tagged(1, (0x12 << 32) | 3);
		m.refresh(&block, false);
		let (instance, _) = mount_with_cap(&mut app, &m, &block);
		let cards = app.ui.query_all_in(instance.root(), ".bd-card").unwrap();
		assert_eq!(cards.len(), 2);
	}

	#[test]
	fn board_luau_remount_shows_the_models_draft_and_selection() {
		let mut app = app();
		let block = BoardBlock::new("tasks.md".into());
		let mut m = BoardModel::ready("## Todo\n- [ ] One\n- [ ] Two\n");
		let two = m.board.lanes[0].cards[1].id;
		let lane = m.board.lanes[0].id;
		m.mirror.cursor = Some(two);
		m.mirror.editing = Some(String::from("new"));
		m.mirror.edit_lane = Some(lane);
		m.mirror.edit_at = Some(2);
		m.mirror.draft = Some(String::from("Three, half typ"));
		m.refresh(&block, false);
		let (first, _) = mount_with_cap(&mut app, &m, &block);
		first.unmount(&mut app.ui).unwrap();
		let (again, _) = mount_with_cap(&mut app, &m, &block);
		let root = again.root();
		let input = one(&app, root, ".bd-card.draft .bd-edit");
		assert_eq!(app.ui.input_value(input), "Three, half typ");
		let cur = one(&app, root, ".bd-card.cur");
		let shown = app
			.ui
			.attr(cur, "data-card")
			.and_then(|v| v.text())
			.map(|t| t.into_owned());
		assert_eq!(shown, Some(two.0.to_string()));
	}
}
