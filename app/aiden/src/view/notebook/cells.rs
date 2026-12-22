//! A notebook cell's DOM: the gutter prompt (`[ ]:` `[*]:` `[12]:`), the
//! collapser bars, the input (an inline code view while it is code or
//! being edited, rendered markdown, a raw cell's text), the meta line
//! (duration, tags), the outputs ([`super::output::OutputArea`]) and the
//! stdin row while the kernel asks for input.
//!
//! ```text
//! .nb-cell.kcode|.kmd|.kraw [.sel .active .edit .running .queued .folded]
//!   .nb-in
//!     .nb-ch       the phone's card header: [12] · ≡ · Run/Stop · ⋯
//!                  (`notebook-phone.css`; hidden on the desktop)
//!     .nb-gut      prompt (mono), drag to reorder; a heading cell's caret
//!     .nb-bar-in   collapser
//!     .nb-src      .ed-code.inline | .md | pre.nb-raw | .nb-ellipsis
//!   .nb-meta       1.2s · tags
//!   .nb-outs       .nb-bar-out + .nbo (the output area) | .nb-ellipsis
//!   .nb-stdin      prompt + field
//! ```

use std::{borrow::Cow, path::Path};

use aiden_code::{CodeHandle, Layout, WrapMode};
use aiden_i18n::tr;
use aiden_markdown_view::{MarkdownHandle, MarkdownView};
use aiden_notebook::CellKind;
use aiden_ui::{Document, Key, NodeId, PointerButton, RetainedComponent, Tag, ui};
use aiden_studio_icons::Icon;

use super::{
	NotebookId, NotebookView, drag, kernel,
	model::{Cell, Run},
	ops,
	output::{self, OutputArea},
	phone, slot,
};
use crate::view::lightbox;

/// Props passed to [`CellPane`].
struct CellProps<'a> {
	key:     u32,
	kind:    CellKind,
	prompt:  String,
	sel:     bool,
	active:  bool,
	edit:    bool,
	run:     Run,
	in_hid:  bool,
	out_hid: bool,
	open:    bool,
	raw:     Option<String>,
	took:    Option<String>,
	tags:    Vec<String>,
	heading: Option<(u8, bool, usize)>,
	folded:  bool,
	input:   Option<&'a kernel::Input>,
}

/// Actions emitted by [`CellPane`] and handled by [`super::NotebookView`].
#[derive(Clone, Copy, Debug)]
pub(super) enum CellAction {
	Press { in_editor: bool, in_output: bool, shift: bool },
	DoubleClick,
	DragDown { x: f32, y: f32, shift: bool },
	DragMove { x: f32, y: f32 },
	DragUp,
	DragCancel,
	DragScroll,
	DragRefresh,
	RunCell,
	CellMenu,
	ToggleHeading,
	ToggleInput,
	ToggleOutput,
	StdinSubmit(u64),
}

/// Retained cell chrome and slots.
struct CellPane;

pub(super) fn key(doc: &Document, root: NodeId) -> Option<u32> {
	doc.component_state::<CellPane>(root).copied()
}

impl RetainedComponent for CellPane {
	type Action = CellAction;
	type Props<'a> = CellProps<'a>;
	type State = u32;

	fn mount(doc: &mut Document, parent: NodeId, props: CellProps<'_>) -> (NodeId, u32) {
		let root = doc.create(Tag::Div);
		doc.append(parent, root);
		let mut key = props.key;
		Self::patch(doc, root, &mut key, props);
		(root, key)
	}

	fn slot(doc: &Document, root: NodeId, _: &u32) -> NodeId {
		slot(doc, slot(doc, root, "nb-in"), "nb-src")
	}

