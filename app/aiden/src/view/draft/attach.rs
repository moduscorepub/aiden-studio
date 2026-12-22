//! The draft editor's attachments: the composer's chips
//! ([`aiden_surface::Attachment`]) as pills in its text, a peek at one
//! under the pointer, a strip of cards in its foot, and pictures or files
//! pasted or dropped on it, attached by the program.
//!
//! **Pills.** Each attachment's label (`📷 #1`) is an atom of the text
//! ([`FileView::set_atoms`](aiden_editor::FileView::set_atoms)): drawn as
//! a token, deleted whole, the caret never inside. The labels are set when
//! the editor opens and again whenever the composer's chips change.
//!
//! **Peek.** The pointer resting [`PEEK_MS`] on a pill shows a popover at
//! it (`.tn-draft-peek`): the picture, or pasted text's first lines. It
//! goes when the pointer leaves the pill, on an edit and with the editor.
//!
//! **Strip.** The foot holds a card per attachment (`.tn-draft-att`), as the
//! composer's chips row does: its picture or first lines, its label and
//! caption. A card whose label is gone from the text is dimmed (`.gone`):
//! the attachment is dropped once the draft goes back. A click puts the
//! label back at the caret, or selects it (scrolled to) while it is there.
//!
//! **Pasted text.** Pasted text the program sends whole (`expansion`) is
//! no pill: the editor takes it in place of its label ([`Attach::unfold`]),
//! in the draft it opens with and in a paste the program takes, as omp's own
//! ⌃G hands the draft to `$EDITOR`. It is text then, no attachment, and its
//! card hides.
//!
//! **Paste and drop.** A picture pasted into the editor, or files or
//! pictures dropped on it, go to the program as a paste into its pane
//! does ([`super::super::window`]): omp attaches them and inserts their
//! labels in its composer. The composer's text at that moment is kept; once
//! the program's frames change it, what was inserted there lands at the
//! editor's caret, pasted text unfolded. Nothing within [`WATCH_MS`]: a
//! toast says the program didn't take it.
//!
//! Pictures decode off the window's thread (once per blob while the editor
//! is open; [`poll`] takes them in).

use std::cmp::Reverse;

use aiden_code::{Atom, AtomHover, AtomKind, Mode};
use aiden_editor::{FileHandle, Position};
use aiden_filetype::clipboard::sniff_picture;
use aiden_hash::{HashMap, HashSet};
use aiden_i18n::tr;
use aiden_kit::ToastLevel;
use aiden_textbuf::{ChangeSet, EditKind, Selection, Selections, Transaction};
use aiden_ui::{
	Document, Event, EventKind, ImageKey, NodeId, PaintCx, Painted, RetainedComponent, Tag, TimerId,
	gfx::{self, ImageData, ImageFormat},
	top_layer::{InputTrap, LayerTier},
	ui,
};
use aiden_surface::{Attachment, AttachmentKind, Wave};

use super::super::{Aiden, services::Capability};

/// How long the pointer rests on a pill before its peek shows (ms).
const PEEK_MS: f64 = 350.0;
/// How long a paste or drop waits for the program's composer to change
/// (ms).
const WATCH_MS: f64 = 3000.0;
/// The longest side a decoded picture keeps (px).
const THUMB_SIDE: u32 = 512;
/// The largest box a peek's picture fills (px).
const PEEK_BOX: (f32, f32) = (280.0, 200.0);
/// The pictures a peek or card decodes at most.
const LIMITS: aiden_image::Limits =
	aiden_image::Limits { side: 16_384, pixels: 64 * 1024 * 1024 };

/// The open editor's attachments.
pub(super) struct Attach {
	/// The composer's attachments, as it last showed them.
	list:                Vec<Attachment>,
	/// The live surface's frame they were read at.
	seq:                 Option<u64>,
	/// The strip (`.tn-draft-strip`).
	strip:               NodeId,
	/// Labels [`Attach::unfold`] replaced with their pasted text: their
	/// cards hide while the label is gone.
	pub(super) expanded: HashSet<String>,
	/// Decoded pictures by blob id.
	thumbs:              HashMap<String, Thumb>,
	/// Dropping the draft disconnects in-flight results, even if a new draft
	/// happens to use the same blob id.
	decoder:             Option<(flume::Sender<Decoded>, flume::Receiver<Decoded>)>,
	/// The peek.
	peek:                Peek,
	/// A paste or drop the program has yet to take.
	watch:               Option<Watch>,
}

/// Visual content shown inside a strip card or peek tooltip.
#[derive(Clone, PartialEq)]
enum CardVisual {
	Wave(Vec<u8>),
	Pic(Pic),
	Lines(String),
	None,
}

