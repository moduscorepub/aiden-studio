//! Compare: the disk version of a file beside the unsaved buffer, hunk by
//! hunk, opened from the conflict bar (and "Compare" when a save would
//! overwrite an unseen disk change).
//!
//! DOM: `<div class="ed-compare" role="region">` over the block's body: a
//! head (`Disk` · `Yours`, the change count, *Use disk version* and
//! *Done*), then one `.ed-cmp-hunk` per difference with two mono columns
//! (disk lines in `--bad` tint, buffer lines in `--ok` tint, context
//! plain) and the hunk's own *Take disk* / *Keep mine*. Taking a hunk is
//! one undoable edit of the buffer (the host forwards it like typing);
//! keeping one hides it. The diff runs on the work pool over rope
//! snapshots and re-runs whenever the buffer changes, so the list always
//! shows what is left to decide.
//!
//! While a finger drives it ([`CompareView::set_touch`], a phone's child
//! page) the hunks stack full width: a lead line, then per difference a
//! `.ed-cmp-card` (`Line 120 · your edit` · `2 of 2`, the `On disk` lines
//! above `Yours`, then Take disk · Keep mine); a decided difference folds
//! into one `.ed-cmp-done` line (`✓ Line 26 · took the disk's · Undo`), and
//! `.ed-cmp-foot` at the foot holds Keep all mine · **Use disk version**.

use std::ops::Range;

use aiden_code::{
	Document, Feel,
	work::{self, Budget, Handle, Task},
};
use aiden_icons::Icon;
use aiden_kit::motion::{Keyframe, OUT, fling::SpringParams, flip_spring, timing};
use aiden_textbuf::{ChangeSet, EditKind, Rope};
use aiden_thread::Wake;
use aiden_ui::{
	Document as UiDocument, EventKind, NodeId, Tag, anim::Fill, css::Property, gfx::Rect, ui,
};

use crate::{EditorAction, FileAction, FileHandle, host::with_state};

/// Context lines shown around each difference.
const CONTEXT: usize = 2;
/// Lines a hunk side shows before it folds the rest into a count.
const SIDE_MAX: usize = 400;
/// Edit distance past which the diff gives up and shows one hunk.
const MAX_EDIT: usize = 50_000;
/// Lines a decided difference shows under its line.
const DONE_LINES: usize = 3;
/// Rows after a folding card that slide up with it.
const FOLD_NODES: usize = 40;

/// A card folded into `node` under `parent`, `delta` px shorter: `node`
/// fades in and the rows after it slide up into place on the smooth spring
/// (.5, 0).
pub(crate) fn fold_motion(ui: &mut UiDocument, parent: NodeId, node: NodeId, delta: f32) {
	let fade = vec![
		Keyframe::new().set(Property::Opacity, 0.0_f32),
		Keyframe::new().set(Property::Opacity, 1.0_f32),
	];
	ui.animate(node, fade, timing(250.0, OUT, Fill::Backwards));
	if delta.abs() < 0.5 {
		return;
	}
	let spring = SpringParams::from_duration(0.5, 0.0);
	let after: Vec<NodeId> = ui
		.children(parent)
		.iter()
		.copied()
		.skip_while(|&n| n != node)
		.skip(1)
		.take(FOLD_NODES)
		.collect();
	for n in after {
		let to = Rect::new(0.0, 0.0, 1.0, 1.0);
		let from = Rect::new(0.0, delta, 1.0, 1.0);
		flip_spring(ui, n, from, to, (spring.k, spring.c), Fill::Backwards);
	}
}

/// The diff of `disk` against `mine` on the work pool.
pub(crate) fn diff(disk: Rope, mine: Rope, waker: &Wake) -> Handle<Vec<Hunk>> {
	work::spawn(Diff { disk, mine }, waker.clone())
}

