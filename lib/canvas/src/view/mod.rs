//! The canvas as a `aiden-ui` widget.
//!
//! [`CanvasView`] draws an [`Editor`]
//! through [`Renderer`] on one painter node, feeds it the node's pointer,
//! wheel, pinch, Pencil, key, focus and drop events, edits text in place
//! with a real `<textarea>`, and (optionally) shows the house chrome: a
//! tool bar, a style panel, a zoom pill, a minimap and menus. A Pencil squeeze
//! opens the Apple Pencil palette around the Pencil's tip (`palette`), chrome
//! or not.
//!
//! # Hosting a canvas
//!
//! 1. Register the stylesheet once, after kit's sheets:
//!    `doc.add_compiled(&aiden_canvas::view::SHEET)`. The fonts the looks use
//!    (Geist, Ioskeley Mono, Excalifont) come with `aiden_kit::install` of
//!    `aiden_theme_rbc::GEIST`.
//! 2. Mount it with [`CanvasView::mount`] (which stores the handle on `root`
//!    for [`CanvasView::from_node`]; [`CanvasView::remove`] unmounts it) and
//!    listen for [`CanvasEvent`] actions emitted from `root`
//!    (`Document::receive_action` / `Document::on_action`):
//!    - [`CanvasEvent::Changed`]: local edits, oldest first: persist and relay
//!      them. Edits from elsewhere go in with [`CanvasView::receive`] (never
//!      recorded in undo), a resync with [`CanvasView::reset`].
//!    - [`CanvasEvent::Menu`]: show [`menu_items`] for its facts at its
//!      viewport point with the host's menu system (or the house popover,
//!      [`CanvasView::open_menu`]) and hand the choice to
//!      [`CanvasView::menu_command`] (native menus: [`MenuCommand::id`] /
//!      [`MenuCommand::from_id`]).
//!    - [`CanvasEvent::Copied`]: write the clip to the pasteboard
//!      ([`crate::editor::CLIP_TYPE`] flavor = `clip.data`, plus `clip.text` as
//!      text, and on pasteboards without custom flavors (the web)
//!      [`Clip::html`] as HTML).
//!    - [`CanvasEvent::Paste`]: the object menu asked to paste: call
//!      [`CanvasView::paste_board`] over the host's pasteboard with its `at`.
//!    - [`CanvasEvent::PickImage`]: let the user pick images and call
//!      [`CanvasView::paste_images`] with their bytes and the page point.
//!    - [`CanvasEvent::CopyAs`]: put the selection (else every shape) on the
//!      pasteboard as a picture ([`CanvasView::picture`] draws it).
//!    - [`CanvasEvent::Export`]: export the document ([`CanvasView::editor`]
//!      reads it; [`CanvasView::picture`] draws the SVG and PNG).
//!    - [`CanvasEvent::Focus`]: the canvas gained or lost the keyboard.
//!    - [`CanvasEvent::Minimap`]: the user showed or hid the minimap: keep the
//!      choice and pass it back with [`CanvasView::set_minimap`].
//!    - [`CanvasEvent::Styling`], [`CanvasEvent::Feel`] and
//!      [`CanvasEvent::More`]: the phone ([`CanvasView::set_phone`]) puts its
//!      style panel and "…" choices in the host's sheets and asks for haptics.
//! 3. Keys. With [`Options::keys`] the canvas maps its own shortcuts
//!    ([`Command::from_key`]) and copies and cuts on ⌘C/⌘X itself (raising
//!    [`CanvasEvent::Copied`]) and copies as PNG on ⇧⌘C (raising
//!    [`CanvasEvent::CopyAs`]); ⌘V is left to the host's paste path
//!    (`aiden_window::Doc::paste`), which calls [`CanvasView::paste_board`]
//!    over its clipboard ([`aiden_ui::Clipboard`]: [`read`] decides what
//!    lands) when [`CanvasView::holds_focus`], in place for ⇧⌘V. A host with
//!    its own keymap (Aiden) passes `keys: false`, binds [`Command::ALL`] by
//!    [`Command::keys`] and runs them with [`CanvasView::run`] while the canvas
//!    holds focus, and routes its copy/cut/paste commands to
//!    [`CanvasView::copy`], [`CanvasView::cut`] and
//!    [`CanvasView::paste_board`]. Keys no binding took (Space, Escape, Delete,
//!    arrows, Enter, Tab) reach the editor either way. Plain-letter bindings
//!    must skip text fields: the in-place editor is a `<textarea>` inside
//!    [`CanvasView::root`].
//! 4. Focus: [`CanvasView::focus`] gives the canvas the keys (a press on it
//!    does too). Losing focus cancels whatever the pointers were doing.
//! 5. Theme: the canvas follows the `color-scheme` of its node (kit's
//!    `data-theme`); call [`CanvasView::refresh`] after flipping it so the
//!    painter redraws at once. The chrome colors the renderer reads are CSS
//!    custom properties on `.cv` (`--canvas-accent`, …, see
//!    [`crate::theme::Overrides`]).
//! 6. Size: nothing to call. The view observes its root's size
//!    ([`aiden_ui::Document::observe_size`]), so the chrome takes its narrow
//!    layouts as the view narrows in the host's post-layout pass
//!    ([`aiden_ui::finish_layout`]; the view's own input refits it too).
//!
//! Everything happens on the UI thread: hosts never borrow the editor
//! across a call into the view.

mod chrome;
mod input;
mod measure;
mod menu;
mod minimap;
mod palette;
mod pasteboard;
mod textedit;

use std::{
	cell::{Ref, RefCell},
	rc::Rc,
};

use aiden_i18n::tr;
use aiden_kit::{
	MenuData, MenuDataKind,
	popup::{MenuItemSpec, MenuRow, MenuSpec, PopupAction, PopupPlace},
};
use aiden_math::{DVec2, Vec2};
use aiden_media::SvgFonts;
use aiden_text::FontSystem;
use aiden_ui::{
	Clipboard, Cursor, Document, DropOp, Event, EventKind, Key, Modifiers, NodeId, PaintCx, Painted,
	Sheet, Tag,
	css::Scheme,
	placement::{Overflow, Side},
	sheet,
	top_layer::{Anchor, AnchorPlacement, AnchorSizing, InputTrap, LayerTier},
	ui,
};

pub use self::{
	input::{button, pencil, phase, pointer},
	measure::Measurer,
	menu::{MenuCommand, menu_items},
	pasteboard::{Incoming, read, reads},
};
use crate::{
	camera::Scrolling,
	editor::{
		Button, Clip, Command, Decoded, Editor, Measure, MenuFacts, Paste, Picture, Request,
		StyleEdit, SvgPicture, Tool,
	},
	export::{self, ExportError},
	model::{Change, Form, Look, Paper, Snapshot},
	render::{Frame, Renderer},
};