/// Domain inputs for one strip card (`DraftCard`).
#[derive(Clone, PartialEq)]
struct CardProps {
	label:   String,
	caption: Option<String>,
	visual:  CardVisual,
	gone:    bool,
	off:     bool,
}

impl CardVisual {
	fn paint(&self, doc: &mut Document, node: NodeId) {
		match self {
			Self::Wave(peaks) => doc.set_painted(node, Wave::from_u8_peaks(peaks)),
			Self::Pic(pic) => doc.set_painted(node, *pic),
			Self::Lines(_) | Self::None => doc.clear_painted(node),
		}
	}
}

/// Actions emitted by strip cards and scoped timers on the strip node.
#[derive(Clone)]
enum AttachAction {
	Pick(String),
	ShowPeek { label: String, rect: gfx::Rect },
	Expired,
}

/// Retained strip card for one attachment chip.
struct DraftCard;

impl RetainedComponent for DraftCard {
	type Action = AttachAction;
	type Props<'a> = CardProps;
	type State = CardProps;

	fn mount(doc: &mut Document, parent: NodeId, props: CardProps) -> (NodeId, CardProps) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		(root, props)
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut CardProps, props: CardProps) {
		*state = props;
	}

	fn render(doc: &mut Document, root: NodeId, props: &mut CardProps) {
		let title = if props.gone {
			tr!("blocks.draft.label_is_not_in_the_text_it_is_dropped", label = &props.label)
		} else {
			tr!("blocks.draft.select_label_in_the_text", label = &props.label)
		};
		let pic_class = match &props.visual {
			CardVisual::Wave(_) => "tn-draft-att-pic wave",
			CardVisual::Pic(_) => "tn-draft-att-pic has-pic",
			CardVisual::Lines(_) => "tn-draft-att-pic lines",
			CardVisual::None => "tn-draft-att-pic none",
		};
		let pic_text = match &props.visual {
			CardVisual::Lines(lines) => Some(lines.as_str()),
			_ => None,
		};
		let mut pic_node = NodeId::default();
		ui!(patch doc, root =>
			<div class="tn-draft-att" class:off={props.off} class:gone={props.gone} role="listitem">
				<button class="tn-draft-att-main" title={title}
					on:click={AttachAction::Pick(props.label.clone())}>
					<span ref={&mut pic_node} class={pic_class} aria-hidden="true">{pic_text}</span>
					<span class="tn-draft-att-text">
						<span class="tn-draft-att-label">{props.label.as_str()}</span>
						if let Some(caption) = &props.caption {
							<span class="tn-draft-att-cap">{caption.as_str()}</span>
						}
					</span>
				</button>
			</div>
		);
		props.visual.paint(doc, pic_node);
	}
}

/// Domain inputs for the pill peek tooltip (`PeekCard`).
#[derive(Clone, PartialEq)]
struct PeekProps {
	label:   String,
	caption: Option<String>,
	visual:  CardVisual,
	left:    f32,
	above:   bool,
	inset:   f32,
}

fn peek_px(value: f32) -> f32 {
	(value * 10.0).round_ties_even() / 10.0
}

/// Retained peek popover for a hovered attachment pill.
struct PeekCard;

impl RetainedComponent for PeekCard {
	type Action = std::convert::Infallible;
	type Props<'a> = PeekProps;
	type State = PeekProps;

	const SHEET: Option<(&'static str, &'static aiden_ui::Sheet)> =
		Some(("tn-draft-peek", &super::DRAFT));

	fn mount(doc: &mut Document, parent: NodeId, props: PeekProps) -> (NodeId, PeekProps) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		(root, props)
	}

	fn patch(_doc: &mut Document, _root: NodeId, state: &mut PeekProps, props: PeekProps) {
		*state = props;
	}

	fn render(doc: &mut Document, root: NodeId, props: &mut PeekProps) {
		let pic_class = match &props.visual {
			CardVisual::Wave(_) => "tn-draft-peek-pic wave",
			CardVisual::Pic(_) => "tn-draft-peek-pic has-pic",
			CardVisual::Lines(_) => "tn-draft-peek-pic lines",
			CardVisual::None => "tn-draft-peek-pic none",
		};
		let pic_text = match &props.visual {
			CardVisual::Lines(lines) => Some(lines.as_str()),
			_ => None,
		};
		let (width, height) = match &props.visual {
			CardVisual::Pic(pic) if pic.w > 0.0 && pic.h > 0.0 => {
				let s = (PEEK_BOX.0 / pic.w).min(PEEK_BOX.1 / pic.h).min(1.0);
				(Some(peek_px(pic.w * s)), Some(peek_px(pic.h * s)))
			},
			_ => (None, None),
		};
		let mut pic_node = NodeId::default();
		ui!(patch doc, root =>
			<div class="tn-draft-peek" role="tooltip" style:left={props.left}
				style:top={(!props.above).then_some(props.inset)}
				style:bottom={props.above.then_some(props.inset)}>
				<span ref={&mut pic_node} class={pic_class} style:width={width} style:height={height} role="img"
					aria-label={props.label.as_str()}>{pic_text}</span>
				if let Some(caption) = &props.caption {
					<span class="tn-draft-peek-cap">{caption.as_str()}</span>
				}
			</div>
		);
		props.visual.paint(doc, pic_node);
	}
}