	fn action(doc: &mut Document, root: NodeId, key: &mut u32, action: &CellAction) -> bool {
		let NotebookId(id) = *doc.context::<NotebookId>(root).expect("cell in a notebook");
		let (key, action) = (*key, *action);
		crate::view::defer(doc, move |app| {
			// A reload or undo can replace a cell with the same key before
			// this action reaches the host. Only its original owner can act.
			if !app.ui.contains(root) {
				return;
			}
			match action {
				CellAction::Press { in_editor, in_output, shift } => {
					super::cell_press_action(app, id, key, in_editor, in_output, shift);
				},
				CellAction::DoubleClick => {
					ops::edit(app, id, key);
					app.render();
				},
				CellAction::DragDown { x, y, shift } => drag::down(app, id, key, x, y, shift),
				CellAction::DragMove { x, y } => drag::moved(app, id, x, y),
				CellAction::DragUp => drag::up(app, id),
				CellAction::DragScroll => drag::tick(app, id, key, root),
				CellAction::DragRefresh => drag::refresh(app, id, key),
				CellAction::DragCancel => {
					drag::cancel(app, id);
				},
				CellAction::RunCell => phone::run_cell(app, id, key),
				CellAction::CellMenu => phone::cell_menu(app, id, key, false),
				CellAction::ToggleHeading => ops::toggle_heading(app, id, key),
				CellAction::ToggleInput => ops::toggle_input(app, id, key),
				CellAction::ToggleOutput => ops::toggle_output(app, id, key),
				CellAction::StdinSubmit(request) => {
					if app
						.stage
						.registered::<NotebookView>(id)
						.and_then(|view| view.kernel.input.as_ref())
						.is_some_and(|input| input.cell == key && input.request == request)
					{
						kernel::reply_input(app, id);
					}
				},
			}
		});
		true
	}