/// The canvas stylesheet: register it after kit's sheets.
pub const SHEET: Sheet = sheet!("../../styles/canvas.css");

/// How often the view polls a busy editor (a press held, the camera
/// gliding) for timed requests and changes, ms.
const PUMP_MS: f64 = 48.0;

/// How a [`CanvasView`] behaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Options {
	/// The view maps [`Command::from_key`] itself; hosts with their own
	/// keymap pass `false` and call [`CanvasView::run`].
	pub keys:   bool,
	/// Show the tool bar, style panel, zoom pill and menus.
	pub chrome: bool,
}

impl Default for Options {
	fn default() -> Self {
		Self { keys: true, chrome: true }
	}
}

/// What to export ([`CanvasEvent::Export`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Export {
	/// A PNG image of the selection, else the document.
	Png,
	/// An SVG of the selection, else the document.
	Svg,
	/// The portable single-file canvas.
	Canvas,
}

/// A picture format the object menu copies and exports the selection (else
/// every shape) as ([`MenuCommand::CopyAs`], [`MenuCommand::ExportAs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageFormat {
	/// A standalone SVG document ([`export::svg`]).
	Svg,
	/// A PNG image ([`export::png`]).
	Png,
}

impl From<ImageFormat> for Export {
	fn from(format: ImageFormat) -> Self {
		match format {
			ImageFormat::Svg => Self::Svg,
			ImageFormat::Png => Self::Png,
		}
	}
}

/// What a canvas tells its host (`Document::emit` on [`CanvasView::root`]).
#[derive(Clone, Debug, PartialEq)]
pub enum CanvasEvent {
	/// Local edits, oldest first: persist and relay them.
	Changed(Vec<Change>),
	/// Show the object menu ([`menu_items`] of `facts`) at viewport px
	/// (`x`, `y`) and route the choice to [`CanvasView::menu_command`].
	Menu {
		/// Viewport x.
		x:     f32,
		/// Viewport y.
		y:     f32,
		/// What the menu offers.
		facts: MenuFacts,
	},
	/// Put this clip on the pasteboard (a copy or a cut).
	Copied(Clip),
	/// Put the selection (else every shape) on the pasteboard as a picture
	/// in this format ([`CanvasView::picture`]): Copy as ▸ SVG / PNG, ⇧⌘C.
	CopyAs(ImageFormat),
	/// The user asked to paste (the object menu): read the pasteboard and
	/// call [`CanvasView::paste`] with `at` (view px; `None`: the center).
	Paste {
		/// Where, view px.
		at: Option<DVec2>,
	},
	/// Let the user pick images; insert them with
	/// [`CanvasView::paste_images`] at `at`.
	PickImage {
		/// Where, page units.
		at: DVec2,
	},
	/// Export the document.
	Export(Export),
	/// The canvas gained (`true`) or lost the keyboard.
	Focus(bool),
	/// The user showed (`true`) or hid the minimap.
	Minimap(bool),
	/// The phone's style sheet ([`CanvasView::set_phone`]): something with a
	/// style to set was selected (`true`; a new selection while the sheet
	/// shows too), or nothing is (`false`). The host shows a sheet holding
	/// [`CanvasView::mount_style`] and takes it away.
	Styling(bool),
	/// A touch the host may answer with a haptic ([`Feel`]).
	Feel(Feel),
	/// The phone's "…" was pressed ([`CanvasView::set_phone`]): the host
	/// shows what [`MoreFacts`] offers in its own sheet, in place of the
	/// popover, and runs the choices with [`CanvasView::run`] and the
	/// [`CanvasEvent::Export`] / [`CanvasEvent::CopyAs`] paths.
	More(MoreFacts),
}

/// What the phone's "…" offers ([`CanvasEvent::More`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoreFacts {
	/// The drawing tools the tool dock leaves out: tool, icon, label.
	pub tools:  Vec<(Tool, aiden_icons::Icon, std::borrow::Cow<'static, str>)>,
	/// The tool in use.
	pub tool:   Tool,
	/// Insert image is left out of the dock too.
	pub image:  bool,
	/// The document's look.
	pub look:   Look,
	/// The document's paper.
	pub paper:  Paper,
	/// The tool stays after drawing ([`Command::ToggleToolLock`]).
	pub locked: bool,
}

/// What a finger felt on the canvas ([`CanvasEvent::Feel`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feel {
	/// A style option (swatch, segment) was picked.
	Selection,
	/// A drag snapped to a guide.
	Snap,
	/// The zoom reached its limit.
	Limit,
}

/// One mounted canvas (see the module docs).
#[derive(Clone)]
pub struct CanvasView {
	/// What the painter and the handlers share.
	inner: Rc<Inner>,
}

/// The view's nodes and state, shared by the painter and the handlers.
struct Inner {
	/// How it behaves.
	options: Options,
	/// `.cv`.
	root:    NodeId,
	/// `.cv-surface`: the painter node.
	surface: NodeId,
	/// `.cv-text`: the in-place text editor.
	text:    NodeId,
	/// `.cv-hint`: the empty state.
	hint:    NodeId,
	/// The chrome's nodes, when shown.
	chrome:  Option<chrome::Chrome>,
	/// The style panel in the host's phone sheet
	/// ([`CanvasView::mount_style`]).
	sheet:   RefCell<Option<chrome::StylePanel>>,
	/// Mutable state.
	state:   RefCell<State>,
}

/// The editor, the renderer and what the view tracks of its input.
struct State {
	/// The editor.
	editor:   Editor,
	/// The renderer.
	renderer: Renderer,
	/// The view size given to the editor.
	size:     DVec2,
	/// Pointers pressed on the surface and the button each pressed.
	pressed:  Vec<(u32, Button)>,
	/// A pump timer is pending.
	pump:     bool,
	/// The canvas holds focus.
	focused:  bool,
	/// The cursor set on the surface.
	cursor:   Option<Cursor>,
	/// The shape the `<textarea>` edits.
	edit:     Option<crate::model::Id>,
	/// The empty state shows.
	empty:    Option<bool>,
	/// Where the last object menu opened, view px.
	menu_at:  Option<DVec2>,
	/// The last key down was ⇧⌘V (with [`Options::keys`]): the host's paste
	/// it brings lands in place.
	in_place: bool,
	/// The chrome's own state.
	chrome:   chrome::Local,
	/// The Pencil palette's state.
	palette:  palette::Local,
	/// The minimap's state.
	minimap:  minimap::Local,
	/// Phone mode ([`CanvasView::set_phone`]).
	phone:    bool,
	/// The selection last announced with [`CanvasEvent::Styling`].
	styled:   Vec<crate::model::Id>,
	/// Snap guides showed after the last settle.
	guided:   bool,
	/// The zoom sat at a limit after the last settle.
	limited:  bool,
}