/// A blob's picture.
enum Thumb {
	/// Decoding in flight.
	Loading,
	/// Uploaded, owned by `strip`.
	Ready(Pic),
	/// No such blob, or no picture.
	Missing,
}

/// The pill peek.
#[derive(Default)]
struct Peek {
	/// The pill's label, while the pointer rests on it.
	label: Option<String>,
	/// The rest before it shows.
	timer: Option<TimerId>,
	/// Its popover.
	node:  Option<NodeId>,
}

/// A paste or drop handed to the program.
struct Watch {
	/// The composer's text when it was.
	before: String,
	/// Its time limit.
	timer:  TimerId,
}

/// A decoded picture coming from a worker: the blob id, its pixels.
type Decoded = (String, Option<aiden_image::PremulBitmap>);

/// An uploaded picture painted contained in its element, centered.
#[derive(Clone, Copy, PartialEq)]
struct Pic {
	/// The image.
	key: ImageKey,
	/// Its width (px).
	w:   f32,
	/// Its height (px).
	h:   f32,
}

impl Painted for Pic {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let Some(image) = cx.image(self.key) else {
			return;
		};
		let r = cx.content.raw();
		if self.w <= 0.0 || self.h <= 0.0 || r.w <= 0.0 || r.h <= 0.0 {
			return;
		}
		let s = (r.w / self.w).min(r.h / self.h);
		let (w, h) = (self.w * s, self.h * s);
		let rect = gfx::Rect { x: r.x + (r.w - w) / 2.0, y: r.y + (r.h - h) / 2.0, w, h };
		cx.scene
			.image(rect, gfx::Radii::all(3.0), image, 1.0, gfx::Sampling::Linear);
	}
}

impl Attach {
	/// The attachments `list` before [`start`] shows them.
	pub(super) fn new(strip: NodeId, list: Vec<Attachment>) -> Self {
		Self {
			list,
			seq: None,
			strip,
			expanded: HashSet::default(),
			thumbs: HashMap::default(),
			decoder: None,
			peek: Peek::default(),
			watch: None,
		}
	}

	/// The edit putting the pasted text the program sent whole in place of
	/// each of its labels in `text` (the draft the editor opens with, a
	/// paste the program took); their cards hide while the labels are gone.
	pub(super) fn unfold(&mut self, text: &str) -> ChangeSet {
		let mut hits: Vec<(usize, &str, &str)> = self
			.list
			.iter()
			.filter(|a| a.kind == AttachmentKind::Text)
			.filter_map(|a| Some((a.label.as_str(), a.expansion.as_deref()?)))
			.flat_map(|(label, whole)| {
				text
					.match_indices(label)
					.map(move |(at, _)| (at, label, whole))
			})
			.collect();
		// A label that begins a longer one (`📄 #1`, `📄 #12`) yields to it.
		hits.sort_unstable_by_key(|&(at, label, _)| (at, Reverse(label.len())));
		let mut changes = ChangeSet::builder(text.len());
		let mut end = 0;
		for (at, label, whole) in hits {
			if at < end {
				continue;
			}
			end = at + label.len();
			changes.replace(at..end, whole);
			self.expanded.insert(label.to_owned());
		}
		changes.finish()
	}
}

/// What the control protocol's `state` says of the attachments: each card's
/// label, kind, whether it is gone from the text and whether it shows, and
/// the label whose peek shows.
pub(super) fn state(att: &Attach, text: &str) -> serde_json::Value {
	let cards: Vec<serde_json::Value> = att
		.list
		.iter()
		.map(|a| {
			let gone = !text.contains(&a.label);
			let off = gone && att.expanded.contains(&a.label);
			serde_json::json!({
				"label": a.label,
				"kind": match a.kind {
					AttachmentKind::Image => "image",
					AttachmentKind::Video => "video",
					AttachmentKind::Audio => "audio",
					AttachmentKind::Text => "text",
				},
				"gone": gone,
				"shown": !off,
			})
		})
		.collect();
	let peek = att.peek.node.and(att.peek.label.as_deref());
	serde_json::json!({ "cards": cards, "peek": peek, "waiting": att.watch.is_some() })
}