/// A difference decided on a phone ([`CompareView::set_touch`]): folded
/// into one line with Undo.
#[derive(Clone, Debug)]
struct Decided {
	/// Its disk lines (the disk never changes: its key).
	disk:   Range<usize>,
	/// Where it starts in the buffer now.
	line:   usize,
	/// The disk's lines were taken (else yours were kept).
	took:   bool,
	/// The disk's text of it.
	theirs: String,
	/// Your text of it.
	mine:   String,
}

/// One difference: the disk's lines against the buffer's (half-open line
/// ranges, context excluded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
	/// Lines of the disk version.
	pub disk: Range<usize>,
	/// Lines of the buffer.
	pub mine: Range<usize>,
}

/// The hunks between `disk` and `mine`, by lines (Myers, bounded: past
/// [`MAX_EDIT`] the whole text is one hunk).
pub fn hunks(disk: &Rope, mine: &Rope) -> Vec<Hunk> {
	let a: Vec<std::borrow::Cow<'_, str>> = (0..disk.len_lines()).map(|i| disk.line(i)).collect();
	let b: Vec<std::borrow::Cow<'_, str>> = (0..mine.len_lines()).map(|i| mine.line(i)).collect();
	let a: Vec<&str> = a.iter().map(AsRef::as_ref).collect();
	let b: Vec<&str> = b.iter().map(AsRef::as_ref).collect();
	let (ia, ib) = aiden_diff::intern(&a, &b);
	let Some(runs) = aiden_diff::myers_diff_bounded(&ia, &ib, MAX_EDIT) else {
		return if a == b {
			Vec::new()
		} else {
			vec![Hunk { disk: 0..a.len(), mine: 0..b.len() }]
		};
	};
	let mut out: Vec<Hunk> = Vec::new();
	let (mut i, mut j) = (0usize, 0usize);
	for run in runs {
		let n = run.count as usize;
		if run.removed || run.added {
			let (disk, mine) = if run.removed {
				(i..i + n, j..j)
			} else {
				(i..i, j..j + n)
			};
			// A removal followed by an addition is one replacement.
			match out.last_mut() {
				Some(last) if last.disk.end == disk.start && last.mine.end == mine.start => {
					last.disk.end = disk.end;
					last.mine.end = mine.end;
				},
				_ => out.push(Hunk { disk, mine }),
			}
		}
		if !run.added {
			i += n;
		}
		if !run.removed {
			j += n;
		}
	}
	out
}

/// The diff, on the work pool.
struct Diff {
	/// The disk version.
	disk: Rope,
	/// The buffer.
	mine: Rope,
}

impl Task for Diff {
	type Out = Vec<Hunk>;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		let _span = tracing::debug_span!("compare_diff").entered();
		out.push(hunks(&self.disk, &self.mine));
		true
	}
}

/// A mounted [`CompareView`] stored on its `.ed-compare` root node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CompareHandle {
	root: NodeId,
}

impl CompareHandle {
	/// Wraps an already-mounted `.ed-compare` root node.
	#[must_use]
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// `.ed-compare`.
	#[must_use]
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// Calls `f` with the UI document and compare view.
	pub fn with<R>(
		self,
		doc: &mut UiDocument,
		f: impl FnOnce(&mut UiDocument, &mut CompareView) -> R,
	) -> Option<R> {
		with_state(doc, self.root, f)
	}
}