impl State {
	/// The button pointer `id` pressed.
	fn held(&self, id: u32) -> Option<Button> {
		self.pressed.iter().find(|(p, _)| *p == id).map(|&(_, b)| b)
	}

	/// Forgets pointer `id`'s press; the button it pressed.
	fn release(&mut self, id: u32) -> Option<Button> {
		let at = self.pressed.iter().position(|(p, _)| *p == id)?;
		Some(self.pressed.remove(at).1)
	}

	/// Whether timed work may be pending: a press is held or the camera
	/// moves.
	fn busy(&self) -> bool {
		!self.pressed.is_empty() || self.editor.moving()
	}
}

impl Inner {
	/// Brings the editor's view size up to date with the surface as painted
	/// (untransformed); the surface's origin on screen.
	fn sync_size(&self, doc: &mut Document) -> Vec2 {
		let r = doc.rect(self.surface).raw();
		let size = DVec2::from(doc.box_size(self.surface).as_dsize());
		let mut st = self.state.borrow_mut();
		if size != st.size && size.x > 0.0 && size.y > 0.0 {
			st.size = size;
			st.editor.set_view(size);
		}
		r.origin()
	}

	/// Cancels every press (focus left, the capture was lost).
	fn cancel_presses(&self) {
		let mut st = self.state.borrow_mut();
		for (id, _) in std::mem::take(&mut st.pressed) {
			st.editor.pointer_cancel(id);
		}
	}
}

/// The surface's content: ticks the editor and draws it. The view's state
/// stays shared with the view handle and the event handlers.
struct Surface(Rc<Inner>);

impl Painted for Surface {
	fn paint(&mut self, cx: &mut PaintCx<'_>) {
		let mut guard = self.0.state.borrow_mut();
		let st = &mut *guard;
		let size = DVec2::from(cx.content.raw().size().as_dsize());
		if size != st.size && size.x > 0.0 && size.y > 0.0 {
			st.size = size;
			st.editor.set_view(size);
		}
		let more = st.editor.tick(cx.now);
		let frame = Frame {
			doc:     st.editor.doc(),
			camera:  st.editor.camera(),
			overlay: st.editor.overlay(),
			dark:    cx.style.scheme() == Scheme::Dark,
			moving:  st.editor.moving(),
			dots:    st.editor.dots(),
		};
		st.renderer.paint(cx, &frame);
		if more {
			cx.request_frame();
		} else if let Some(at) = st.editor.wake() {
			cx.request_frame_at(at);
		}
	}

	/// Never culled: painting ticks the editor.
	fn ink(
		&self,
		_border_box: aiden_ui::PxRect<aiden_ui::LocalPx>,
	) -> Option<aiden_ui::PxRect<aiden_ui::LocalPx>> {
		None
	}
}

/// Shared parts of the [`CanvasView`] rooted at `root`.
fn inner_of(doc: &Document, root: NodeId) -> Option<Rc<Inner>> {
	doc.state::<CanvasView>(root).map(|v| Rc::clone(&v.inner))
}

/// Node state linking an object menu back to its `.cv` root.
#[derive(Clone, Copy)]
struct MenuOwner(NodeId);

/// Routes `PopupAction::Menu` from [`CanvasView::open_menu`] back to
/// [`CanvasView::menu_command`].
fn on_object_menu_action(doc: &mut Document, root: NodeId, action: &PopupAction) -> bool {
	if let PopupAction::Menu(key) = action
		&& let Some(MenuOwner(cv_root)) = doc.state::<MenuOwner>(root).copied()
		&& let Some(view) = CanvasView::from_node(doc, cv_root)
		&& let Some(command) = MenuCommand::from_id(key)
	{
		view.menu_command(doc, command);
	}
	true
}

/// Converts [`MenuData`] trees into [`MenuItemSpec`]s for
/// [`aiden_kit::popup::open_menu`].
fn menu_specs(data: Vec<MenuData<MenuCommand>>) -> Vec<MenuItemSpec> {
	let mut out = Vec::with_capacity(data.len());
	for d in data {
		if d.separator {
			out.push(MenuItemSpec::Separator);
		}
		match d.kind {
			MenuDataKind::Separator => out.push(MenuItemSpec::Separator),
			MenuDataKind::Section => out.push(MenuItemSpec::Section { label: d.label }),
			MenuDataKind::Item => {
				let key = d.command.map_or_else(
					|| {
						if d.label.is_empty() {
							"submenu".to_owned()
						} else {
							d.label.clone()
						}
					},
					|c| c.id().to_owned(),
				);
				let row = MenuRow {
					key,
					label: d.label,
					detail: d.detail,
					keys: d.keys,
					title: d.disabled_reason,
					disabled: !d.enabled,
					danger: d.danger,
					keep_open: false,
					checked: d.checked,
					radio: d.radio,
					radio_group: d.radio_group,
					lead: d.lead,
					sub: None,
				};
				if d.submenu.is_empty() {
					out.push(MenuItemSpec::Row(row));
				} else {
					out.push(MenuItemSpec::Submenu { row, items: menu_specs(d.submenu) });
				}
			},
		}
	}
	out
}