/// The atom kind of an attachment of `kind`.
const fn atom_kind(kind: AttachmentKind) -> AtomKind {
	match kind {
		AttachmentKind::Image => AtomKind::Image,
		AttachmentKind::Video => AtomKind::Video,
		AttachmentKind::Audio => AtomKind::Audio,
		AttachmentKind::Text => AtomKind::Text,
	}
}

/// Shows the just opened editor's attachments: pills, strip, its drops.
pub(super) fn start(app: &mut Aiden, root: NodeId) {
	let ui = &mut app.ui;
	ui.on(root, EventKind::DragEnter, |_doc, ev| drag_over(ev));
	ui.on(root, EventKind::DragOver, |_doc, ev| drag_over(ev));
	ui.on(root, EventKind::Drop, |doc, ev| dropped(doc, ev));
	let pane_and_strip = app.draft.open.as_mut().map(|open| {
		open.att.seq = seq(app.session.pane(open.pane));
		open.att.strip
	});
	if let Some(strip) = pane_and_strip {
		ui.on_action::<AttachAction>(strip, move |doc, action| {
			let action = action.clone();
			super::super::defer(doc, move |app| {
				if app.draft.open.as_ref().is_none_or(|o| o.att.strip != strip) {
					return;
				}
				match action {
					AttachAction::Pick(label) => pick(app, &label),
					AttachAction::ShowPeek { label, rect } => show_peek(app, &label, rect),
					AttachAction::Expired => expired(app),
				}
			});
			true
		});
	}
	relist(app);
}

/// The open editor is closing: its timers stop and its peek goes.
/// Images owned by `att.strip` via `add_image_for` release with `open.root`.
pub(super) fn close(ui: &mut aiden_ui::Document, att: &mut Attach) {
	hide_peek(ui, att.strip, &mut att.peek);
	if let Some(watch) = att.watch.take() {
		ui.cancel_timer_for(att.strip, watch.timer);
	}
	att.thumbs.clear();
}

/// The live surface's last frame in pane `pane`, if it shows one.
fn seq(pane: Option<&crate::session::Pane>) -> Option<u64> {
	pane?
		.term
		.as_ref()?
		.screen()
		.surfaces()
		.live()
		.map(aiden_term::Surface::seq)
}

/// After the stage synced: once the program drew a new frame, a paste it
/// took lands at the caret and a changed set of chips is shown anew.
pub(super) fn sync(app: &mut Aiden) {
	let Some(open) = app.draft.open.as_mut() else {
		return;
	};
	let pane = open.pane;
	let now = seq(app.session.pane(pane));
	if now == open.att.seq && open.att.watch.is_none() {
		return;
	}
	open.att.seq = now;
	let Some(composer) = open.composer() else {
		return;
	};
	let node = composer.node.clone();
	let text = composer_text(app, pane, &node);
	let Some(open) = app.draft.open.as_mut() else {
		return;
	};
	let mut landed = None;
	if let Some(text) = text
		&& let super::Source::Composer(composer) = &mut open.source
		&& let Some(watch) = open.att.watch.take_if(|w| w.before != text)
	{
		app.ui.cancel_timer_for(open.att.strip, watch.timer);
		landed = Some(inserted(&watch.before, &text).to_owned());
		// The composer holds what it inserted too, wherever its caret was:
		// the close puts the draft back whatever it holds then.
		composer.was = (text, usize::MAX);
	}
	let attachments = super::draft(app, pane).map(|d| d.attachments);
	let Some(open) = app.draft.open.as_mut() else {
		return;
	};
	let relisted = attachments
		.filter(|list| *list != open.att.list)
		.map(|list| {
			open.att.list = list;
		});
	if let Some(mut text) = landed.filter(|t| !t.is_empty()) {
		tracing::debug!(bytes = text.len(), "draft editor: the program took a paste");
		open.att.unfold(&text).apply_to_string(&mut text);
		insert(app, &text, EditKind::Paste);
	}
	if relisted.is_some() {
		relist(app);
	}
}

/// Composer editor `node`'s text as pane `pane`'s program last drew it
/// (its frames, ahead of the view drawing them).
fn composer_text(app: &Aiden, pane: u64, node: &str) -> Option<String> {
	let term = app.session.pane(pane)?.term.as_ref()?;
	let surface = term.screen().surfaces().live()?;
	Some(surface.doc().get(node)?.text().to_owned())
}

/// What `now` holds that `before` did not: what lies between their common
/// start and end.
fn inserted<'a>(before: &str, now: &'a str) -> &'a str {
	let mut start = 0;
	for ((at, a), b) in before.char_indices().zip(now.chars()) {
		if a != b {
			break;
		}
		start = at + a.len_utf8();
	}
	let (was, is) = (&before[start..], &now[start..]);
	let mut end = 0;
	for (a, b) in was.chars().rev().zip(is.chars().rev()) {
		if a != b {
			break;
		}
		end += a.len_utf8();
	}
	&is[..is.len() - end]
}

