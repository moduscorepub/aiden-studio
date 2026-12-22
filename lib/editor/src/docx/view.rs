//! [`DocxView`]: the file view's Document mode. A document's bytes are imported
//! on a worker ([`crate::doc_import::import`]) and drawn read-only by kit's
//! Markdown renderer in a reading column (`div.ed-docx > .ed-docx-col > .md`);
//! its pictures decode on workers ([`Pictures`]), filling in as they land. When
//! an importer returns a table of contents or attachments, they render above
//! the body (TOC items scroll to heading anchors; attachment buttons emit
//! [`EditorAction::OpenAttachment`]). Links emit [`EditorAction::Open`]; a
//! document that does not read shows why in a card.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use aiden_code::{OpenTarget, work};
use aiden_hash::HashMap;
use aiden_highlight::Fill;
use aiden_icons::Icon;
use aiden_markdown_view::{Builder, Hooks, Images};
use aiden_thread::Wake;
use aiden_ui::{Document, EventKind, Modifiers, NodeId, ui};

use crate::{EditorAction, doc_import::ImportedDoc, pictures::Pictures};

/// A document shown read-only in Document mode (see the module docs).
pub struct DocxView {
	/// `div.ed-docx`: the scroller, focusable.
	root:       NodeId,
	/// `.ed-docx-col`: the reading column.
	col:        NodeId,
	/// The bytes shown (or being read).
	bytes:      Option<Arc<[u8]>>,
	/// The file path/name for importer dispatch.
	name:       String,
	/// The read under way.
	reading:    Option<work::Handle<Result<ImportedDoc, String>>>,
	/// The document's pictures by the source its Markdown names them with.
	media:      HashMap<String, Arc<[u8]>>,
	/// Their decodes, shared with the renderer's image hook.
	pictures:   Rc<RefCell<Pictures>>,
	/// The drawn images still waiting for their pictures.
	images:     Images,
	/// Kit's code highlight cache.
	highlights: Vec<Fill>,
}

impl DocxView {
	/// Mounts an empty view into `parent`; `waker` wakes the window when a
	/// read or a picture lands.
	pub fn mount(ui: &mut Document, parent: NodeId, waker: &Wake) -> Self {
		let mut col = NodeId::default();
		let root = ui!(retain ui, parent =>
			<div class="ed-docx" tabindex="0" role="document" aria-label={aiden_i18n::tr!("data_docx.document")}>
				<div ref={&mut col} class="ed-docx-col"/>
			</div>
		);
		let scroller = root;
		ui.on_event(root, EventKind::Click, move |ui, ev| {
			let Some(href) = ui
				.closest(ev.target, "a[href]")
				.and_then(|a| ui.attr(a, "href")?.text().map(|t| t.into_owned()))
			else {
				return;
			};
			if let Some(slug) = href.strip_prefix('#') {
				ev.stop();
				crate::markup::scroll_to_anchor(ui, scroller, col, slug);
			} else if crate::file::has_scheme(&href) {
				ev.stop();
				ui.emit(scroller, EditorAction::Open {
					target: OpenTarget::Url(href),
					mods:   Modifiers::default(),
				});
			}
		});
		Self {
			root,
			col,
			bytes: None,
			name: String::new(),
			reading: None,
			media: HashMap::default(),
			pictures: Rc::new(RefCell::new(Pictures::new(root, waker.clone(), &mut ui.fonts))),
			images: Images::default(),
			highlights: Vec::new(),
		}
	}

	/// `.ed-docx`.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// Shows the document `bytes` at `name`: imported on a worker via
	/// [`crate::doc_import::import`], drawn by [`Self::tick`] once read. Cheap
	/// when they are the bytes and name already shown.
	pub fn show(&mut self, ui: &mut Document, bytes: &Arc<[u8]>, name: &str, waker: &Wake) {
		if self.bytes.as_ref().is_some_and(|b| Arc::ptr_eq(b, bytes)) && self.name == name {
			return;
		}
		self.clear(ui);
		self.bytes = Some(Arc::clone(bytes));
		name.clone_into(&mut self.name);
		self.reading = Some(work::spawn(
			Read {
				path:   PathBuf::from(name),
				bytes:  Arc::clone(bytes),
				locale: aiden_i18n::active_locale(),
				done:   false,
			},
			waker.clone(),
		));
		ui.add_class(self.root, "loading");
	}