/// The compare panel of one file block (see the module docs).
pub struct CompareView {
	/// Owning `.ed` file block root.
	file_root: NodeId,
	/// `.ed-compare`.
	root:      NodeId,
	/// The change count in the head.
	count:     NodeId,
	/// `.ed-cmp-list`.
	list:      NodeId,
	/// The disk version.
	disk:      Rope,
	/// The buffer version the hunks were computed on.
	version:   Option<u64>,
	/// The buffer text they were computed on.
	mine:      Rope,
	/// The diff running.
	diff:      Option<Handle<Vec<Hunk>>>,
	/// The hunks shown.
	hunks:     Vec<Hunk>,
	/// Hunks kept as they are (by their buffer text), hidden.
	kept:      Vec<String>,
	/// A finger drives it: hunks stack ([`Self::set_touch`]).
	touch:     bool,
	/// The touch foot (Keep all mine · Use disk version), while touch.
	foot:      Option<NodeId>,
	/// The caret's line in the buffer when it opened (`your edit`).
	caret:     Option<usize>,
	/// The differences decided in touch, by disk line.
	decided:   Vec<Decided>,
	/// A card folding: its disk line and height, for the motion once the
	/// list shows it decided.
	fold:      Option<(usize, f32)>,
	/// The touch cards shown, by their disk line.
	cards:     Vec<(usize, NodeId)>,
}

impl CompareView {
	/// Mounts the panel of `file_root` under `parent`, comparing `disk`.
	pub fn mount(
		ui: &mut UiDocument,
		parent: NodeId,
		file_root: NodeId,
		disk: Rope,
	) -> CompareHandle {
		let (mut count, mut use_btn, mut done_btn, mut list) =
			(NodeId::default(), NodeId::default(), NodeId::default(), NodeId::default());
		let root = ui!(retain ui, parent =>
			<div class="ed-compare" role="region" aria-label={aiden_i18n::tr!("data_compare.region")}>
				<div class="ed-cmp-head">
					<span class="ed-cmp-side-t disk">{aiden_i18n::tr!("data_compare.disk")}</span>
					<span class="ed-cmp-side-t mine">{aiden_i18n::tr!("data_compare.yours")}</span>
					<span ref={&mut count} class="ed-cmp-count"/>
					<span class="ed-sp"/>
					<button ref={&mut use_btn} class="btn sm quiet" title={aiden_i18n::tr!("data_compare.use_disk_hint")}>{aiden_i18n::tr!("data_compare.use_disk")}</button>
					<button ref={&mut done_btn} class="btn sm" title={aiden_i18n::tr!("data_compare.done_hint")}>{aiden_i18n::tr!("data_compare.done")}</button>
				</div>
				<div ref={&mut list} class="ed-cmp-list"/>
			</div>
		);
		ui.on_event(use_btn, EventKind::Click, move |ui, _| use_disk(ui, file_root));
		ui.on_event(done_btn, EventKind::Click, move |ui, _| done(ui, file_root));
		let view = Self {
			file_root,
			root,
			count,
			list,
			disk,
			version: None,
			mine: Rope::new(),
			diff: None,
			hunks: Vec::new(),
			kept: Vec::new(),
			touch: false,
			foot: None,
			caret: None,
			decided: Vec::new(),
			fold: None,
			cards: Vec::new(),
		};
		ui.set_state(root, view);
		CompareHandle { root }
	}

	/// Whether a finger drives it: the hunks stack full width with their
	/// choices under them, decided ones fold to a line with Undo, and the
	/// foot holds Keep all mine · Use disk version.
	pub fn set_touch(&mut self, ui: &mut UiDocument, on: bool) {
		if self.touch == on {
			return;
		}
		self.touch = on;
		ui.toggle_class(self.root, "touch", on);
		if let Some(foot) = self.foot.take() {
			ui.remove(foot);
		}
		if on {
			let file_root = self.file_root;
			let (mut keep, mut use_btn) = (NodeId::default(), NodeId::default());
			let foot = ui.create(Tag::Div);
			ui.append(self.root, foot);
			ui!(patch ui, foot =>
				<div class="ed-cmp-foot">
					<button ref={&mut keep} class="ed-cmp-all tp-press tp-btn">{aiden_i18n::tr!("data_compare.keep_all")}</button>
					<button ref={&mut use_btn} class="ed-cmp-use tp-press tp-btn">{aiden_i18n::tr!("data_compare.use_disk")}</button>
				</div>
			);
			ui.on_event(keep, EventKind::Click, move |ui, _| done(ui, file_root));
			ui.on_event(use_btn, EventKind::Click, move |ui, _| use_disk(ui, file_root));
			self.foot = Some(foot);
		}
		self.render(ui);
	}