/// Resolves the visual representation for attachment `a` from cached thumbs.
fn card_visual(thumbs: &HashMap<String, Thumb>, a: &Attachment) -> CardVisual {
	match (a.kind, &a.blob, &a.preview) {
		(AttachmentKind::Audio, ..) => CardVisual::Wave(a.peaks.clone()),
		(_, Some(blob), _) => match thumbs.get(blob) {
			Some(Thumb::Ready(pic)) => CardVisual::Pic(*pic),
			_ => CardVisual::None,
		},
		(_, None, Some(lines)) => CardVisual::Lines(lines.clone()),
		(_, None, None) => CardVisual::None,
	}
}

/// Patches the retained strip cards in `open.att.strip`.
fn sync_strip(ui: &mut aiden_ui::Document, open: &super::Open) {
	let att = &open.att;
	let text = (!att.list.is_empty()).then(|| open.doc.borrow().text.to_string());
	let mut shown = false;
	let cards = att.list.iter().map(|a| {
		let gone = !text.as_deref().is_some_and(|text| text.contains(&a.label));
		let off = gone && att.expanded.contains(&a.label);
		shown |= !off;
		CardProps {
			label: a.label.clone(),
			caption: a.caption.clone(),
			visual: card_visual(&att.thumbs, a),
			gone,
			off,
		}
	});
	ui!(patch ui, att.strip =>
		<div class="tn-draft-strip" role="list" aria-label={tr!("stage.draft.attachments")}>
			for card in cards, key = card.label.clone() {
				<DraftCard props={card}/>
			}
		</div>
	);
	if let Some(foot) = ui.parent(att.strip) {
		ui.toggle_class(foot, "has-strip", shown);
	}
}

/// Sets the pills and builds the strip from the attachments list.
fn relist(app: &mut Aiden) {
	let blobs: Vec<String> = {
		let Aiden { ui, draft, .. } = app;
		let Some(open) = draft.open.as_mut() else {
			return;
		};
		let atoms = open
			.att
			.list
			.iter()
			.filter(|a| !open.att.expanded.contains(&a.label))
			.map(|a| Atom { label: a.label.clone(), kind: atom_kind(a.kind) })
			.collect();
		let doc = open.doc.borrow();
		open
			.view
			.with_view(ui, |ui, v| v.set_atoms(ui, Some(&doc), atoms));
		drop(doc);
		open
			.att
			.list
			.iter()
			.filter_map(|a| a.blob.clone())
			.collect()
	};
	for blob in blobs {
		ensure_thumb(app, &blob);
	}
	marks(app);
}

/// The draft's text changed (an edit here, typed or not): the peek goes
/// and the cards follow their labels.
pub(super) fn edited(app: &mut Aiden) {
	let Aiden { ui, draft, .. } = app;
	if let Some(open) = draft.open.as_mut() {
		hide_peek(ui, open.att.strip, &mut open.att.peek);
	}
	marks(app);
}

/// Marks each card gone or not as its label is in the text, hides those
/// [`Attach::unfold`] replaced, and shows the strip while a card shows.
fn marks(app: &mut Aiden) {
	let Aiden { ui, draft, .. } = app;
	let Some(open) = draft.open.as_mut() else {
		return;
	};
	sync_strip(ui, open);
}

/// A card's click: selects its label in the text and scrolls to it, or
/// puts it back at the caret when it is gone.
fn pick(app: &mut Aiden, label: &str) {
	let place = {
		let Aiden { ui, draft, .. } = app;
		let Some(open) = draft.open.as_mut() else {
			return;
		};
		let doc = open.doc.borrow();
		let text = doc.text.to_string();
		let caret = open
			.view
			.with_view(ui, |ui, v| v.position(ui, &doc))
			.flatten()
			.map_or(0, |p| p.selection.head.min(text.len()));
		let at = text
			.get(caret..)
			.and_then(|rest| rest.find(label))
			.map(|at| caret + at)
			.or_else(|| text.find(label));
		at.map(|at| {
			let sel = Selection::new(at, at + label.len());
			select(ui, open.view, &doc, sel);
		})
	};
	if place.is_none() {
		insert(app, label, EditKind::Replace);
	}
	app.render();
}