impl CanvasView {
	/// Mounts a canvas editing `editor` under `parent` (which it fills).
	///
	/// DOM: `<div class="cv"><div class="cv-surface" tabindex=0
	/// role=application aria-label={tr!("chrome.canvas")}>` (the painter)
	/// `<textarea class="cv-text">` (in-place text) `<div class="cv-hint">`
	/// (empty state), then with chrome `.cv-tools` (bottom center), `.cv-nav`
	/// (bottom left), `.cv-mini` (the minimap, over the pill), `.cv-style`
	/// (top right) `</div>`.
	pub fn mount(doc: &mut Document, parent: NodeId, editor: Editor, options: Options) -> Self {
		crate::i18n::init();
		// Keep the keycap as its own node, wherever it falls in the translated
		// sentence.
		let hint = tr!("chrome.rectangle_hint", key = "\0");
		let (before, after) = hint.split_once('\0').unwrap_or((&hint, ""));
		let (mut surface, mut text, mut hint_node, mut hint_key) = Default::default();
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		ui!(patch doc, root =>
			<div class="cv">
				<div ref={&mut surface} class="cv-surface" tabindex="0" role="application"
					aria-label={tr!("chrome.canvas")} aria-roledescription={tr!("chrome.canvas_role")}/>
				<textarea ref={&mut text} class="cv-text" hidden aria-label={tr!("chrome.text")} autocomplete="off"/>
				<div ref={&mut hint_node} class="cv-hint" aria-hidden="true">
					<span class="cv-hint-keys">
						<span>{before}</span><span ref={&mut hint_key} class="kbd"/>
						<span>{after}</span>
					</span>
					<span class="cv-hint-touch">{tr!("chrome.draw_with_your_finger_or_apple_pencil")}</span>
				</div>
			</div>
		);
		let rect_key = Command::Tool(Tool::Geo(Form::Rect))
			.hint()
			.unwrap_or_else(|| "R".to_owned());
		doc.set_text(hint_key, &rect_key);
		let chrome = options.chrome.then(|| chrome::mount(doc, root));
		let inner = Rc::new(Inner {
			options,
			root,
			surface,
			text,
			hint: hint_node,
			chrome,
			sheet: RefCell::new(None),
			state: RefCell::new(State {
				editor,
				renderer: Renderer::new(),
				size: DVec2::ZERO,
				pressed: Vec::new(),
				pump: false,
				focused: false,
				cursor: None,
				edit: None,
				empty: None,
				menu_at: None,
				in_place: false,
				chrome: chrome::Local::default(),
				palette: palette::Local::default(),
				minimap: minimap::Local::default(),
				phone: false,
				styled: Vec::new(),
				guided: false,
				limited: false,
			}),
		});
		let view = Self { inner: Rc::clone(&inner) };
		doc.set_state(root, view.clone());
		doc.set_painted(surface, Surface(Rc::clone(&inner)));
		minimap::wire(doc, &inner);
		let s = surface;
		for kind in [
			EventKind::PointerDown,
			EventKind::PointerMove,
			EventKind::PointerUp,
			EventKind::PointerCancel,
			EventKind::PointerLeave,
			EventKind::LostPointerCapture,
			EventKind::Wheel,
			EventKind::Magnify,
			EventKind::SmartMagnify,
		] {
			doc.on_event(s, kind, move |doc, ev| {
				if let Some(inner) = inner_of(doc, root) {
					surface_event(doc, &inner, ev);
				}
			});
		}
		for kind in [EventKind::DragEnter, EventKind::DragOver, EventKind::DragLeave, EventKind::Drop]
		{
			doc.on_event(s, kind, move |doc, ev| {
				if let Some(inner) = inner_of(doc, root) {
					drag_event(doc, &inner, ev);
				}
			});
		}
		doc.on_event(root, EventKind::KeyDown, move |doc, ev| {
			if let Some(inner) = inner_of(doc, root) {
				key_event(doc, &inner, ev, true);
			}
		});
		doc.on_event(root, EventKind::KeyUp, move |doc, ev| {
			if let Some(inner) = inner_of(doc, root) {
				key_event(doc, &inner, ev, false);
			}
		});
		doc.on_event(root, EventKind::Pencil, move |doc, ev| {
			if let Some(inner) = inner_of(doc, root) {
				pencil_event(doc, &inner, ev);
			}
		});
		doc.on_event(root, EventKind::FocusIn, move |doc, _| {
			if let Some(inner) = inner_of(doc, root) {
				focus_event(doc, &inner);
			}
		});
		doc.on_event(root, EventKind::FocusOut, move |doc, _| {
			// Focus may be moving to another element of the canvas: look once
			// it has landed.
			doc.after_for(root, 0.0, move |doc| {
				if let Some(inner) = inner_of(doc, root) {
					focus_event(doc, &inner);
				}
			});
		});
		textedit::wire(doc, text, root);
		doc.observe_size(root, move |doc, _, size| {
			if let Some(inner) = inner_of(doc, root) {
				chrome::fit(doc, &inner, size.w);
			}
		});
		refresh_view(doc, &view.inner, true);
		view
	}

	/// The [`CanvasView`] mounted at `root`, if still attached.
	#[must_use]
	pub fn from_node(doc: &Document, root: NodeId) -> Option<Self> {
		doc.state::<Self>(root).cloned()
	}

	/// `.cv`, the view's root.
	#[must_use]
	pub fn root(&self) -> NodeId {
		self.inner.root
	}

	/// `.cv-surface`, the painter node that takes the keys.
	#[must_use]
	pub fn surface(&self) -> NodeId {
		self.inner.surface
	}