	/// The buffer's line the caret was on (a hunk there reads `your edit`).
	pub const fn set_caret(&mut self, line: Option<usize>) {
		self.caret = line;
	}

	/// What the page's subtitle says: `disk ≠ yours · 2 differences`.
	pub fn summary(&self) -> String {
		let open = (0..self.hunks.len())
			.filter(|&i| !self.kept.contains(&self.mine_text(i)))
			.count();
		aiden_i18n::tr!(
			"data_compare.summary",
			count = open + if self.touch { self.decided.len() } else { 0 },
		)
	}

	/// `.ed-compare`.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Follows the buffer: re-diffs when it changed since the hunks shown.
	pub fn show(&mut self, doc: &Document, waker: &Wake) {
		if self.version == Some(doc.version) {
			return;
		}
		self.version = Some(doc.version);
		self.mine = doc.text.snapshot();
		self.diff = Some(work::spawn(
			Diff { disk: self.disk.snapshot(), mine: self.mine.snapshot() },
			waker.clone(),
		));
	}

	/// Whether the hunks shown are the diff of the buffer's text as last
	/// shown (no diff running on a worker).
	pub const fn settled(&self) -> bool {
		self.diff.is_none()
	}

	/// Pulls a finished diff into the list; whether frames are needed.
	pub fn tick(&mut self, ui: &mut UiDocument) -> bool {
		let Some(diff) = &self.diff else {
			return false;
		};
		let mut got = None;
		let done = diff.drain(|h| got = Some(h));
		if let Some(hunks) = got {
			self.hunks = hunks;
			self.render(ui);
		}
		if done {
			self.diff = None;
		}
		!done
	}

	/// The buffer text of hunk `i` (what "Keep mine" remembers).
	fn mine_text(&self, i: usize) -> String {
		self.hunks.get(i).map_or_default(|h| {
			let range = byte_range(&self.mine, h.mine.clone());
			self.mine.text(range).into_owned()
		})
	}