/// Selects `sel` in the open editor, scrolled to, the keys its.
fn select(
	ui: &mut aiden_ui::Document,
	view: FileHandle,
	doc: &aiden_code::Document,
	sel: Selection,
) {
	view.with_view(ui, |ui, v| {
		if matches!(v.mode(), Mode::Source | Mode::Text)
			&& let Some(code) = v.code()
		{
			code.with_view(ui, |ui, code| {
				code.set_selections(ui, doc, Selections::single(sel));
				code.reveal(ui, doc, sel.anchor, true);
			});
		} else {
			let y = v.position(ui, doc).map_or(0.0, |p| p.y);
			v.restore(ui, Some(doc), Position { selection: sel, top: sel.anchor, y });
		}
		v.focus(ui);
	});
}

/// Inserts `text` at the caret (over the selection) as one undo step, a
/// space either side where it would touch a word.
fn insert(app: &mut Aiden, text: &str, kind: EditKind) {
	let edit = {
		let Aiden { ui, draft, .. } = app;
		let Some(open) = draft.open.as_mut() else {
			return;
		};
		let doc = open.doc.borrow();
		let all = doc.text.to_string();
		let sel = open
			.view
			.with_view(ui, |ui, v| v.position(ui, &doc))
			.flatten()
			.map_or_else(|| Selection::caret(all.len()), |p| p.selection);
		let (from, to) =
			(sel.anchor.min(sel.head).min(all.len()), sel.anchor.max(sel.head).min(all.len()));
		let word = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
		let before = word(all[..from].chars().next_back()) && word(text.chars().next());
		let after = word(all[to..].chars().next()) && word(text.chars().next_back());
		let mut put = String::with_capacity(text.len() + 2);
		if before {
			put.push(' ');
		}
		put.push_str(text);
		if after {
			put.push(' ');
		}
		let end = from + put.len();
		(ChangeSet::replace(all.len(), from..to, put), Selection::caret(end))
	};
	apply(app, edit.0, edit.1, kind);
}

/// Applies `changes` to the draft as one undo step, the selection `after`,
/// as the view's own edits are; the editor follows it ([`super::edited`]).
fn apply(app: &mut Aiden, changes: ChangeSet, after: Selection, kind: EditKind) {
	{
		let Aiden { ui, draft, .. } = app;
		let Some(open) = draft.open.as_mut() else {
			return;
		};
		let pos = {
			let doc = open.doc.borrow();
			open
				.view
				.with_view(ui, |ui, v| v.position(ui, &doc))
				.flatten()
		};
		let before = pos.map_or_else(|| Selection::caret(0), |p| p.selection);
		let tx = Transaction {
			changes,
			before: Selections::single(before),
			after: Selections::single(after),
			kind,
			at_ms: ui.now,
		};
		let mut doc = open.doc.borrow_mut();
		open.view.with_view(ui, |ui, v| {
			if matches!(v.mode(), Mode::Source | Mode::Text)
				&& let Some(code) = v.code()
			{
				code.with_view(ui, |ui, code| code.apply(ui, &mut doc, &tx));
			} else {
				doc.apply(&tx);
				let y = pos.map_or(0.0, |p| p.y);
				v.restore(ui, Some(&doc), Position { selection: after, top: after.head, y });
			}
			v.focus(ui);
		});
	}
	super::edited(app);
}

// ------------------------------------------------------------ pictures

/// Ensures blob `blob`'s picture is decoded or queued for decoding.
fn ensure_thumb(app: &mut Aiden, blob: &str) {
	let wake = app.service_wake(Capability::Draft);
	let Aiden { draft, session, .. } = app;
	let Some(open) = draft.open.as_mut() else {
		return;
	};
	if open.att.thumbs.contains_key(blob) {
		return;
	}
	let bytes = session
		.pane(open.pane)
		.and_then(|p| p.term.as_ref())
		.and_then(|t| {
			t.screen()
				.surfaces()
				.blob(blob)
				.map(aiden_term::Blob::shared)
		});
	let Some(bytes) = bytes else {
		open.att.thumbs.insert(blob.to_owned(), Thumb::Missing);
		return;
	};
	open.att.thumbs.insert(blob.to_owned(), Thumb::Loading);
	let (tx, _) = open.att.decoder.get_or_insert_with(flume::unbounded);
	let (tx, id) = (tx.clone(), blob.to_owned());
	let job = move || {
		let _span = tracing::debug_span!("draft_thumb").entered();
		let raster = aiden_image::preview(&bytes, THUMB_SIDE, LIMITS);
		if tx.send((id, raster)).is_ok() {
			wake.wake();
		}
	};
	#[cfg(native)]
	aiden_thread::pool(aiden_thread::Qos::User).spawn(job);
	// No threads on the web: decode now, and `poll` takes it in as usual.
	#[cfg(not(native))]
	job();
}