	/// Whether the document is read and drawn, its pictures in place.
	pub const fn settled(&self) -> bool {
		self.reading.is_none() && self.images.is_empty()
	}

	/// Per frame: draws the document once read, answers its pictures from
	/// the package and draws them in as they decode. Returns whether more
	/// is on its way.
	pub fn tick(&mut self, ui: &mut Document) -> bool {
		let mut busy = false;
		if let Some(reading) = &self.reading {
			let mut out = None;
			let done = reading.drain(|read| out = Some(read));
			match out {
				Some(Ok(doc)) => {
					self.reading = None;
					self.draw(ui, doc);
				},
				Some(Err(error)) => {
					self.reading = None;
					self.fail(ui, &error);
				},
				None if done => {
					self.reading = None;
					self.fail(ui, &aiden_i18n::tr!("data_docx.read_stopped"));
				},
				None => busy = true,
			}
		}
		let requests = self.pictures.borrow_mut().take_requests();
		// Answered pictures decode from the next frame on.
		busy |= !requests.is_empty();
		for src in requests {
			let bytes = self
				.media
				.get(&src)
				.cloned()
				.ok_or_else(|| aiden_i18n::tr!("data_docx.picture_missing").into_owned());
			self.pictures.borrow_mut().answer(&src, bytes);
		}
		busy |= self.pictures.borrow_mut().land(ui);
		if !self.pictures.borrow_mut().take_landed().is_empty() {
			self.images.refresh(ui, &self.hooks());
		}
		busy
	}

	/// Frees the pictures' uploads (the host calls it before removing the
	/// view).
	pub fn release(&mut self, ui: &mut Document) {
		self.pictures.borrow_mut().release(ui);
	}

	/// The renderer's hooks: pictures from [`Self::pictures`].
	fn hooks(&self) -> Hooks {
		let pictures = Rc::clone(&self.pictures);
		Hooks {
			on_image: Some(Rc::new(move |_: &mut Document, src: &str| {
				pictures.borrow_mut().picture(src).into()
			})),
			..Hooks::default()
		}
	}

	/// Drops what shows.
	fn clear(&mut self, ui: &mut Document) {
		self.release(ui);
		self.reading = None;
		self.media.clear();
		self.images = Images::default();
		self.highlights.clear();
		patch_col(ui, self.col, self.root, Col::Empty);
		ui.remove_class(self.root, "loading");
		ui.remove_class(self.root, "failed");
	}

	/// Draws the imported document (optional TOC, optional attachments, body).
	fn draw(&mut self, ui: &mut Document, imported: ImportedDoc) {
		let _span = tracing::debug_span!("docx_draw", bytes = imported.markdown.len()).entered();
		ui.remove_class(self.root, "loading");
		self.media = imported.media;
		let scroller = self.root;
		let attachments = imported
			.attachments
			.into_iter()
			.map(|att| {
				let size = crate::human_size(att.bytes.len() as u64);
				(att.name.clone(), size, att.name, att.bytes)
			})
			.collect();
		let (md, nav_list) =
			patch_col(ui, self.col, scroller, Col::Doc { toc: !imported.toc.is_empty(), attachments });
		if !imported.toc.is_empty() {
			ui!(patch ui, nav_list =>
				<div class="ed-docx-toc-list">
					for (i, entry) in imported.toc.into_iter().enumerate(), key = i {
						<button class="ed-docx-toc-item" data-level={entry.level.clamp(1, 6).to_string()}
							on:click={move |ui, _| crate::markup::scroll_to_anchor(ui, scroller, md, &entry.anchor)}>
							{entry.title}
						</button>
					}
				</div>
			);
		}
		let opts = aiden_markdown::Options {
			math: aiden_markdown::Math::Off,
			..aiden_markdown::Options::default()
		};
		let doc = aiden_markdown::parse(&imported.markdown, &opts);
		let hooks = self.hooks();
		let built = Builder::new(ui, &hooks, &mut self.highlights)
			.lazy(true)
			.build(md, &doc);
		self.images = built.images;
	}