	/// Patches the list by disk range, keeping each presentation's slots
	/// distinct.
	fn render(&mut self, ui: &mut UiDocument) {
		#[derive(Clone, Copy)]
		enum Item {
			Lead,
			Open(usize),
			Done(usize),
		}
		let mut items: Vec<_> = self
			.hunks
			.iter()
			.enumerate()
			.filter(|(i, _)| self.kept.is_empty() || !self.kept.contains(&self.mine_text(*i)))
			.map(|(i, h)| (h.disk.clone(), Item::Open(i)))
			.collect();
		if self.touch {
			items.extend(
				self
					.decided
					.iter()
					.enumerate()
					.map(|(d, x)| (x.disk.clone(), Item::Done(d))),
			);
			items.sort_by_key(|(disk, _)| disk.start);
			ui.set_text(self.count, &aiden_i18n::tr!("data_compare.summary", count = items.len()));
		} else {
			ui.set_text(
				self.count,
				&aiden_i18n::tr!("data_compare.differences", count = items.len()),
			);
		}
		let total = items.len();
		let list = self.list;
		let rows = self
			.touch
			.then_some((list, (0, 0..0), (0, Item::Lead)))
			.into_iter()
			.chain(items.into_iter().enumerate().map(|(n, (disk, item))| {
				let kind = match item {
					Item::Lead => 0,
					Item::Open(_) if self.touch => 1,
					Item::Open(_) => 2,
					Item::Done(_) => 3,
				};
				(list, (kind, disk), (n + 1, item))
			}));
		let out = std::cell::RefCell::new((std::mem::take(&mut self.cards), None));
		out.borrow_mut().0.clear();
		let patch = |ui: &mut UiDocument, node, &(n, item): &(usize, Item)| match item {
			Item::Lead => {
				ui!(patch ui, node =>
					<div class="ed-cmp-lead">{aiden_i18n::tr!("data_compare.lead")}</div>
				);
			},
			Item::Open(i) if self.touch => {
				self.card(ui, node, i, n, total);
				out.borrow_mut().0.push((self.hunks[i].disk.start, node));
			},
			Item::Open(i) => self.patch_hunk(ui, node, i),
			Item::Done(d) => {
				let file_root = self.file_root;
				let root = self.root;
				let x = &self.decided[d];
				let title = if x.took {
					aiden_i18n::tr!("data_compare.took", line = x.line + 1)
				} else {
					aiden_i18n::tr!("data_compare.kept", line = x.line + 1)
				};
				let text = if x.took { &x.theirs } else { &x.mine };
				let lines = xutf::lines_str(text, xutf::LineEnds::Lf)
					.take(DONE_LINES)
					.enumerate();
				ui!(patch ui, node =>
					<div class="ed-cmp-done">
						<div class="ed-cmp-dh">
							<i:check/>
							<span class="ed-cmp-where">{title}</span>
							<button class="ed-cmp-undo tp-press" on:click={move |ui, _| undo(ui, file_root, root, d)}>
								{aiden_i18n::tr!("data_compare.undo")}
							</button>
						</div>
						<div class="ed-cmp-side">
							for (k, line) in lines, key = k {
								<div class="ed-cmp-row">
									<span class="ed-cmp-ln">{(x.line + k + 1).to_string()}</span>
									<span class="ed-cmp-tx">{line.text()}</span>
								</div>
							}
						</div>
					</div>
				);
				if self.fold.is_some_and(|(at, _)| at == x.disk.start) {
					out.borrow_mut().1 = Some(node);
				}
			},
		};
		ui.reconcile_children(
			list,
			rows,
			|ui, _, _, item| {
				let node = ui.create(Tag::Div);
				patch(ui, node, item);
				node
			},
			|ui, node, _, item| patch(ui, node, item),
		);
		let (cards, folded) = out.into_inner();
		self.cards = cards;
		if let (Some(node), Some((_, was))) = (folded, self.fold.take()) {
			ui.after_layout(node, move |ui| {
				let now = ui.rect_now(node).raw().h;
				fold_motion(ui, list, node, was - now);
			});
		}
	}

	fn patch_hunk(&self, ui: &mut UiDocument, node: NodeId, i: usize) {
		let file_root = self.file_root;
		let root = self.root;
		let h = &self.hunks[i];
		let first = h.mine.start + 1;
		let title = if h.mine.is_empty() {
			aiden_i18n::tr!("data_compare.removed", line = h.mine.start)
		} else if h.mine.len() == 1 {
			aiden_i18n::tr!("data_compare.line", line = first)
		} else {
			aiden_i18n::tr!("data_compare.lines", first = first, last = h.mine.end)
		};
		let (mut left, mut right) = (NodeId::default(), NodeId::default());
		ui!(patch ui, node =>
			<div class="ed-cmp-hunk">
				<div class="ed-cmp-hh">
					<span class="ed-cmp-where">{title}</span>
					<span class="ed-sp"/>
					<button class="btn sm quiet" on:click={move |ui, _| take_disk(ui, file_root, root, i)}>
						{aiden_i18n::tr!("data_compare.take_disk")}
					</button>
					<button class="btn sm quiet" on:click={move |ui, _| keep_mine(ui, file_root, root, i)}>
						{aiden_i18n::tr!("data_compare.keep_mine")}
					</button>
				</div>
				<div class="ed-cmp-cols">
					<div ref={&mut left} class="ed-cmp-side disk" aria-label={aiden_i18n::tr!("data_compare.disk")}/>
					<div ref={&mut right} class="ed-cmp-side mine" aria-label={aiden_i18n::tr!("data_compare.yours")}/>
				</div>
			</div>
		);
		patch_side(ui, left, &self.disk, &h.disk, true, CONTEXT);
		patch_side(ui, right, &self.mine, &h.mine, false, CONTEXT);
	}