	/// The editor, to read (the document for export, the selection, the
	/// state for tests). Do not hold it across a call into the view.
	#[must_use]
	pub fn editor(&self) -> Ref<'_, Editor> {
		Ref::map(self.inner.state.borrow(), |s| &s.editor)
	}

	/// The selection (else every shape) as a standalone SVG ([`export::svg`])
	/// in the light or `dark` theme, its text laid out with `fonts` (the
	/// document's `doc.fonts`): what Copy as SVG and Export as SVG hand over.
	///
	/// # Errors
	/// [`ExportError::Empty`] when nothing paints.
	pub fn svg(&self, dark: bool, fonts: &mut FontSystem) -> Result<String, ExportError> {
		self.export(|doc, ids, options| export::svg(doc, ids, dark, options, fonts))
	}

	/// The selection (else every shape) as a picture at [`export::SCALE`]
	/// ([`export::picture`]) in the light or `dark` theme, its text laid out
	/// with `fonts` (the document's `doc.fonts`): what Copy as PNG and Export
	/// as PNG draw ([`Document::picture_for`]) and encode ([`export::png`]).
	///
	/// # Errors
	/// [`ExportError::Empty`] when nothing paints.
	pub fn picture(
		&self,
		dark: bool,
		fonts: &mut FontSystem,
	) -> Result<aiden_ui::picture::Picture, ExportError> {
		self
			.export(|doc, ids, options| export::picture(doc, ids, dark, options, fonts, export::SCALE))
	}

	/// Runs `f` on the document, the selection (`None`: nothing selected)
	/// and the default export options.
	fn export<R>(
		&self,
		f: impl FnOnce(&crate::doc::Doc, Option<&[crate::model::Id]>, &export::Options) -> R,
	) -> R {
		let st = self.inner.state.borrow();
		let selection = st.editor.selection();
		let ids = (!selection.is_empty()).then_some(selection);
		f(st.editor.doc(), ids, &export::Options::default())
	}

	/// Gives the canvas the keyboard.
	pub fn focus(&self, doc: &mut Document) {
		doc.focus(self.inner.surface);
	}

	/// Whether focus is in the canvas (its surface, its text editor or its
	/// chrome).
	#[must_use]
	pub fn holds_focus(&self, doc: &Document) -> bool {
		let root = self.inner.root;
		doc.focused()
			.is_some_and(|f| f == root || doc.ancestors(f).any(|a| a == root))
	}

	/// Unmounts the view.
	pub fn remove(self, doc: &mut Document) {
		palette::remove(doc, &self.inner);
		if let Some(chrome) = &self.inner.chrome {
			// Lifted out of the view ([`Self::lift_tools`]), it goes too.
			doc.remove(chrome.bar);
		}
		doc.clear_painted(self.inner.surface);
		doc.remove(self.inner.root);
	}

	/// The phone: lifts the tool dock out of the view into `layer` (the
	/// host's overlay layer, over its sheet: `.cv-tools.cv-lifted`) so the
	/// tools stay in reach while the sheet is up, or puts it back (`None`).
	pub fn lift_tools(&self, doc: &mut Document, layer: Option<NodeId>) {
		let Some(chrome) = &self.inner.chrome else {
			return;
		};
		if let Some(layer) = layer {
			doc.append(layer, chrome.bar);
		} else {
			let first = doc.children(chrome.root).first().copied();
			doc.insert_before(chrome.root, chrome.bar, first);
		}
		doc.toggle_class(chrome.bar, "cv-lifted", layer.is_some());
	}

	/// Runs `f` on the editor (with a [`Measure`] over `doc.fonts`), then
	/// brings the view up to date and emits the events it caused.
	pub fn edit<R>(
		&self,
		doc: &mut Document,
		f: impl FnOnce(&mut Editor, &mut dyn Measure) -> R,
	) -> R {
		edit_inner(doc, &self.inner, f)
	}

	/// Brings the view size up to date with its surface, as the next paint
	/// would, so [`Editor::visible`] answers for what shows now.
	pub fn sync_view(&self, doc: &mut Document) {
		self.inner.sync_size(doc);
	}

	/// Runs `command` on the canvas; whether it applied (hosts fall through
	/// otherwise).
	pub fn run(&self, doc: &mut Document, command: Command) -> bool {
		self.edit(doc, |e, m| e.run_measured(command, m))
	}

	/// Changes the canvas's style (the selection's, and new shapes').
	pub fn set_style(&self, doc: &mut Document, edit: StyleEdit) {
		self.edit(doc, |e, m| e.set_style(edit, m));
		doc.emit(self.inner.root, CanvasEvent::Feel(Feel::Selection));
	}

	/// The selection as a clip for the pasteboard.
	#[must_use]
	pub fn copy(&self) -> Option<Clip> {
		self.editor().copy()
	}

	/// Cuts the selection: the clip for the pasteboard.
	pub fn cut(&self, doc: &mut Document) -> Option<Clip> {
		self.edit(doc, |e, _| e.cut())
	}

	/// Pastes into the canvas at view point `at` (`None`: where
	/// [`Editor::paste`] puts it); whether anything landed.
	pub fn paste(&self, doc: &mut Document, paste: Paste, at: Option<DVec2>) -> bool {
		self.edit(doc, |e, m| e.paste(paste, at, m))
	}

	/// Pastes what clipboard `board` holds ([`read`]) into the canvas at view
	/// point `at` (`None`: where [`Editor::paste`] puts it), or exactly where
	/// it was copied when `in_place` or the paste came from ⇧⌘V on a canvas
	/// mapping its own keys; whether anything landed.
	pub fn paste_board(
		&self,
		doc: &mut Document,
		board: &dyn Clipboard,
		at: Option<DVec2>,
		in_place: bool,
	) -> bool {
		// ⇧⌘V on a canvas mapping its own keys pastes in place.
		let in_place = in_place || std::mem::take(&mut self.inner.state.borrow_mut().in_place);
		let fonts = SvgFonts::of(&mut doc.fonts);
		let Some(incoming) = read(board, &fonts) else {
			return false;
		};
		land(doc, &self.inner, incoming, move |e, paste, m| {
			if in_place {
				e.paste_in_place(paste, m)
			} else {
				e.paste(paste, at, m)
			}
		})
	}

	/// Inserts the image files among `files` (their bytes), laid out
	/// together around page point `at` (the view center when `None`) as one
	/// undo step, once any SVG among them is drawn; `false` when none is an
	/// image the canvas reads.
	pub fn paste_images(&self, doc: &mut Document, files: Vec<Vec<u8>>, at: Option<DVec2>) -> bool {
		let fonts = SvgFonts::of(&mut doc.fonts);
		let pictures: Vec<Decoded> = files
			.into_iter()
			.filter_map(|bytes| Decoded::read(bytes, &fonts))
			.collect();
		if pictures.is_empty() {
			return false;
		}
		land(doc, &self.inner, Incoming::Pictures(pictures), move |e, paste, m| {
			let at = at.map(|p| e.camera().to_view(p));
			e.paste(paste, at, m)
		})
	}

	/// Applies an edit made elsewhere to the canvas.
	pub fn receive(&self, doc: &mut Document, change: &Change) {
		self.edit(doc, |e, _| e.receive(change));
	}

	/// Replaces the canvas's document (a resync).
	pub fn reset(&self, doc: &mut Document, snapshot: Snapshot) {
		self.edit(doc, |e, _| e.reset(snapshot));
	}

	/// Redraws the canvas and its chrome (after a theme change).
	pub fn refresh(&self, doc: &mut Document) {
		self.inner.state.borrow_mut().chrome.shown = None;
		settle(doc, &self.inner, true);
	}

	/// Shows or hides the minimap (with [`Options::chrome`]) without raising
	/// [`CanvasEvent::Minimap`]: hosts restoring the user's choice.
	pub fn set_minimap(&self, doc: &mut Document, on: bool) {
		minimap::show(doc, &self.inner, on);
	}

	/// Phone mode: round 44 px-reach handles, the zoom pill and its "…"
	/// apart at the top (`.cv-phone`), no style popover, the style coming
	/// up in the host's sheet instead ([`CanvasEvent::Styling`]) and
	/// [`CanvasEvent::Feel`] for its haptics.
	pub fn set_phone(&self, doc: &mut Document, on: bool) {
		if self.inner.state.borrow().phone == on {
			return;
		}
		{
			let mut st = self.inner.state.borrow_mut();
			st.phone = on;
			st.editor.set_dots(on);
			st.chrome.shown = None;
		}
		doc.toggle_class(self.inner.root, "cv-phone", on);
		chrome::phone(doc, &self.inner, on);
		refresh_view(doc, &self.inner, true);
	}

	/// Builds the canvas's style panel into `parent` (the phone's sheet)
	/// for what is selected, kept up to date until [`Self::unmount_style`].
	pub fn mount_style(&self, doc: &mut Document, parent: NodeId) {
		let panel = chrome::sheet_panel(doc, parent, self.inner.root);
		*self.inner.sheet.borrow_mut() = Some(panel);
		self.inner.state.borrow_mut().chrome.shown = None;
		chrome::sync(doc, &self.inner);
	}

	/// Forgets the canvas's sheet panel (its sheet closed).
	pub fn unmount_style(&self) {
		self.inner.sheet.borrow_mut().take();
	}

	/// What the canvas has selected, for a heading: "1 rectangle",
	/// "3 shapes".
	#[must_use]
	pub fn selection_name(&self) -> String {
		let editor = self.editor();
		let ids = editor.selection();
		if let [only] = ids {
			editor
				.doc()
				.shape(*only)
				.map_or_else(|| tr!("selection.1_shape"), |s| chrome::single_selection(&s.kind))
				.into_owned()
		} else {
			let count = ids.len();
			tr!("selection.shapes", count = count, digits = count)
		}
	}

	/// Whether the minimap shows (the tiny layout hides it regardless).
	#[must_use]
	pub fn minimap(&self) -> bool {
		self.inner.state.borrow().minimap.on
	}

	/// Does what an object menu item chose; whether it did something.
	pub fn menu_command(&self, doc: &mut Document, command: MenuCommand) -> bool {
		match command {
			MenuCommand::Run(c) => self.run(doc, c),
			MenuCommand::Copy => {
				let clip = self.copy();
				let done = clip.is_some();
				if let Some(clip) = clip {
					doc.emit(self.inner.root, CanvasEvent::Copied(clip));
				}
				done
			},
			MenuCommand::Cut => {
				let clip = self.cut(doc);
				let done = clip.is_some();
				if let Some(clip) = clip {
					doc.emit(self.inner.root, CanvasEvent::Copied(clip));
				}
				done
			},
			MenuCommand::Paste => {
				let at = self.inner.state.borrow_mut().menu_at.take();
				doc.emit(self.inner.root, CanvasEvent::Paste { at });
				true
			},
			MenuCommand::CopyAs(format) => {
				let any = holds_shapes(self);
				if any {
					doc.emit(self.inner.root, CanvasEvent::CopyAs(format));
				}
				any
			},
			MenuCommand::ExportAs(format) => {
				let any = holds_shapes(self);
				if any {
					doc.emit(self.inner.root, CanvasEvent::Export(format.into()));
				}
				any
			},
		}
	}

	/// Opens the canvas's object menu for `facts` at viewport (`x`, `y`)
	/// as the house popover (for hosts without native context menus).
	pub fn open_menu(&self, doc: &mut Document, x: f32, y: f32, facts: &MenuFacts) {
		let home = doc.body();
		let spec = MenuSpec {
			items:           menu_specs(menu_items(facts)),
			select:          None,
			class:           None,
			label:           Some(tr!("chrome.canvas").into_owned()),
			unfocused:       false,
			highlight_first: false,
		};
		let handle = aiden_kit::popup::open_menu(
			doc,
			PopupPlace {
				owner: home,
				home,
				tier: LayerTier::Menu,
				trap: InputTrap::None,
				place: None,
				invoker: None,
				confine: None,
			},
			&spec,
		);
		doc.set_layer_anchor_sizing(
			handle.root,
			Some(AnchorPlacement {
				anchor: Anchor::Point([x, y].into()),
				prefer: Side::Below,
				gap:    0.0,
				margin: 8.0,
			}),
			AnchorSizing::Fixed(Overflow::Flip),
		);
		doc.set_state(handle.root, MenuOwner(self.inner.root));
		doc.receive_action::<PopupAction>(handle.root, on_object_menu_action);
	}
}