	fn patch(doc: &mut Document, root: NodeId, _: &mut u32, props: CellProps<'_>) {
		let key = props.key;
		let count = match props.kind {
			CellKind::Code => Cow::Borrowed(props.prompt.trim_end_matches(':')),
			CellKind::Markdown => tr!("blocks.notebook.markdown"),
			CellKind::Raw => tr!("blocks.notebook.raw"),
		};
		let (run_label, run_name) = if props.run == Run::Idle {
			(tr!("blocks.notebook.run"), tr!("blocks.notebook.run_cell"))
		} else {
			(tr!("blocks.notebook.stop"), tr!("blocks.notebook.interrupt_the_kernel"))
		};
		let cell_label = match props.kind {
			CellKind::Code => {
				tr!("blocks.notebook.code_cell_prompt", prompt = props.prompt.trim_end_matches(':'))
			},
			CellKind::Markdown => tr!("blocks.notebook.markdown_cell").into_owned(),
			CellKind::Raw => tr!("blocks.notebook.raw_cell").into_owned(),
		};
		let (caret_title, caret_expanded) = match props.heading {
			Some((_, true, hides)) => {
				(tr!("blocks.notebook.expand_section_hides_hidden", hides = hides), Some("false"))
			},
			Some((_, false, _)) => {
				(tr!("blocks.notebook.collapse_section").into_owned(), Some("true"))
			},
			None => (tr!("blocks.notebook.collapse_section").into_owned(), None),
		};
		let request = props.input.map(|i| i.request);
		let (stdin_prompt, stdin_type, stdin_aria) = match props.input {
			Some(input) => (
				input.prompt.as_str(),
				if input.password { "password" } else { "text" },
				if input.prompt.trim().is_empty() {
					tr!("blocks.notebook.input").into_owned()
				} else {
					input.prompt.trim().to_owned()
				},
			),
			None => ("", "text", String::new()),
		};
		let mut stdin = None;
		ui!(patch doc, root =>
			<div class="nb-cell"
				class:kcode={props.kind == CellKind::Code}
				class:kmd={props.kind == CellKind::Markdown}
				class:kraw={props.kind == CellKind::Raw}
				class:sel={props.sel}
				class:active={props.active}
				class:edit={props.edit}
				class:running={matches!(props.run, Run::Running(_))}
				class:queued={props.run == Run::Queued}
				class:in-hid={props.in_hid}
				class:out-hid={props.out_hid}
				class:folded={props.folded}
				class:open={props.open}
				class:heading={props.heading.is_some()}
				class:h-collapsed={props.heading.is_some_and(|(_, c, _)| c)}
				role="listitem"
				data-key={key.to_string()}
				data-level={props.heading.map(|(l, _, _)| l.to_string())}
				aria-selected={if props.sel { "true" } else { "false" }}
				aria-label={cell_label}
				on:pointerdown={move |doc, ev| {
					if ev.button == PointerButton::Primary {
						doc.emit(
							ev.current,
							CellAction::Press {
								in_editor: doc.closest(ev.target, ".ed-code").is_some(),
								in_output: doc.closest(ev.target, ".nbo,.nb-stdin").is_some(),
								shift: ev.mods.shift,
							},
						);
					}
				}}
				on:dblclick={move |doc, ev| {
					if doc.closest(ev.target, ".ed-code,.nbo").is_none() {
						doc.emit(ev.current, CellAction::DoubleClick);
					}
				}}>
				<div class="nb-in">
					<div class="nb-ch">
						<span class="nb-ch-n" class:live={props.run != Run::Idle}>{count}</span>
						<span class="nb-sp"/>
						<button class="nb-ch-b nb-ch-grip tp-press tp-btn" type="button"
							aria-label={tr!("blocks.notebook.drag_to_move_the_cell")}
							on:pointerdown={move |doc, ev| {
								if ev.button == PointerButton::Primary {
									ev.stop();
									ev.prevent();
									aiden_kit::drag::capture(doc, ev.current);
									doc.emit(
										ev.current,
										CellAction::DragDown { x: ev.x, y: ev.y, shift: ev.mods.shift },
									);
								}
							}}
							on:pointermove={|doc, ev| { doc.emit(ev.current, CellAction::DragMove { x: ev.x, y: ev.y }); }}
							on:pointerup={CellAction::DragUp}
							on:pointercancel={CellAction::DragCancel}><i:align-justify/></button>
						<button class="nb-ch-b nb-ch-run tp-press tp-btn" type="button"
							aria-label={run_name}
							on:click={CellAction::RunCell}>
							<span class="nb-ch-go"><i:play/></span>
							<span class="nb-ch-st"><i:stop/></span>
							<span>{run_label}</span>
						</button>
						<button class="nb-ch-b nb-ch-more tp-press tp-btn" type="button"
							aria-label={tr!("blocks.notebook.cell_actions")}
							aria-haspopup="menu"
							on:click={CellAction::CellMenu}><i:more/></button>
					</div>
					<div class="nb-gut" aria-hidden="true"
						on:pointerdown={move |doc, ev| {
							if ev.button == PointerButton::Primary {
								ev.stop();
								ev.prevent();
								aiden_kit::drag::capture(doc, ev.current);
								doc.emit(
									ev.current,
									CellAction::DragDown { x: ev.x, y: ev.y, shift: ev.mods.shift },
								);
							}
						}}
						on:pointermove={|doc, ev| { doc.emit(ev.current, CellAction::DragMove { x: ev.x, y: ev.y }); }}
						on:pointerup={CellAction::DragUp}
						on:pointercancel={CellAction::DragCancel}>
						<button class="nb-caret" tabindex="-1"
							aria-label={caret_title.clone()}
							title={caret_title}
							aria-expanded={caret_expanded}
							on:pointerdown={|_doc, ev| ev.stop()}
							on:click={CellAction::ToggleHeading}><i:chev/></button>
						<span class="nb-prompt" class:live={props.run != Run::Idle}>{props.prompt.as_str()}</span>
					</div>
					<div class="nb-bar-in" title={tr!("blocks.notebook.collapse_input")}
						on:pointerdown={|_doc, ev| ev.stop()}
						on:click={CellAction::ToggleInput}/>
					<div class="nb-src">
						<button class="nb-ellipsis" title={tr!("blocks.notebook.show_input")}
							on:click={CellAction::ToggleInput}>
							<i:more/><span>{tr!("blocks.notebook.input_hidden")}</span>
						</button>
						if let Some(raw) = &props.raw {
							<pre class="nb-raw">{raw.as_str()}</pre>
						}
					</div>
				</div>
				<div class="nb-meta" class:on={props.took.is_some() || !props.tags.is_empty()}>
					if let Some(took) = &props.took {
						<span class="nb-took" title={tr!("blocks.notebook.last_run_took")}>{took.as_str()}</span>
					}
					for (i, tag) in props.tags.iter().enumerate(), key = (i, tag.clone()) {
						<aiden_kit::Chip props={aiden_kit::Chip::default().class("nb-tag").label(tag)}/>
					}
				</div>
				<div class="nb-outs" class:on={props.kind == CellKind::Code}>
					<div class="nb-bar-out" title={tr!("blocks.notebook.collapse_output")}
						on:pointerdown={|_doc, ev| ev.stop()}
						on:click={CellAction::ToggleOutput}/>
					<button class="nb-ellipsis" title={tr!("blocks.notebook.show_output")}
						on:click={CellAction::ToggleOutput}>
						<i:more/><span>{tr!("blocks.notebook.output_hidden")}</span>
					</button>
				</div>
				<div class="nb-stdin" class:on={props.input.is_some()}>
					<span class="nb-stdin-p">{stdin_prompt}</span>
					<input ref={&mut stdin} class="nb-stdin-f" autocomplete="off" spellcheck="false"
						type={stdin_type}
						aria-label={stdin_aria}
						on:keydown={move |doc, ev| {
							if ev.key == Some(Key::Enter) && let Some(request) = request {
								ev.prevent();
								ev.stop();
								doc.emit(ev.current, CellAction::StdinSubmit(request));
							}
						}}/>
				</div>
			</div>
		);
		doc.memo::<CellPane, _>(stdin.expect("stdin field"), request, |doc, field| {
			if request.is_some() {
				doc.set_input_value(field, "");
				doc.focus(field);
			} else if doc.focused() == Some(field)
				&& let Some(list) = doc.closest(root, ".nb-scroll")
			{
				doc.focus(list);
			}
		});
	}
}