	/// Open hunk `i`'s card, the `n`th of `total`.
	fn card(&self, ui: &mut UiDocument, card: NodeId, i: usize, n: usize, total: usize) {
		let file_root = self.file_root;
		let root = self.root;
		let h = &self.hunks[i];
		let yours = self
			.caret
			.is_some_and(|c| h.mine.contains(&c) || h.mine.start == c || h.mine.end == c);
		let title = match (h.mine.len(), yours) {
			(0, true) => aiden_i18n::tr!("data_compare.after_yours", line = h.mine.start),
			(0, false) => aiden_i18n::tr!("data_compare.after_disk", line = h.mine.start),
			(1, true) => aiden_i18n::tr!("data_compare.line_yours", line = h.mine.start + 1),
			(1, false) => aiden_i18n::tr!("data_compare.line_disk", line = h.mine.start + 1),
			(_, true) => aiden_i18n::tr!(
				"data_compare.lines_yours",
				first = h.mine.start + 1,
				last = h.mine.end,
			),
			(_, false) => aiden_i18n::tr!(
				"data_compare.lines_disk",
				first = h.mine.start + 1,
				last = h.mine.end,
			),
		};
		let (mut disk, mut mine) = (NodeId::default(), NodeId::default());
		ui!(patch ui, card =>
			<div class="ed-cmp-card">
				<div class="ed-cmp-ch">
					<span class="ed-cmp-where">{title}</span>
					<span class="ed-cmp-of">{aiden_i18n::tr!("data_compare.position", n = n, total = total)}</span>
				</div>
				<div class="ed-cmp-sl disk">{aiden_i18n::tr!("data_compare.on_disk")}</div>
				<div ref={&mut disk} class="ed-cmp-side disk"/>
				<div class="ed-cmp-sl mine">{aiden_i18n::tr!("data_compare.yours")}</div>
				<div ref={&mut mine} class="ed-cmp-side mine"/>
				<div class="ed-cmp-acts">
					<button class="ed-cmp-take tp-press tp-btn" on:click={move |ui, _| take_disk(ui, file_root, root, i)}>
						{aiden_i18n::tr!("data_compare.take_disk")}
					</button>
					<button class="ed-cmp-keep tp-press tp-btn" on:click={move |ui, _| keep_mine(ui, file_root, root, i)}>
						{aiden_i18n::tr!("data_compare.keep_mine")}
					</button>
				</div>
			</div>
		);
		patch_side(ui, disk, &self.disk, &h.disk, true, 0);
		patch_side(ui, mine, &self.mine, &h.mine, false, 0);
	}

	/// The open hunks left (touch: what the next decision leaves).
	fn open(&self) -> usize {
		(0..self.hunks.len())
			.filter(|&i| !self.kept.contains(&self.mine_text(i)))
			.count()
	}

	/// Card `i`'s height, by its disk line (the fold's start).
	fn card_height(&self, ui: &UiDocument, i: usize) -> Option<f32> {
		let key = self.hunks.get(i)?.disk.start;
		let &(_, card) = self.cards.iter().find(|(at, _)| *at == key)?;
		ui.contains(card).then(|| ui.rect_now(card).raw().h)
	}

	/// Moves decided differences after buffer line `line` by `by` lines.
	fn shift(&mut self, line: usize, by: isize) {
		for x in &mut self.decided {
			if x.line > line {
				x.line = x.line.saturating_add_signed(by);
			}
		}
	}
}