/// Runs `f` on `inner`'s editor and settles the view.
fn edit_inner<R>(
	doc: &mut Document,
	inner: &Rc<Inner>,
	f: impl FnOnce(&mut Editor, &mut dyn Measure) -> R,
) -> R {
	let out = {
		inner.sync_size(doc);
		let mut st = inner.state.borrow_mut();
		f(&mut st.editor, &mut Measurer(&mut doc.fonts))
	};
	settle(doc, inner, true);
	out
}

/// Whether `view` holds a shape to copy or export.
fn holds_shapes(view: &CanvasView) -> bool {
	!view.editor().doc().children(None).is_empty()
}

/// After the editor ran: drains its changes and requests into events,
/// repaints, updates the cursor, the text editor, the empty state and
/// (when `full`) the chrome, keeps the pump going while it is busy, and
/// emits the events on `inner.root`.
fn settle(doc: &mut Document, inner: &Rc<Inner>, full: bool) {
	let mut events = Vec::new();
	let requests = {
		let fonts = &mut doc.fonts;
		let mut st = inner.state.borrow_mut();
		// Text boxes a resize rescaled or rewrapped take their text's size.
		st.editor.refit(&mut Measurer(fonts));
		let changes = st.editor.take_changes();
		if !changes.is_empty() {
			events.push(CanvasEvent::Changed(changes));
		}
		st.editor.take_requests()
	};
	refresh_view(doc, inner, full);
	phone_events(inner, &mut events);
	let busy = {
		let mut st = inner.state.borrow_mut();
		let arm = st.busy() && !st.pump;
		st.pump |= arm;
		arm
	};
	if busy {
		let root = inner.root;
		doc.after_for(root, PUMP_MS, move |doc| {
			if let Some(inner) = inner_of(doc, root) {
				pump(doc, &inner);
			}
		});
	}
	for request in requests {
		match request {
			Request::Menu { at } => {
				let r = doc.rect(inner.surface).raw();
				let facts = {
					let mut st = inner.state.borrow_mut();
					st.menu_at = Some(at);
					st.editor.menu()
				};
				let p = r.origin() + at.as_vec2();
				events.push(CanvasEvent::Menu { x: p.x, y: p.y, facts });
			},
			Request::Palette { at } => palette::open(doc, inner, at),
			Request::PickImage { at } => events.push(CanvasEvent::PickImage { at }),
		}
	}
	for event in events {
		doc.emit(inner.root, event);
	}
}

/// What the phone's host hears after the editor ran
/// ([`CanvasView::set_phone`]): the selection to style coming or going
/// ([`CanvasEvent::Styling`]), a snap to a guide and the zoom reaching its
/// limit ([`CanvasEvent::Feel`]).
fn phone_events(inner: &Inner, events: &mut Vec<CanvasEvent>) {
	let mut st = inner.state.borrow_mut();
	let st = &mut *st;
	if !st.phone {
		return;
	}
	let styled = st
		.chrome
		.shown
		.as_ref()
		.is_some_and(chrome::Shown::styles_selection);
	let selection = st.editor.selection();
	if styled && st.styled != selection {
		st.styled = selection.to_vec();
		events.push(CanvasEvent::Styling(true));
	} else if !styled && !st.styled.is_empty() {
		st.styled.clear();
		events.push(CanvasEvent::Styling(false));
	}
	let guided = !st.editor.overlay().guides.is_empty();
	if guided && !st.guided {
		events.push(CanvasEvent::Feel(Feel::Snap));
	}
	st.guided = guided;
	let zoom = st.editor.camera().zoom;
	let limited = zoom <= crate::camera::MIN_ZOOM + 1e-9 || zoom >= crate::camera::MAX_ZOOM - 1e-9;
	if limited && !st.limited {
		events.push(CanvasEvent::Feel(Feel::Limit));
	}
	st.limited = limited;
}