	/// Shows why the document could not be read.
	fn fail(&self, ui: &mut Document, why: &str) {
		tracing::warn!(error = why, "cannot read a document");
		ui.remove_class(self.root, "loading");
		ui.add_class(self.root, "failed");
		patch_col(ui, self.col, self.root, Col::Failed(why));
	}
}

/// An attachment button's label, size, file name and bytes.
type Attachment = (String, String, String, Arc<[u8]>);

/// What the reading column shows.
enum Col<'a> {
	/// Nothing: cleared, or a read under way.
	Empty,
	/// An imported document: its TOC frame (when it has one), its
	/// attachments and the body.
	Doc { toc: bool, attachments: Vec<Attachment> },
	/// Why the document could not be read.
	Failed(&'a str),
}

/// Patches `col` (`.ed-docx-col`) to show `shown` from one site, so each
/// state retires the nodes of the one before it; `scroller` receives the
/// attachments' actions. Returns the body (`.md`) and the TOC list, default
/// ids where the state has none.
fn patch_col(ui: &mut Document, col: NodeId, scroller: NodeId, shown: Col<'_>) -> (NodeId, NodeId) {
	let (failed, drawn) = match shown {
		Col::Empty => (None, None),
		Col::Doc { toc, attachments } => (None, Some((toc, attachments))),
		Col::Failed(why) => (Some(why), None),
	};
	let mut md = NodeId::default();
	let mut nav_list = NodeId::default();
	ui!(patch ui, col =>
		<div class="ed-docx-col">
			if let Some(why) = failed {
				<div class="ed-err" role="status">
					<span class="ed-err-ic"><i:doc/></span>
					<div class="ed-err-t">{aiden_i18n::tr!("data_docx.read_failed")}</div>
					<div class="ed-err-s">{why}</div>
				</div>
			}
			if let Some((toc, attachments)) = drawn {
				if toc {
					<nav class="ed-docx-toc" aria-label={aiden_i18n::tr!("data_docx.contents")}>
						<div class="ed-docx-toc-h">{aiden_i18n::tr!("data_docx.contents")}</div>
						<div ref={&mut nav_list} class="ed-docx-toc-list"/>
					</nav>
				}
				if !attachments.is_empty() {
					<div class="ed-docx-att-bar" role="region" aria-label={aiden_i18n::tr!("data_docx.attachments")}>
						<div class="ed-docx-att-h">{aiden_i18n::tr!("data_docx.attachments")}</div>
						<div class="ed-docx-att-list">
							for (i, (label, size, name, bytes)) in attachments.into_iter().enumerate(), key = i {
								<button class="ed-docx-att" on:click={move |ui, _| {
									ui.emit(scroller, EditorAction::OpenAttachment {
										name: name.clone(), bytes: Arc::clone(&bytes),
									});
								}}>
									<i:file class="ed-docx-att-ic"/>
									<span class="ed-docx-att-name">{label}</span>
									<span class="ed-docx-att-size">{size}</span>
								</button>
							}
						</div>
					</div>
				}
				<div ref={&mut md} class="md"/>
			}
		</div>
	);
	(md, nav_list)
}

/// Imports a document on a worker.
struct Read {
	/// File path for importer dispatch.
	path:   PathBuf,
	/// The file's bytes.
	bytes:  Arc<[u8]>,
	/// Locale of the view that started this read.
	locale: aiden_i18n::Locale,
	/// Published.
	done:   bool,
}

impl work::Task for Read {
	type Out = Result<ImportedDoc, String>;

	fn run(&mut self, _budget: &work::Budget, out: &mut Vec<Self::Out>) -> bool {
		if !self.done {
			self.done = true;
			out.push(aiden_i18n::with_locale(self.locale.clone(), || {
				crate::doc_import::import(&self.path, &self.bytes)
			}));
		}
		true
	}
}