/// Patches one side, with unchanged context only in split mode.
fn patch_side(
	ui: &mut UiDocument,
	parent: NodeId,
	text: &Rope,
	lines: &Range<usize>,
	disk: bool,
	context: usize,
) {
	let before = lines.start.saturating_sub(context)..lines.start;
	let after = lines.end..lines.end.saturating_add(context).min(text.len_lines());
	let visible = before.chain(lines.clone().take(SIDE_MAX)).chain(after);
	ui!(patch ui, parent =>
		<div>
			for line in visible, key = line {
				<div class="ed-cmp-row" class:del={disk && lines.contains(&line)} class:add={!disk && lines.contains(&line)}>
					<span class="ed-cmp-ln">{(line + 1).to_string()}</span>
					<span class="ed-cmp-tx">{text.line(line)}</span>
				</div>
			}
			if lines.len() > SIDE_MAX {
				<div class="ed-cmp-more">{aiden_i18n::tr!("data_compare.more", count = lines.len() - SIDE_MAX)}</div>
			}
			if lines.is_empty() {
				<div class="ed-cmp-none">{aiden_i18n::tr!("data_compare.empty")}</div>
			}
		</div>
	);
}

/// The bytes of `lines` in `text`, their line breaks included.
fn byte_range(text: &Rope, lines: Range<usize>) -> Range<usize> {
	let at = |line: usize| {
		if line >= text.len_lines() {
			text.len()
		} else {
			text.line_to_byte(line)
		}
	};
	at(lines.start)..at(lines.end)
}

/// Replaces hunk `i`'s buffer lines with the disk's (one undoable edit).
fn take_disk(ui: &mut UiDocument, file_root: NodeId, root: NodeId, i: usize) {
	let Some(version) = FileHandle::from_root(file_root)
		.with(ui, |_, _, doc| doc.map(|d| d.version))
		.flatten()
	else {
		return;
	};
	let edit = with_state::<CompareView, _>(ui, root, |ui, view| {
		let h = view.hunks.get(i).cloned()?;
		// The hunks were computed on this text: a newer buffer re-diffs first.
		if Some(version) != view.version {
			return None;
		}
		let theirs = view
			.disk
			.text(byte_range(&view.disk, h.disk.clone()))
			.into_owned();
		let mine = byte_range(&view.mine, h.mine.clone());
		let last = view.open() == 1;
		if view.touch {
			let height = view.card_height(ui, i);
			view.fold = height.map(|px| (h.disk.start, px));
			view.shift(h.mine.start, h.disk.len().cast_signed() - h.mine.len().cast_signed());
			view.decided.push(Decided {
				disk:   h.disk.clone(),
				line:   h.mine.start,
				took:   true,
				theirs: theirs.clone(),
				mine:   view.mine.text(mine.clone()).into_owned(),
			});
		}
		let touch = view.touch;
		let changes = ChangeSet::replace(view.mine.len(), mine, theirs.as_str());
		Some((changes, touch, last))
	})
	.flatten();
	let Some((changes, touch, last)) = edit else {
		return;
	};
	crate::host::apply_edit(ui, file_root, changes, EditKind::Other);
	if touch {
		ui.emit(file_root, EditorAction::Feel(if last { Feel::Success } else { Feel::Light }));
	}
}