/// Takes in decoded pictures: uploads them and re-patches the strip and
/// any open peek waiting on them.
pub(super) fn poll(app: &mut Aiden) {
	let Aiden { ui, draft, .. } = app;
	let Some(open) = draft.open.as_mut() else {
		return;
	};
	let Some((_, rx)) = open.att.decoder.as_ref() else {
		return;
	};
	let mut any_ready = false;
	for (blob, raster) in rx.try_iter() {
		if !matches!(open.att.thumbs.get(&blob), Some(Thumb::Loading)) {
			continue;
		}
		let Some(raster) = raster else {
			open.att.thumbs.insert(blob, Thumb::Missing);
			continue;
		};
		let (width, height) = (raster.width, raster.height);
		let key = ui.add_image_for(open.att.strip, ImageData {
			width,
			height,
			format: ImageFormat::Rgba8Premul,
			bytes: raster.into_bytes(),
		});
		#[expect(clippy::cast_precision_loss, reason = "a picture's side, well under 2^24")]
		let pic = Pic { key, w: width as f32, h: height as f32 };
		open.att.thumbs.insert(blob.clone(), Thumb::Ready(pic));
		any_ready = true;
		if let Some(node) = open.att.peek.node
			&& let Some(label) = open.att.peek.label.as_deref()
			&& let Some(a) = open.att.list.iter().find(|a| a.label == label)
			&& a.blob.as_deref() == Some(blob.as_str())
		{
			ui.update_component::<PeekCard, _>(node, |_, props| {
				props.visual = card_visual(&open.att.thumbs, a);
			});
		}
	}
	if any_ready {
		sync_strip(ui, open);
		app.render();
	}
}

// ------------------------------------------------------------ peek

/// The pointer moved onto a pill (`Some`) or off it: a rest shows its peek,
/// leaving hides it.
pub(super) fn atom_hover(app: &mut Aiden, hover: Option<AtomHover>) {
	let Aiden { ui, draft, .. } = app;
	let Some(open) = draft.open.as_mut() else {
		return;
	};
	let strip = open.att.strip;
	let peek = &mut open.att.peek;
	if let Some(h) = &hover
		&& peek.label.as_deref() == Some(h.label.as_str())
	{
		return;
	}
	hide_peek(ui, strip, peek);
	let Some(AtomHover { label, rect, .. }) = hover else {
		app.render();
		return;
	};
	peek.label = Some(label.clone());
	peek.timer = Some(ui.after_for(strip, PEEK_MS, move |doc| {
		doc.emit(strip, AttachAction::ShowPeek { label, rect });
	}));
}

/// Hides the peek and stops its rest.
fn hide_peek(ui: &mut aiden_ui::Document, strip: NodeId, peek: &mut Peek) {
	if let Some(timer) = peek.timer.take() {
		ui.cancel_timer_for(strip, timer);
	}
	if let Some(node) = peek.node.take()
		&& ui.contains(node)
	{
		ui.hide_top_layer(node);
		ui.remove(node);
	}
	peek.label = None;
}

/// Shows pill `label`'s peek by its box `rect` (viewport): above it where
/// there is room, else below.
fn show_peek(app: &mut Aiden, label: &str, rect: gfx::Rect) {
	let stage = app.stage.root();
	let blob = {
		let Aiden { ui, draft, .. } = app;
		let Some(open) = draft.open.as_mut() else {
			return;
		};
		if open.att.peek.label.as_deref() != Some(label) {
			return;
		}
		open.att.peek.timer = None;
		let Some(a) = open.att.list.iter().find(|a| a.label == label) else {
			return;
		};
		let s = ui.rect(stage).raw();
		let left = (rect.x - s.x).clamp(8.0, (s.w - PEEK_BOX.0 - 8.0).max(8.0));
		let above = rect.y - s.y > PEEK_BOX.1 + 40.0;
		let inset = if above {
			s.y + s.h - rect.y + 6.0
		} else {
			rect.y + rect.h - s.y + 6.0
		};
		let props = PeekProps {
			label: a.label.clone(),
			caption: a.caption.clone(),
			visual: card_visual(&open.att.thumbs, a),
			left: peek_px(left),
			above,
			inset: peek_px(inset),
		};
		let node = ui.mount_component::<PeekCard>(stage, props);
		ui.show_top_layer(node, LayerTier::Tooltip, InputTrap::None);
		open.att.peek.node = Some(node);
		a.blob.clone()
	};
	if let Some(blob) = blob {
		ensure_thumb(app, &blob);
	}
	app.render();
}

// ------------------------------------------------------------ paste, drop