/// What [`CellView::sync`] needs besides the cell.
pub struct Cx<'a> {
	/// The notebook block.
	pub block:       u64,
	/// The notebook's folder.
	pub dir:         &'a Path,
	/// The outputs' context pieces.
	pub images:      &'a output::Images,
	/// Writable runtime folder.
	pub runtime:     &'a Path,
	/// Interactive HTML setting.
	pub interactive: bool,
	/// Outputs past this many lines scroll (0: never).
	pub scroll:      u32,
	/// Code cells number their lines.
	pub numbers:     bool,
	/// Code cells wrap.
	pub wrap:        bool,
	/// Text size (px).
	pub font:        u16,
	/// Selected.
	pub sel:         bool,
	/// Active.
	pub active:      bool,
	/// Editor focused.
	pub edit:        bool,
	/// Hidden under a collapsed heading.
	pub folded:      bool,
	/// Cells a collapsed heading hides.
	pub hides:       usize,
	/// The kernel asks this cell for input.
	pub input:       Option<&'a kernel::Input>,
}

/// One mounted cell.
pub struct CellView {
	/// The cell's key.
	pub key:        u32,
	/// The cell build it shows ([`Cell::generation`]).
	pub generation: u64,
	/// `.nb-cell` ([`CellPane`] root).
	pub root:       NodeId,
	/// The editor, while mounted.
	pub code:       Option<CodeHandle>,
	/// Rendered markdown.
	md:             Option<MarkdownHandle>,
	/// The output area (code cells).
	pub area:       Option<OutputArea>,
}

/// The prompt of `cell` (`[ ]:`, `[*]:`, `[12]:`; none for markdown and
/// raw cells).
pub fn prompt(cell: &Cell) -> String {
	if cell.kind != CellKind::Code {
		return String::new();
	}
	match (cell.run, cell.count) {
		(Run::Queued | Run::Running(_), _) => String::from("[*]:"),
		(Run::Idle, Some(n)) => format!("[{n}]:"),
		(Run::Idle, None) => String::from("[ ]:"),
	}
}

/// `1.2s`, `840ms`, `2m 5s`.
pub fn duration(d: std::time::Duration) -> String {
	let ms = d.as_millis();
	if ms < 1000 {
		tr!("blocks.notebook.ms_ms", ms = ms as u16)
	} else if ms < 60_000 {
		format!("{:.1}s", d.as_secs_f64())
	} else {
		format!("{}m {}s", ms / 60_000, (ms % 60_000) / 1000)
	}
}