/// Undoes decided difference `d` (touch): a taken one gets your lines
/// back (one undoable edit), a kept one shows again.
fn undo(ui: &mut UiDocument, file_root: NodeId, root: NodeId, d: usize) {
	let Some(text) = FileHandle::from_root(file_root)
		.with(ui, |_, _, doc| doc.map(|d| d.text.snapshot()))
		.flatten()
	else {
		return;
	};
	enum Outcome {
		Kept,
		Changed,
		Edit(ChangeSet),
	}
	let Some(outcome) = with_state::<CompareView, _>(ui, root, |ui, view| {
		if d >= view.decided.len() {
			return None;
		}
		let x = view.decided.remove(d);
		if !x.took {
			if let Some(at) = view.kept.iter().position(|k| *k == x.mine) {
				view.kept.remove(at);
			}
			view.render(ui);
			return Some(Outcome::Kept);
		}
		let lines = xutf::lines_str(&x.theirs, xutf::LineEnds::Lf).count();
		let range = byte_range(&text, x.line..x.line + lines);
		// Changed since: nothing to give back, the line just goes.
		if text.text(range.clone()) != x.theirs {
			view.render(ui);
			return Some(Outcome::Changed);
		}
		view.shift(
			x.line,
			xutf::lines_str(&x.mine, xutf::LineEnds::Lf)
				.count()
				.cast_signed()
				- lines.cast_signed(),
		);
		let changes = ChangeSet::replace(text.len(), range, x.mine.as_str());
		Some(Outcome::Edit(changes))
	})
	.flatten() else {
		return;
	};
	match outcome {
		Outcome::Kept => {
			ui.emit(file_root, EditorAction::Feel(Feel::Light));
		},
		Outcome::Changed => {},
		Outcome::Edit(changes) => {
			crate::host::apply_edit(ui, file_root, changes, EditKind::Other);
			ui.emit(file_root, EditorAction::Feel(Feel::Light));
		},
	}
}

/// Hides hunk `i`, keeping the buffer's lines.
fn keep_mine(ui: &mut UiDocument, file_root: NodeId, root: NodeId, i: usize) {
	let res = with_state::<CompareView, _>(ui, root, |ui, view| {
		let text = view.mine_text(i);
		let last = view.open() == 1;
		if view.touch
			&& let Some(h) = view.hunks.get(i).cloned()
		{
			let height = view.card_height(ui, i);
			view.fold = height.map(|px| (h.disk.start, px));
			view.decided.push(Decided {
				disk:   h.disk.clone(),
				line:   h.mine.start,
				took:   false,
				theirs: view.disk.text(byte_range(&view.disk, h.disk)).into_owned(),
				mine:   text.clone(),
			});
		}
		let touch = view.touch;
		view.kept.push(text);
		view.render(ui);
		(touch, last)
	});
	if let Some((true, last)) = res {
		ui.emit(file_root, EditorAction::Feel(if last { Feel::Success } else { Feel::Light }));
	}
}

/// Replaces the whole buffer with the disk version and closes the panel.
fn use_disk(ui: &mut UiDocument, file_root: NodeId) {
	FileHandle::from_root(file_root).with_view(ui, |ui, view| view.close_compare(ui));
	ui.emit(file_root, EditorAction::File(FileAction::UseDisk));
}

/// Closes the panel: the disk version is seen, so the next save
/// overwrites it without asking.
fn done(ui: &mut UiDocument, file_root: NodeId) {
	FileHandle::from_root(file_root).with_view(ui, |ui, view| view.close_compare(ui));
	ui.emit(file_root, EditorAction::File(FileAction::KeepMine));
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rope(s: &str) -> Rope {
		Rope::from(s)
	}

	#[test]
	fn hunks_pair_removals_with_additions_and_skip_equal_lines() {
		let disk = rope("a\nb\nc\nd\ne\n");
		let mine = rope("a\nB\nc\nd\ne\nf\n");
		assert_eq!(hunks(&disk, &mine), vec![Hunk { disk: 1..2, mine: 1..2 }, Hunk {
			disk: 5..5,
			mine: 5..6,
		},]);
		assert!(hunks(&disk, &disk.snapshot()).is_empty());
	}

	#[test]
	fn taking_every_hunk_yields_the_disk_text() {
		let disk = rope("one\ntwo\nthree\nfour\n");
		let mut mine = rope("zero\none\n2\nthree\n");
		// Apply from the last hunk back, so earlier line numbers hold.
		for h in hunks(&disk, &mine).into_iter().rev() {
			let theirs = disk.text(byte_range(&disk, h.disk)).into_owned();
			let range = byte_range(&mine, h.mine);
			mine.replace(range, &theirs);
		}
		assert_eq!(mine.text(0..mine.len()), disk.text(0..disk.len()));
	}
}