/// Repaints and brings the cursor, the text editor, the empty state and
/// (when `full`) the chrome up to date.
fn refresh_view(doc: &mut Document, inner: &Inner, full: bool) {
	doc.mark_paint(inner.surface);
	minimap::refresh(doc, inner);
	let (cursor, empty) = {
		let st = inner.state.borrow();
		// The hint invites drawing: tools that only point at or pick what is
		// there (the laser, the lasso) have nothing to say on an empty page.
		let empty = st.editor.doc().paint_order().is_empty()
			&& st.editor.editing().is_none()
			&& st.pressed.is_empty()
			&& !matches!(st.editor.tool(), Tool::Lasso | Tool::Laser);
		(st.editor.cursor(), empty)
	};
	{
		let mut st = inner.state.borrow_mut();
		if st.cursor != Some(cursor) {
			st.cursor = Some(cursor);
			// Set, not styled: CSS has no keyword for a turned rotate cursor.
			doc.set_cursor(inner.surface, Some(cursor));
		}
		if st.empty != Some(empty) {
			st.empty = Some(empty);
			doc.set_attr(inner.hint, "hidden", !empty);
		}
	}
	textedit::sync(doc, inner);
	if full {
		chrome::sync(doc, inner);
		palette::sync(doc, inner);
	}
}

/// The pump: ticks a busy editor between input events (a long press, a
/// glide) and raises what it produced.
fn pump(doc: &mut Document, inner: &Rc<Inner>) {
	let now = doc.now;
	{
		let mut st = inner.state.borrow_mut();
		st.pump = false;
		st.editor.tick(now);
	}
	settle(doc, inner, true);
}

/// A pointer, wheel or pinch event on the surface.
fn surface_event(doc: &mut Document, inner: &Rc<Inner>, ev: &mut Event) {
	let origin = inner.sync_size(doc);
	let at = (Vec2::new(ev.x, ev.y) - origin).as_dvec2();
	// Scrolling as the user likes it elsewhere in the window.
	let scrolling = Scrolling {
		smooth:  doc.host_config().prefs.smooth_scroll,
		elastic: doc.host_config().prefs.rubber_band,
	};
	{
		let mut st = inner.state.borrow_mut();
		st.editor.set_scrolling(scrolling);
		st.editor.set_tuning(doc.host_config().tuning);
	}
	let mut full = true;
	match ev.kind {
		EventKind::PointerDown => {
			let Some(button) = input::button(ev) else {
				return;
			};
			// Raw contacts: no long-press menu, no focus default; the canvas
			// takes the keys itself.
			ev.prevent();
			ev.stop();
			// The editor ends the edit on the press, with what was typed.
			textedit::retype(doc, inner);
			chrome::pointer(doc, inner, ev.pointer.kind);
			doc.focus(inner.surface);
			doc.set_pointer_capture(inner.surface);
			let p = input::pointer(ev, origin, button);
			let mut st = inner.state.borrow_mut();
			st.release(p.id);
			st.pressed.push((p.id, button));
			st.editor.pointer_down(&p);
		},
		EventKind::PointerMove => {
			let mut st = inner.state.borrow_mut();
			let button = st.held(ev.pointer.id).unwrap_or(if ev.pointer.eraser {
				Button::Eraser
			} else {
				Button::Primary
			});
			st.editor.pointer_move(&input::pointer(ev, origin, button));
			full = false;
		},
		EventKind::PointerUp => {
			let mut st = inner.state.borrow_mut();
			// The button of its press: an eraser's release may not say so.
			let Some(button) = st.release(ev.pointer.id) else {
				return;
			};
			st.editor.pointer_up(&input::pointer(ev, origin, button));
			if st.pressed.is_empty() {
				doc.release_pointer_capture();
			}
		},
		EventKind::PointerCancel => {
			let mut st = inner.state.borrow_mut();
			if st.release(ev.pointer.id).is_some() {
				st.editor.pointer_cancel(ev.pointer.id);
			}
		},
		EventKind::LostPointerCapture => inner.cancel_presses(),
		EventKind::PointerLeave => {
			let mut st = inner.state.borrow_mut();
			if st.pressed.is_empty() {
				st.editor.pointer_leave();
			}
			full = false;
		},
		EventKind::Wheel => {
			ev.prevent();
			ev.stop();
			let delta = ev.delta.as_dvec2();
			inner
				.state
				.borrow_mut()
				.editor
				.wheel(at, delta, ev.precise, ev.mods, ev.time);
		},
		EventKind::Magnify => {
			ev.prevent();
			ev.stop();
			inner.state.borrow_mut().editor.magnify(
				at,
				f64::from(ev.scale),
				input::phase(ev.phase),
				ev.time,
			);
		},
		EventKind::SmartMagnify => {
			ev.prevent();
			ev.stop();
			inner.state.borrow_mut().editor.smart_magnify(at, ev.time);
		},
		_ => return,
	}
	settle(doc, inner, full);
}

/// A key on the canvas (not in its text editor).
fn key_event(doc: &mut Document, inner: &Rc<Inner>, ev: &mut Event, down: bool) {
	if doc.closest(ev.target, "textarea,input").is_some() {
		return;
	}
	let Some(k) = ev.key else {
		return;
	};
	let mods = ev.mods;
	if down && k == Key::Escape && (palette::escape(doc, inner) || chrome::close_style(doc, inner)) {
		ev.prevent();
		ev.stop();
		return;
	}
	let mut copied = None;
	let mut copy_as = None;
	let used = {
		let mut st = inner.state.borrow_mut();
		if down {
			st.in_place = inner.options.keys
				&& mods.shift
				&& accel(Modifiers { shift: false, ..mods })
				&& matches!(k, Key::Char('v' | 'V'));
		}
		let e = &mut st.editor;
		if down {
			let mut used = false;
			if inner.options.keys {
				if let Some(command) = Command::from_key(&k, mods) {
					used = e.run_measured(command, &mut Measurer(&mut doc.fonts));
				}
				if !used
					&& mods.shift
					&& accel(Modifiers { shift: false, ..mods })
					&& matches!(k, Key::Char('c' | 'C'))
				{
					// ⇧⌘C: Copy as PNG (tldraw's), the selection else every shape.
					used = !e.doc().children(None).is_empty();
					copy_as = used.then_some(ImageFormat::Png);
				}
				if !used && accel(mods) {
					copied = match k {
						Key::Char('c') => e.copy(),
						Key::Char('x') => e.cut(),
						_ => None,
					};
					used = copied.is_some();
				}
			}
			used || e.key_down(&k, mods)
		} else {
			e.key_up(&k, mods)
		}
	};
	if used {
		ev.prevent();
		ev.stop();
	}
	if let Some(clip) = copied {
		doc.emit(inner.root, CanvasEvent::Copied(clip));
	}
	if let Some(format) = copy_as {
		doc.emit(inner.root, CanvasEvent::CopyAs(format));
	}
	settle(doc, inner, true);
}