impl CellView {
	/// Mounts `cell` of block `block` as a child of `parent`.
	pub fn mount_doc(doc: &mut Document, parent: NodeId, block: u64, cell: &Cell) -> Self {
		let key = cell.key;
		let initial = CellProps {
			key,
			kind: cell.kind,
			prompt: prompt(cell),
			sel: false,
			active: false,
			edit: false,
			run: cell.run,
			in_hid: cell.input_hidden(),
			out_hid: cell.output_hidden(),
			open: cell.kind != CellKind::Code && !cell.rendered,
			raw: None,
			took: cell.took.map(duration),
			tags: cell.tags(),
			heading: None,
			folded: false,
			input: None,
		};
		let root = doc.mount_component::<CellPane>(parent, initial);
		let area = (cell.kind == CellKind::Code).then(|| {
			let outs = slot(doc, root, "nb-outs");
			OutputArea::mount(doc, outs, block, key)
		});
		Self { key, generation: cell.generation, root, code: None, md: None, area }
	}

	/// The `.nb-src` container node inside [`CellPane`].
	fn src(&self, doc: &Document) -> NodeId {
		doc.component_slot::<CellPane>(self.root)
	}

	/// The stdin `<input>` node inside [`CellPane`].
	pub(super) fn stdin_field(&self, doc: &Document) -> Option<NodeId> {
		let row = slot(doc, self.root, "nb-stdin");
		doc.children(row)
			.iter()
			.copied()
			.find(|&node| doc.has_class(node, "nb-stdin-f"))
	}

	/// Mounts the editor (a code cell always has one; markdown and raw
	/// cells while edited).
	fn mount_code(&mut self, doc: &mut Document, block: u64, cell: &Cell, cx: &Cx<'_>) {
		let src = self.src(doc);
		let code = CodeHandle::mount(doc, src, cell.doc.clone(), Layout::Inline);
		let label = match cell.kind {
			CellKind::Code => tr!("blocks.notebook.code_cell"),
			CellKind::Markdown => tr!("blocks.notebook.markdown_cell"),
			CellKind::Raw => tr!("blocks.notebook.raw_cell"),
		};
		doc.set_attr(code.root(), "aria-label", label);
		let numbers = cell.kind == CellKind::Code && cell.numbers.unwrap_or(cx.numbers);
		let wrap = cell.kind != CellKind::Code || cx.wrap;
		{
			let cell_doc = cell.doc.borrow();
			code.with_view(doc, |ui, view| {
				view.set_font(ui, cx.font);
				view.set_line_height(ui, 1.5);
				view.set_tab_width(ui, &cell_doc, 4);
				view.set_range(ui, &cell_doc, 0..cell_doc.text.len());
				view.set_line_numbers(ui, numbers);
				view.set_wrap(
					ui,
					&cell_doc,
					if wrap {
						WrapMode::Word
					} else {
						WrapMode::Never
					},
				);
				view.show(ui, &cell_doc);
			});
		}
		super::wire_code_editor(doc, code, block, self.key);
		self.code = Some(code);
	}

	/// Whether its editor has keyboard focus.
	pub fn editing(&self, doc: &Document) -> bool {
		self
			.code
			.is_some_and(|c| c.view(doc).is_some_and(|v| v.focused(doc)))
	}

	/// Focuses its editor (mounting it for a markdown or raw cell).
	pub fn focus_editor(&mut self, doc: &mut Document, block: u64, cell: &Cell, cx: &Cx<'_>) {
		if self.code.is_none() {
			self.drop_rendered(doc);
			self.mount_code(doc, block, cell, cx);
		}
		if let Some(code) = self.code {
			code.focus(doc);
		}
	}

	/// Drops the rendered markdown (the editor takes its place).
	fn drop_rendered(&mut self, doc: &mut Document) {
		if let Some(md) = self.md.take() {
			doc.remove(md.root);
		}
	}

	/// Re-renders markdown images that arrived; outputs' too.
	pub fn refresh_images(&mut self, doc: &mut Document) {
		if let Some(md) = &mut self.md {
			md.refresh_images(doc);
		}
		if let Some(area) = &mut self.area {
			area.refresh_images(doc);
		}
	}