/// A paste into the editor of clipboard `data`, its files or picture.
///
/// They go to the program as a paste into its pane does
/// ([`super::super::window`]), and the editor watches for what it inserts.
/// False when the editor is closed or the paste belongs to the text editor.
pub fn paste(
	app: &mut Aiden,
	data: aiden_window::ClipboardData,
	canvas: Option<aiden_ui::picture::Picture>,
) -> bool {
	let Some(open) = app.draft.open.as_ref().filter(|o| o.composer().is_some()) else {
		return false;
	};
	let pane = open.pane;
	if let Some(canvas) = canvas {
		watch(app);
		super::super::window::paste_canvas(app, pane, canvas);
		return true;
	}
	if data.files.is_empty() && data.image.is_none() {
		let attachment = if data.text.as_deref().is_some_and(|text| !text.is_empty()) {
			data
				.custom
				.iter()
				.any(|(_, bytes)| sniff_picture(bytes).is_some())
		} else {
			!data.custom.is_empty()
		};
		if !attachment {
			return false;
		}
	}
	watch(app);
	super::super::window::paste_pane(app, pane, data);
	true
}

/// A drag over the editor: files (or pictures by their bytes) are its to
/// attach.
fn drag_over(ev: &mut Event) {
	if ev.kinds.files == 0 {
		return;
	}
	ev.stop();
	ev.set_drop_operation(Some(aiden_ui::DropOp::Copy));
}

/// Files or pictures dropped on the editor: the files go to the program
/// as a drop on its pane hands them over, pictures by their bytes as a
/// pasted image; the editor watches for what it inserts.
fn dropped(doc: &mut aiden_ui::Document, ev: &mut Event) {
	let Some(data) = ev.data.as_ref() else {
		return;
	};
	let files = data.files.clone();
	let pictures: Vec<(String, Vec<u8>)> = data
		.blobs
		.iter()
		.filter_map(|b| {
			sniff_picture(&b.bytes).map(|kind| (kind.mime().to_owned(), b.bytes.to_vec()))
		})
		.collect();
	if files.is_empty() && pictures.is_empty() {
		return;
	}
	ev.stop();
	ev.prevent();
	let root = ev.current;
	super::super::defer(doc, move |app| {
		if app.draft.open.as_ref().is_some_and(|o| o.root == root) {
			dropped_files(app, files, pictures);
		}
	});
}

/// Delivers files or pictures dropped on the open draft editor to its pane.
fn dropped_files(
	app: &mut Aiden,
	#[allow(unused_variables)] files: Vec<std::path::PathBuf>,
	pictures: Vec<(String, Vec<u8>)>,
) {
	let Some(pane) = app.draft.open.as_ref().map(|o| o.pane) else {
		return;
	};
	watch(app);
	// A browser's dropped files have no path; only their pictures attach.
	#[cfg(native)]
	if !files.is_empty() {
		super::super::window::paste_files(app, pane, files);
	}
	for picture in pictures {
		app.paste_into(pane, "", vec![picture]);
	}
	app.render();
}

/// Keeps the composer's text as it is before a paste or drop goes to the
/// program (the first one's, while one is waiting), and starts the time
/// it has to take it.
fn watch(app: &mut Aiden) {
	let Some(open) = app.draft.open.as_ref() else {
		return;
	};
	let Some(composer) = open.composer() else {
		return;
	};
	let before = composer_text(app, open.pane, &composer.node);
	let Aiden { ui, draft, .. } = app;
	let Some(open) = draft.open.as_mut() else {
		return;
	};
	let super::Source::Composer(composer) = &open.source else {
		return;
	};
	let strip = open.att.strip;
	let before = match open.att.watch.take() {
		Some(w) => {
			ui.cancel_timer_for(strip, w.timer);
			w.before
		},
		None => before.unwrap_or_else(|| composer.was.0.clone()),
	};
	let timer = ui.after_for(strip, WATCH_MS, move |doc| {
		doc.emit(strip, AttachAction::Expired);
	});
	open.att.watch = Some(Watch { before, timer });
}

/// The program took nothing in time: a toast says so.
fn expired(app: &mut Aiden) {
	if app
		.draft
		.open
		.as_mut()
		.and_then(|o| o.att.watch.take())
		.is_none()
	{
		return;
	}
	tracing::debug!("draft editor: the program took no paste");
	aiden_kit::toast_level(
		&mut app.ui,
		ToastLevel::Info,
		&tr!("blocks.draft.nothing_was_attached"),
		&tr!("blocks.draft.the_program_didn_t_take_what_was_pasted_or"),
	);
	app.render();
}

#[cfg(test)]
mod tests {
	use super::inserted;

	#[test]
	fn what_the_program_inserted_is_the_middle_that_changed() {
		assert_eq!(inserted("ab", "a📷 #3 b"), "📷 #3 ");
		assert_eq!(inserted("look", "look📷 #1 "), "📷 #1 ");
		assert_eq!(inserted("", "x"), "x");
		assert_eq!(inserted("aa", "aaa"), "a");
		assert_eq!(inserted("same", "same"), "");
	}
}