/// Whether `mods` hold this platform's command key alone: ⌘, or a PC's
/// Ctrl, which hosts report as `primary` too.
const fn accel(mods: Modifiers) -> bool {
	mods.primary && !mods.secondary && !mods.alt
}

/// An Apple Pencil gesture while the canvas holds focus.
fn pencil_event(doc: &mut Document, inner: &Rc<Inner>, ev: &mut Event) {
	let Some(gesture) = input::pencil(ev) else {
		return;
	};
	ev.stop();
	// The palette opens where the Pencil hovers, when the host knows.
	let origin = inner.sync_size(doc);
	let hover = ev
		.pencil
		.and_then(|p| p.hover)
		.filter(|_| gesture == crate::editor::Pencil::Squeeze)
		.map(|p| (Vec2::new(p.x, p.y) - origin).as_dvec2());
	{
		let mut st = inner.state.borrow_mut();
		st.palette.hover = hover;
		st.editor.pencil(gesture);
	}
	settle(doc, inner, true);
}

/// Focus moved into or out of the canvas: leaving it cancels the presses
/// and the held keys.
fn focus_event(doc: &mut Document, inner: &Rc<Inner>) {
	let root = inner.root;
	let inside = doc
		.focused()
		.is_some_and(|f| f == root || doc.ancestors(f).any(|a| a == root));
	let changed = {
		let mut st = inner.state.borrow_mut();
		let changed = st.focused != inside;
		st.focused = inside;
		changed
	};
	if !changed {
		return;
	}
	if !inside {
		palette::close(doc, inner);
		inner.cancel_presses();
		inner
			.state
			.borrow_mut()
			.editor
			.key_up(&Key::Space, Modifiers::default());
		doc.release_pointer_capture();
	}
	doc.emit(inner.root, CanvasEvent::Focus(inside));
	settle(doc, inner, true);
}

/// A system drag over the surface: image files and blobs drop in laid out
/// together around the drop point as one undo step, else its text or links
/// ([`pasteboard::dropped`]).
fn drag_event(doc: &mut Document, inner: &Rc<Inner>, ev: &mut Event) {
	match ev.kind {
		EventKind::DragEnter | EventKind::DragOver => {
			if ev.kinds.files > 0 || ev.kinds.text || ev.kinds.urls {
				ev.set_drop_operation(Some(DropOp::Copy));
				doc.add_class(inner.root, "drop");
			}
		},
		EventKind::DragLeave => doc.remove_class(inner.root, "drop"),
		EventKind::Drop => {
			doc.remove_class(inner.root, "drop");
			let Some(data) = ev.data.take() else {
				return;
			};
			let origin = inner.sync_size(doc);
			let at = (Vec2::new(ev.x, ev.y) - origin).as_dvec2();
			let fonts = SvgFonts::of(&mut doc.fonts);
			let incoming = pasteboard::dropped(data, &fonts);
			doc.focus(inner.surface);
			match incoming {
				Some(incoming) => {
					land(doc, inner, incoming, move |e, paste, m| e.paste(paste, Some(at), m));
				},
				None => settle(doc, inner, true),
			}
		},
		_ => {},
	}
}

/// Lands `incoming` on the canvas through `place` (the editor's paste, with
/// where it goes): at once, or, with SVG documents among its pictures, once
/// every one of them is drawn ([`Document::picture_for`]), all of them together
/// and in order, an SVG that does not draw left out. Whether anything lands
/// (or is on its way).
fn land(
	doc: &mut Document,
	inner: &Rc<Inner>,
	incoming: Incoming,
	place: impl FnOnce(&mut Editor, Paste, &mut dyn Measure) -> bool + 'static,
) -> bool {
	/// Pictures waiting for their SVGs to be drawn.
	struct Gathering<F> {
		/// In paste order; `None` while drawing, or when it did not draw.
		slots: Vec<Option<Picture>>,
		/// SVGs still drawing.
		left:  usize,
		/// Lands them, once.
		place: Option<F>,
	}

	let decoded = match incoming {
		Incoming::Paste(paste) => {
			return edit_inner(doc, inner, |e, m| place(e, paste, m));
		},
		Incoming::Pictures(decoded) => decoded,
	};
	let mut slots = Vec::with_capacity(decoded.len());
	let mut svgs = Vec::new();
	for decoded in decoded {
		match decoded {
			Decoded::Picture(picture) => slots.push(Some(picture)),
			Decoded::Svg(svg) => {
				svgs.push((slots.len(), svg));
				slots.push(None);
			},
		}
	}
	if svgs.is_empty() {
		let pictures = slots.into_iter().flatten().collect();
		return edit_inner(doc, inner, |e, m| place(e, Paste::Pictures(pictures), m));
	}
	let left = svgs.len();
	let gathering = Rc::new(RefCell::new(Gathering { slots, left, place: Some(place) }));
	let cv_root = inner.root;
	for (slot, SvgPicture { svg, pixels, size }) in svgs {
		let gathering = Rc::clone(&gathering);
		let request = aiden_ui::picture::Picture::new(svg, pixels);
		doc.picture_for(cv_root, request, move |doc, drawn| {
			let (pictures, place) = {
				let mut g = gathering.borrow_mut();
				g.slots[slot] = drawn.and_then(|drawn| Picture::drawn(drawn, size));
				g.left -= 1;
				if g.left > 0 {
					return;
				}
				let pictures: Vec<Picture> =
					std::mem::take(&mut g.slots).into_iter().flatten().collect();
				(pictures, g.place.take())
			};
			if let Some(place) = place
				&& !pictures.is_empty()
				&& let Some(inner) = inner_of(doc, cv_root)
			{
				edit_inner(doc, &inner, |e, m| place(e, Paste::Pictures(pictures), m));
			}
		});
	}
	true
}

#[cfg(test)]
mod tests;