	/// The page scrolled: long editors and outputs fill what shows.
	pub fn page_scrolled(&mut self, doc: &mut Document, cell: &Cell) {
		if let Some(code) = self.code {
			let cell_doc = cell.doc.borrow();
			code.with_view(doc, |ui, view| view.page_scrolled(ui, &cell_doc));
		}
		if let Some(area) = &mut self.area {
			area.page_scrolled(doc);
		}
	}

	/// Brings the cell's DOM up to date with `cell`.
	pub fn sync(&mut self, doc: &mut Document, block: u64, cell: &Cell, cx: &Cx<'_>) {
		let edit_md = cell.kind != CellKind::Code && !cell.rendered;
		// Markdown and raw cells keep their editor while edited; rendered,
		// it goes.
		if cell.kind != CellKind::Code
			&& !edit_md
			&& let Some(code) = self.code.take()
		{
			doc.remove(code.root());
		}
		if let Some(code) = self.code {
			let numbers = cell.kind == CellKind::Code && cell.numbers.unwrap_or(cx.numbers);
			let wrap = cell.kind != CellKind::Code || cx.wrap;
			let cell_doc = cell.doc.borrow();
			code.with_view(doc, |ui, view| {
				view.set_font(ui, cx.font);
				view.set_line_numbers(ui, numbers);
				let mode = if wrap {
					WrapMode::Word
				} else {
					WrapMode::Never
				};
				if view.wrap_mode() != mode {
					view.set_wrap(ui, &cell_doc, mode);
				}
				view.show(ui, &cell_doc);
			});
		} else if cell.kind == CellKind::Code || edit_md {
			self.drop_rendered(doc);
			self.mount_code(doc, block, cell, cx);
		}
		let rendered = (cell.kind == CellKind::Markdown && cell.rendered).then(|| cell.source());
		let raw = (cell.kind == CellKind::Raw && cell.rendered).then(|| cell.source());
		if self.md.as_ref().map(MarkdownHandle::source) != rendered.as_deref() {
			if let Some(source) = rendered {
				let empty = source.trim().is_empty();
				if let Some(md) = &mut self.md {
					md.set_source(doc, &source);
				} else {
					let src = self.src(doc);
					let view = cx.images.wire(
						MarkdownView::default().source(source),
						cx.block,
						cx.dir.to_path_buf(),
						cell.attachments.clone(),
					);
					let md = lightbox::hooked(view).mount(doc, src);
					self.md = Some(md);
				}
				if let Some(md) = &self.md {
					doc.toggle_class(md.root, "nb-placeholder", empty);
					if empty {
						doc.set_text(md.root, &tr!("blocks.notebook.double_click_to_write_markdown"));
					}
				}
			} else if let Some(md) = self.md.take() {
				doc.remove(md.root);
			}
		}
		if let Some(area) = &mut self.area {
			let scroll = match cell.scrolled() {
				Some(true) => output::Scroll::On,
				Some(false) => output::Scroll::Off,
				None if cx.scroll == 0 => output::Scroll::Off,
				None => output::Scroll::Auto(cx.scroll),
			};
			let mut ocx = output::Context {
				block: cx.block,
				dir: cx.dir,
				scroll,
				interactive_html: cx.interactive,
				images: cx.images,
				runtime: cx.runtime,
			};
			area.sync(doc, &cell.outputs, &mut ocx);
		}
		let props = CellProps {
			key: cell.key,
			kind: cell.kind,
			prompt: prompt(cell),
			sel: cx.sel,
			active: cx.active,
			edit: cx.edit,
			run: cell.run,
			in_hid: cell.input_hidden(),
			out_hid: cell.output_hidden(),
			open: edit_md,
			raw,
			took: cell.took.map(duration),
			tags: cell.tags(),
			heading: cell
				.heading()
				.map(|level| (level, cell.heading_collapsed(), cx.hides)),
			folded: cx.folded,
			input: cx.input,
		};
		doc.patch_component::<CellPane>(self.root, props);
	}
}
