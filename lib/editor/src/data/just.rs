//! A justfile as a list of runnable recipes.
//!
//! The head names the file, counts its recipes and shows the settings
//! people check (`shell`, `dotenv-load`, `positional-arguments`), with a
//! filter (⌘F) by name, alias or doc. Recipes list by `[group]`, ungrouped
//! first, private ones folded under one row: each with its run button,
//! parameters, dependencies (chips that select them), attributes, aliases,
//! a quiet one-line body preview, its doc and its last run's state; ⏎ or a
//! click shows the whole body. ▶ or ⌘⏎ runs a recipe in a pane beside;
//! one with required parameters asks for them in a popover (prefilled with
//! literal defaults), a `[confirm]` one asks first. Variables (folded) and
//! imports and modules (opened beside) follow; lines the parser could not
//! read show as quiet error lines while the rest still lists.
//!
//! The text parses on the UI thread once per document version
//! ([`aiden_deps::just`] is cheap): nothing runs in the background.

mod model;

use std::path::{Path, PathBuf};

use aiden_code::Feel;
use aiden_deps::just::{self, Justfile, Recipe};
use aiden_hash::{HashMap, HashSet};
use aiden_i18n::tr;
use aiden_icons::{Icon, IconHandle};
use aiden_thread::Wake;
use aiden_ui::{Document, Event, EventKind, Key, NodeId, ScrollBlock, Tag, ui};

use self::model::{Asks, Layout};
use super::{ScriptState, Show, replace_children};
use crate::host::{EditorAction, with_state};

/// How often a running recipe's elapsed time ticks once past a minute
/// (ms); every second before.
const TICK: f64 = 15_000.0;

/// A row ↑↓ visit.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Sel {
	/// A recipe, by name.
	Recipe(String),
	/// The "N private" row.
	Fold,
	/// The variables' head.
	Vars,
	/// An import or module, by index.
	Import(usize),
}

/// The popover asking before a run.
struct Ask {
	/// The popover.
	el:      NodeId,
	/// One field per parameter (none when it only confirms).
	inputs:  Vec<NodeId>,
	/// The command line it runs.
	preview: NodeId,
}

/// A recipe row's run state element.
struct StateEl {
	name:  String,
	item:  NodeId,
	state: NodeId,
}

/// A mounted [`JustView`]: the `Copy` handle apps use to reach its state on
/// its `.ed-dj` root node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JustHandle {
	root: NodeId,
}

impl JustHandle {
	/// Wraps an already-mounted `.ed-dj` root node as a [`JustHandle`].
	#[must_use]
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// The `.ed-dj` root element.
	#[must_use]
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// The recipe list view, when mounted and not lent out.
	#[must_use]
	pub fn view(self, doc: &Document) -> Option<&JustView> {
		doc.state::<JustView>(self.root)
	}

	/// Calls `f` with the UI document and recipe list view.
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut JustView) -> R,
	) -> Option<R> {
		with_state(doc, self.root, f)
	}
}

/// A justfile's recipe list (see the module docs).
pub struct JustView {
	root:         NodeId,
	/// The head's file name, count and setting chips.
	info:         NodeId,
	/// The filter field.
	filter:       NodeId,
	/// The scrolling list.
	list:         NodeId,
	/// The document version shown, and the path it was shown for.
	version:      Option<u64>,
	path:         String,
	/// The folder recipes run in.
	dir:          PathBuf,
	/// The file's name (`justfile`, `tasks.just`).
	name:         String,
	/// The justfile as read.
	file:         Justfile,
	/// Where each line of its text starts.
	lines:        Vec<usize>,
	/// The filter's text.
	query:        String,
	/// What the filter lets through.
	layout:       Layout,
	sel:          Option<Sel>,
	/// Recipes whose whole body shows.
	open:         HashSet<String>,
	/// Private recipes unfolded.
	private_open: bool,
	/// Variables unfolded.
	vars_open:    bool,
	/// Every selectable row in order (a recipe in several groups more
	/// than once).
	marks:        Vec<(Sel, NodeId)>,
	/// Recipe rows' state elements.
	states:       Vec<StateEl>,
	/// Recipe runs by name.
	scripts:      HashMap<String, ScriptState>,
	/// A tick timer is set.
	ticking:      bool,
	/// The recipe whose run asks first, and its popover once shown.
	asking:       Option<String>,
	ask:          Option<Ask>,
}

impl JustView {
	/// Mounts the recipe list under `parent`.
	pub fn mount(doc: &mut Document, parent: NodeId, waker: &Wake) -> JustHandle {
		let _ = waker;
		let (mut info, mut find, mut filter, mut list) =
			(NodeId::default(), NodeId::default(), NodeId::default(), NodeId::default());
		let root = ui!(retain doc, parent =>
			<div class="ed-dj" tabindex="0" role="region" aria-label={tr!("data_just.region")}>
				<div class="ed-dj-head">
					<div ref={&mut info} class="ed-dj-info"/>
					<div ref={&mut find} class="ed-dj-find">
						<input ref={&mut filter} class="ed-dj-filter" type="search" autocomplete="off" spellcheck="false"
							placeholder={tr!("data_just.filter")} aria-label={tr!("data_just.filter")}/>
					</div>
				</div>
				<div ref={&mut list} class="ed-dj-list" role="list"/>
			</div>
		);
		let search = IconHandle::mount(Icon::Search, doc, find).root;
		doc.insert_before(find, search, Some(filter));
		doc.on(root, EventKind::KeyDown, move |doc, ev| key(doc, root, ev));
		doc.on(filter, EventKind::Input, move |doc, _| filtered(doc, root));
		doc.on(filter, EventKind::KeyDown, move |doc, ev| filter_key(doc, root, ev));
		let view = Self {
			root,
			info,
			filter,
			list,
			version: None,
			path: String::new(),
			dir: PathBuf::new(),
			name: String::new(),
			file: Justfile::default(),
			lines: Vec::new(),
			query: String::new(),
			layout: Layout::default(),
			sel: None,
			open: HashSet::default(),
			private_open: false,
			vars_open: false,
			marks: Vec::new(),
			states: Vec::new(),
			scripts: HashMap::default(),
			ticking: false,
			asking: None,
			ask: None,
		};
		doc.set_state(root, view);
		JustHandle { root }
	}

	/// The root element.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// The `Copy` handle for this view.
	#[must_use]
	pub const fn handle(&self) -> JustHandle {
		JustHandle { root: self.root }
	}

	/// Shows the justfile `text` at document `version`; cheap when `version`
	/// is the one shown.
	pub fn show(&mut self, doc: &mut Document, text: &str, version: u64, show: &Show<'_>) {
		if self.version == Some(version) && self.path == show.path {
			return;
		}
		let _span = tracing::debug_span!("just_parse", bytes = text.len()).entered();
		self.version = Some(version);
		if self.path != show.path {
			show.path.clone_into(&mut self.path);
			let path = Path::new(show.path);
			self.dir = path.parent().map_or_else(PathBuf::new, Path::to_path_buf);
			self.name = path
				.file_name()
				.map_or_else(String::new, |n| n.to_string_lossy().into_owned());
			self.open.clear();
			self.sel = None;
		}
		self.file = Justfile::parse(text);
		self.lines.clear();
		self.lines.push(0);
		self
			.lines
			.extend(text.match_indices('\n').map(|(i, _)| i + 1));
		self.layout = Layout::of(&self.file, &self.query);
		let gone = match &self.sel {
			Some(Sel::Recipe(name)) => self.recipe(name).is_none(),
			Some(Sel::Import(i)) => *i >= self.file.imports.len(),
			Some(Sel::Vars) => self.file.variables.is_empty(),
			Some(Sel::Fold) => self.layout.private.is_empty(),
			None => false,
		};
		if gone {
			self.sel = None;
		}
		if self
			.asking
			.as_ref()
			.is_some_and(|name| self.recipe(name).is_none())
		{
			self.asking = None;
		}
		self.render(doc);
	}

	/// Applies finished background work; true when anything changed.
	pub const fn refresh(&mut self, doc: &mut Document) -> bool {
		let _ = doc;
		false
	}

	/// Whether no background work is out.
	pub const fn settled(&self) -> bool {
		true
	}

	/// Gives the list the keyboard.
	pub fn focus(&self, doc: &mut Document) {
		doc.focus(self.root);
	}

	/// The selected recipe's name: the toolbar's crumb.
	pub fn crumbs(&self) -> Vec<String> {
		match &self.sel {
			Some(Sel::Recipe(name)) => vec![name.clone()],
			_ => Vec::new(),
		}
	}

	/// The selected recipe's byte offset in the text (⌘E to Source).
	pub fn offset(&self) -> Option<usize> {
		match self.sel.as_ref()? {
			Sel::Recipe(name) => self.recipe(name).map(|r| r.span.start),
			Sel::Import(i) => self.file.imports.get(*i).map(|i| i.span.start),
			Sel::Vars => self.file.variables.first().map(|v| v.span.start),
			Sel::Fold => None,
		}
	}

	/// Selects the recipe holding byte `offset` (⌘E from Source).
	pub fn reveal(&mut self, doc: &mut Document, offset: usize) {
		let Some(r) = self
			.file
			.recipes
			.iter()
			.find(|r| r.span.start <= offset && offset <= r.span.end)
		else {
			return;
		};
		let name = r.name.clone();
		let private = r.private();
		let listed = self
			.layout
			.order(true)
			.iter()
			.any(|&i| self.file.recipes[i].name == name);
		if !listed {
			self.query.clear();
			doc.set_input_value(self.filter, "");
			self.layout = Layout::of(&self.file, "");
		}
		self.private_open |= private;
		self.sel = Some(Sel::Recipe(name));
		self.render(doc);
		self.reveal_sel(doc);
	}

	/// Opens the recipe filter (⌘F).
	pub fn open_find(&mut self, doc: &mut Document) {
		doc.focus(self.filter);
		doc.select_input(self.filter);
	}

	/// Shows recipe `name`'s run state.
	pub fn set_script(&mut self, doc: &mut Document, name: &str, state: ScriptState) {
		if self.scripts.get(name) == Some(&state) {
			return;
		}
		self.scripts.insert(name.to_owned(), state);
		self.paint_states(doc);
		self.tick(doc);
	}

	/// Recipe `name`.
	fn recipe(&self, name: &str) -> Option<&Recipe> {
		self.file.recipes.iter().find(|r| r.name == name)
	}

	/// Keeps running recipes' elapsed time ticking while the list shows.
	fn tick(&mut self, doc: &mut Document) {
		let since = self
			.scripts
			.values()
			.filter_map(|s| match s {
				ScriptState::Running { since } => Some(*since),
				_ => None,
			})
			.reduce(f64::max);
		let Some(since) = since else { return };
		if self.ticking {
			return;
		}
		self.ticking = true;
		let every = if doc.now - since < 60_000.0 {
			1000.0
		} else {
			TICK
		};
		let root = self.root;
		doc.after_for(root, every, move |doc| {
			with(doc, root, |doc, j| {
				j.ticking = false;
				if doc.rect(j.root).raw().w > 0.0 {
					j.paint_states(doc);
					j.tick(doc);
				}
			});
		});
	}

	/// Rebuilds the head and the list (an open popover keeps what was
	/// typed).
	fn render(&mut self, doc: &mut Document) {
		let typed = self.ask.take().map(|a| {
			a.inputs
				.iter()
				.map(|&n| doc.input_value(n).to_owned())
				.collect()
		});
		self.render_head(doc);
		self.marks.clear();
		self.states.clear();
		let list_el = self.list;
		replace_children(doc, list_el, |doc, list| {
			self.render_errors(doc, list);
			if self.file.recipes.is_empty() {
				let empty = doc.create(Tag::Div);
				doc.append(list, empty);
				ui!(patch doc, empty => <div class="ed-dj-empty">{tr!("data_just.empty")}</div>);
			} else if self.layout.is_empty() {
				let empty = doc.create(Tag::Div);
				doc.append(list, empty);
				ui!(patch doc, empty => <div class="ed-dj-empty">{tr!("data_just.no_match")}</div>);
			}
			let groups = self.layout.groups.clone();
			for (group, recipes) in &groups {
				let sec = doc.create(Tag::Div);
				doc.append(list, sec);
				ui!(patch doc, sec => <div class="ed-dj-group" role="group"/>);
				if let Some(g) = group {
					let count = recipes.len().to_string();
					let gh = doc.create(Tag::Div);
					doc.append(sec, gh);
					ui!(patch doc, gh =>
						<div class="ed-dj-gh"><span class="ed-dj-gt">{g.clone()}</span><span class="ed-dj-gn">{count}</span></div>
					);
					doc.set_attr(sec, "aria-label", g.clone());
				}
				for &i in recipes {
					self.render_recipe(doc, sec, i);
				}
			}
			if !self.layout.private.is_empty() {
				self.render_private(doc, list);
			}
			if !self.file.variables.is_empty() {
				self.render_vars(doc, list);
			}
			if !self.file.imports.is_empty() {
				self.render_imports(doc, list);
			}
		});
		self.paint_sel(doc);
		self.paint_states(doc);
		self.render_ask(doc, typed);
	}

	/// The head: file name, recipe count, setting chips.
	fn render_head(&self, doc: &mut Document) {
		replace_children(doc, self.info, |doc, info| {
			let count = tr!("data_just.count", count = self.file.recipes.len());
			let file = doc.create(Tag::Span);
			doc.append(info, file);
			let mut name = NodeId::default();
			ui!(patch doc, file =>
				<span class="ed-dj-file"><span ref={&mut name} class="ed-dj-fname">{self.name.clone()}</span></span>
			);
			let ico = IconHandle::mount(Icon::Terminal, doc, file).root;
			doc.insert_before(file, ico, Some(name));
			let count_el = doc.create(Tag::Span);
			doc.append(info, count_el);
			ui!(patch doc, count_el => <span class="ed-dj-count">{count}</span>);
			let settings = &self.file.settings;
			for (i, s) in settings.iter().enumerate() {
				// The last `set` of a name wins.
				if settings[i + 1..].iter().any(|t| t.name == s.name) {
					continue;
				}
				if let Some(label) = s.label() {
					let full = Self::text_of_setting(s);
					let chip = doc.create(Tag::Span);
					doc.append(info, chip);
					ui!(patch doc, chip => <span class="ed-dj-chip mono" title={full}>{label}</span>);
				}
			}
		});
	}

	/// A setting as written, for its chip's tooltip.
	fn text_of_setting(s: &just::Setting) -> String {
		match &s.value {
			Some(v) => format!("set {} := {v}", s.name),
			None => format!("set {}", s.name),
		}
	}

	/// The lines the parser could not read.
	fn render_errors(&self, doc: &mut Document, list: NodeId) {
		if self.file.errors.is_empty() {
			return;
		}
		let box_ = doc.create(Tag::Div);
		doc.append(list, box_);
		ui!(patch doc, box_ => <div class="ed-dj-errs" role="note"/>);
		for (range, why) in &self.file.errors {
			let line = self.line_of(range.start);
			let text = tr!("data_just.error_line", line = line, why = why.as_str());
			let row = doc.create(Tag::Div);
			doc.append(box_, row);
			let mut txt = NodeId::default();
			ui!(patch doc, row => <div class="ed-dj-err"><span ref={&mut txt}>{text}</span></div>);
			let ico = IconHandle::mount(Icon::WarnX, doc, row).root;
			doc.insert_before(row, ico, Some(txt));
		}
	}

	/// The 1-based line number of byte `offset`.
	fn line_of(&self, offset: usize) -> usize {
		self.lines.partition_point(|&start| start <= offset)
	}

	/// One recipe's row under `parent`.
	fn render_recipe(&mut self, doc: &mut Document, parent: NodeId, i: usize) {
		let root = self.root;
		let r = &self.file.recipes[i];
		let name = r.name.clone();
		let open = self.open.contains(&name);
		let has_body = !r.body.is_empty();
		let preview = r.preview().unwrap_or_default();
		let run_label = tr!("data_just.run", name = name.as_str());
		let (n1, n2) = (name.clone(), name.clone());
		let item = doc.create(Tag::Div);
		doc.append(parent, item);
		let (mut line, mut run_btn, mut params, mut tags, mut state) = (
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
		);
		ui!(patch doc, item =>
			<div class="ed-dj-item" class:open={open} class:priv={r.private()} class:documented={r.doc.is_some()} role="listitem">
				<div ref={&mut line} class="ed-dj-row" on:click={move |doc, _| clicked(doc, root, &n1)}>
					<button ref={&mut run_btn} class="ed-dj-run" type="button" aria-label={run_label.clone()} title={run_label}
						on:click={move |doc, ev| {
							ev.stop();
							run(doc, root, &n2);
						}}/>
					<span class="ed-dj-name mono">{name.clone()}</span>
					<span ref={&mut params} class="ed-dj-params"/>
					<span class="ed-dj-prev mono">{preview}</span>
					<span ref={&mut tags} class="ed-dj-tags"/>
					<span ref={&mut state} class="ed-dj-state"/>
				</div>
			</div>
		);
		IconHandle::mount(Icon::Play, doc, run_btn);
		for p in &r.params {
			let label = p.label();
			let param = doc.create(Tag::Span);
			doc.append(params, param);
			ui!(patch doc, param => <span class="ed-dj-param mono" class:req={p.required()}>{label}</span>);
		}
		for (deps, label) in [(&r.deps, tr!("data_just.needs")), (&r.after, tr!("data_just.then"))] {
			if deps.is_empty() {
				continue;
			}
			let group = doc.create(Tag::Span);
			doc.append(tags, group);
			ui!(patch doc, group => <span class="ed-dj-deps"><span class="ed-dj-lbl">{label}</span></span>);
			for d in deps {
				let target = d.name.clone();
				let text = if d.args.is_empty() {
					d.name.clone()
				} else {
					format!("{} {}", d.name, d.args.join(" "))
				};
				let title = tr!("data_just.go", name = d.name.as_str());
				let dep_btn = doc.create(Tag::Button);
				doc.append(group, dep_btn);
				ui!(patch doc, dep_btn =>
					<button class="ed-dj-dep mono" type="button" title={title}
						on:click={move |doc, ev| {
							ev.stop();
							go_to(doc, root, &target);
						}}>{text}</button>
				);
			}
		}
		if let Some(q) = r.confirm() {
			let title =
				q.map_or_else(|| tr!("data_just.confirm_default", name = name.as_str()), str::to_owned);
			let attr = doc.create(Tag::Span);
			doc.append(tags, attr);
			ui!(patch doc, attr => <span class="ed-dj-attr warn" title={title}>{tr!("data_just.confirm")}</span>);
		}
		for os in r.os() {
			let attr = doc.create(Tag::Span);
			doc.append(tags, attr);
			ui!(patch doc, attr => <span class="ed-dj-attr">{os_label(os)}</span>);
		}
		for a in &r.attributes {
			if matches!(a.name.as_str(), "group" | "private" | "doc" | "confirm")
				|| r.os().contains(&a.name.as_str())
			{
				continue;
			}
			let text = if a.args.is_empty() {
				a.name.clone()
			} else {
				format!("{}({})", a.name, a.args.join(", "))
			};
			let attr = doc.create(Tag::Span);
			doc.append(tags, attr);
			ui!(patch doc, attr => <span class="ed-dj-attr">{text}</span>);
		}
		for alias in &r.aliases {
			let text = tr!("data_just.alias", name = alias.as_str());
			let alias_el = doc.create(Tag::Span);
			doc.append(tags, alias_el);
			ui!(patch doc, alias_el => <span class="ed-dj-alias mono">{text}</span>);
		}
		if let Some(d) = &r.doc {
			let doc_el = doc.create(Tag::Div);
			doc.append(item, doc_el);
			ui!(patch doc, doc_el => <div class="ed-dj-doc">{d.clone()}</div>);
		}
		if open && has_body {
			let body = doc.create(Tag::Div);
			doc.append(item, body);
			ui!(patch doc, body => <div class="ed-dj-body mono"/>);
			for l in &r.body {
				let l = if l.is_empty() {
					" ".to_owned()
				} else {
					l.clone()
				};
				let line_el = doc.create(Tag::Div);
				doc.append(body, line_el);
				ui!(patch doc, line_el => <div class="ed-dj-bl">{l}</div>);
			}
		}
		if has_body {
			doc.set_attr(line, "aria-expanded", if open { "true" } else { "false" });
		}
		self.marks.push((Sel::Recipe(name.clone()), item));
		self.states.push(StateEl { name, item, state });
	}

	/// The "N private" row and, unfolded, the private recipes.
	fn render_private(&mut self, doc: &mut Document, list: NodeId) {
		let root = self.root;
		let open = self.private_open || !self.query.is_empty();
		let label = tr!("data_just.private", count = self.layout.private.len());
		let sec = doc.create(Tag::Div);
		doc.append(list, sec);
		ui!(patch doc, sec => <div class="ed-dj-group ed-dj-privs" role="group"/>);
		let head = doc.create(Tag::Div);
		doc.append(sec, head);
		let mut chev = NodeId::default();
		ui!(patch doc, head =>
			<div class="ed-dj-fold" class:open={open} role="button"
				on:click={move |doc, _| {
					fold(doc, root, Sel::Fold, None);
				}}>
				<span ref={&mut chev} class="ed-dj-chev"/>
				<span>{label}</span>
			</div>
		);
		IconHandle::mount(Icon::ChevR, doc, chev);
		doc.set_attr(head, "aria-expanded", if open { "true" } else { "false" });
		self.marks.push((Sel::Fold, head));
		if open {
			for i in self.layout.private.clone() {
				self.render_recipe(doc, sec, i);
			}
		}
	}

	/// The variables: a head, unfolded `name := value` rows.
	fn render_vars(&mut self, doc: &mut Document, list: NodeId) {
		let root = self.root;
		let open = self.vars_open;
		let count = self.file.variables.len().to_string();
		let sec = doc.create(Tag::Div);
		doc.append(list, sec);
		ui!(patch doc, sec => <div class="ed-dj-sec"/>);
		let head = doc.create(Tag::Div);
		doc.append(sec, head);
		let mut chev = NodeId::default();
		ui!(patch doc, head =>
			<div class="ed-dj-sh ed-dj-fold" class:open={open} role="button"
				on:click={move |doc, _| {
					fold(doc, root, Sel::Vars, None);
				}}>
				<span ref={&mut chev} class="ed-dj-chev"/>
				<span class="ed-dj-st">{tr!("data_just.variables")}</span>
				<span class="ed-dj-gn">{count}</span>
			</div>
		);
		IconHandle::mount(Icon::ChevR, doc, chev);
		doc.set_attr(head, "aria-expanded", if open { "true" } else { "false" });
		self.marks.push((Sel::Vars, head));
		if !open {
			return;
		}
		for v in &self.file.variables {
			let row = doc.create(Tag::Div);
			doc.append(sec, row);
			ui!(patch doc, row =>
				<div class="ed-dj-var mono">
					<span class="ed-dj-vn">{v.name.clone()}</span>
					<span class="ed-dj-op">{":="}</span>
					<span class="ed-dj-vv" title={v.value.clone()}>{one_line(&v.value)}</span>
				</div>
			);
			if v.export {
				let attr = doc.create(Tag::Span);
				doc.append(row, attr);
				ui!(patch doc, attr => <span class="ed-dj-attr">{tr!("data_just.export")}</span>);
			}
		}
	}

	/// The imports and modules, each opening beside.
	fn render_imports(&mut self, doc: &mut Document, list: NodeId) {
		let root = self.root;
		let sec = doc.create(Tag::Div);
		doc.append(list, sec);
		ui!(patch doc, sec => <div class="ed-dj-sec"/>);
		let sh = doc.create(Tag::Div);
		doc.append(sec, sh);
		ui!(patch doc, sh => <div class="ed-dj-sh"><span class="ed-dj-st">{tr!("data_just.imports")}</span></div>);
		for (i, imp) in self.file.imports.iter().enumerate() {
			let q = if imp.optional { "?" } else { "" };
			let text = match (&imp.module, &imp.path) {
				(Some(m), Some(p)) => format!("mod{q} {m} '{p}'"),
				(Some(m), None) => format!("mod{q} {m}"),
				(None, p) => format!("import{q} '{}'", p.as_deref().unwrap_or("")),
			};
			let open_label = tr!("data_just.open_beside");
			let row = doc.create(Tag::Div);
			doc.append(sec, row);
			let (mut it, mut extra, mut open) =
				(NodeId::default(), NodeId::default(), NodeId::default());
			ui!(patch doc, row =>
				<div class="ed-dj-imp" role="button" on:click={move |doc, _| open_import(doc, root, i)}>
					<span ref={&mut it} class="ed-dj-it mono">{text}</span>
					<span ref={&mut extra} class="ed-dj-tags"/>
					<span ref={&mut open} class="ed-dj-open" title={open_label.clone()} aria-label={open_label}/>
				</div>
			);
			let file_ico = IconHandle::mount(Icon::FileCode, doc, row).root;
			doc.insert_before(row, file_ico, Some(it));
			IconHandle::mount(Icon::Split, doc, open);
			if imp.optional {
				let attr = doc.create(Tag::Span);
				doc.append(extra, attr);
				ui!(patch doc, attr => <span class="ed-dj-attr">{tr!("data_just.optional")}</span>);
			}
			if let Some(d) = &imp.doc {
				let idoc = doc.create(Tag::Span);
				doc.append(extra, idoc);
				ui!(patch doc, idoc => <span class="ed-dj-idoc">{d.clone()}</span>);
			}
			self.marks.push((Sel::Import(i), row));
		}
	}

	/// Marks the selected row.
	fn paint_sel(&self, doc: &mut Document) {
		for (sel, node) in &self.marks {
			doc.toggle_class(*node, "sel", Some(sel) == self.sel.as_ref());
		}
	}

	/// Writes every recipe row's run state.
	fn paint_states(&self, doc: &mut Document) {
		let now = doc.now;
		for s in &self.states {
			let state = self
				.scripts
				.get(&s.name)
				.copied()
				.unwrap_or(ScriptState::Idle);
			doc.toggle_class(s.item, "running", matches!(state, ScriptState::Running { .. }));
			doc.toggle_class(s.state, "ok", matches!(state, ScriptState::Passed { .. }));
			doc.toggle_class(s.state, "bad", matches!(state, ScriptState::Failed { .. }));
			doc.toggle_class(s.state, "live", matches!(state, ScriptState::Running { .. }));
			let text = match state {
				ScriptState::Idle => String::new(),
				ScriptState::Running { since } => tr!("data_just.running", time = short(now - since)),
				ScriptState::Passed { elapsed } => tr!("data_just.passed", time = short(elapsed)),
				ScriptState::Failed { elapsed } => tr!("data_just.failed", time = short(elapsed)),
			};
			doc.set_text(s.state, &text);
		}
	}

	/// Scrolls the selected row into view.
	fn reveal_sel(&self, doc: &mut Document) {
		if let Some((_, node)) = self
			.marks
			.iter()
			.find(|(s, _)| Some(s) == self.sel.as_ref())
		{
			doc.scroll_into_view(*node, ScrollBlock::Nearest);
		}
	}

	/// Moves the selection to `sel`.
	fn set_sel(&mut self, doc: &mut Document, sel: Option<Sel>) {
		if self.sel != sel {
			self.sel = sel;
			self.paint_sel(doc);
		}
	}

	/// The popover asking before a run, under its recipe's row; `typed`:
	/// what its fields held before the list was rebuilt.
	fn render_ask(&mut self, doc: &mut Document, typed: Option<Vec<String>>) {
		let Some(name) = self.asking.clone() else {
			return;
		};
		let sel = Sel::Recipe(name.clone());
		let (Some(item), Some(r)) =
			(self.marks.iter().find(|(s, _)| *s == sel).map(|(_, n)| *n), self.recipe(&name).cloned())
		else {
			// Its row went (filtered out, private folded): so does the ask.
			self.asking = None;
			return;
		};
		let root = self.root;
		let asks = Asks::of(&r);
		let pop = doc.create(Tag::Div);
		doc.append(item, pop);
		let (mut fields, mut preview, mut go) =
			(NodeId::default(), NodeId::default(), NodeId::default());
		ui!(patch doc, pop =>
			<div class="ed-dj-ask" role="dialog" aria-label={tr!("data_just.run", name = name.as_str())}
				on:keydown={move |doc, ev| ask_key(doc, root, ev)}
				on:click={|_, ev| ev.stop()}>
				<div ref={&mut fields} class="ed-dj-fields"/>
				<div class="ed-dj-ask-foot">
					<span ref={&mut preview} class="ed-dj-cmd mono"/>
					<button class="btn sm" type="button" on:click={move |doc, _| cancel(doc, root)}>
						{tr!("data_just.cancel")}
					</button>
					<button ref={&mut go} class="btn sm accent" type="button" on:click={move |doc, _| submit(doc, root)}>
						{tr!("data_just.ask_run")}
					</button>
				</div>
			</div>
		);
		if let Some(q) = r.confirm() {
			let q =
				q.map_or_else(|| tr!("data_just.confirm_default", name = name.as_str()), str::to_owned);
			let q_el = doc.create(Tag::Div);
			doc.append(fields, q_el);
			ui!(patch doc, q_el => <div class="ed-dj-q">{q}</div>);
		}
		let mut inputs = Vec::new();
		if asks.args {
			for p in &r.params {
				let label = p.label();
				let placeholder = match (&p.default, p.default_value()) {
					(Some(d), None) => d.clone(),
					_ if p.variadic.is_some() => tr!("data_just.values").into_owned(),
					_ => String::new(),
				};
				let f = doc.create(Tag::Label);
				doc.append(fields, f);
				let mut input = NodeId::default();
				ui!(patch doc, f =>
					<label class="ed-dj-field">
						<span class="ed-dj-fl mono">{label.clone()}</span>
						<input ref={&mut input} class="ed-dj-in mono" type="text" autocomplete="off" spellcheck="false"
							placeholder={placeholder} aria-label={label}
							on:input={move |doc, _| asked(doc, root)}/>
					</label>
				);
				let value = typed
					.as_ref()
					.and_then(|t| t.get(inputs.len()).cloned())
					.unwrap_or_else(|| model::prefill(p));
				doc.set_input_value(input, &value);
				inputs.push(input);
			}
		}
		let first = inputs.first().copied().unwrap_or(go);
		self.ask = Some(Ask { el: pop, inputs, preview });
		self.paint_ask(doc);
		if typed.is_none() {
			doc.focus(first);
			doc.scroll_into_view(pop, ScrollBlock::Nearest);
		}
	}

	/// The fields' values.
	fn ask_values(&self, doc: &Document) -> Vec<String> {
		self.ask.as_ref().map_or_else(Vec::new, |a| {
			a.inputs
				.iter()
				.map(|&n| doc.input_value(n).to_owned())
				.collect()
		})
	}

	/// What the popover would run: the command, or the field missing.
	fn ask_command(&self, doc: &Document) -> Option<Result<String, usize>> {
		let a = self.ask.as_ref()?;
		let r = self.recipe(self.asking.as_deref()?)?;
		let args = if a.inputs.is_empty() {
			Ok(Vec::new())
		} else {
			model::args_for(&r.params, &self.ask_values(doc))
		};
		Some(args.map(|args| just::command_in(&self.name, &r.name, &args)))
	}

	/// Writes the popover's command line and marks no field.
	fn paint_ask(&self, doc: &mut Document) {
		let (Some(a), Some(name)) = (&self.ask, &self.asking) else {
			return;
		};
		let text = match self.ask_command(doc) {
			Some(Ok(cmd)) => cmd,
			_ => format!("{} …", just::command_in(&self.name, name, &[])),
		};
		doc.set_text(a.preview, &text);
		for &n in &a.inputs {
			doc.remove_class(n, "bad");
		}
	}

	/// Closes the popover.
	fn close_ask(&mut self, doc: &mut Document) {
		self.asking = None;
		if let Some(a) = self.ask.take() {
			doc.remove(a.el);
		}
	}
}

/// Runs `f` on the mounted recipe list at `root`.
fn with<R>(
	doc: &mut Document,
	root: NodeId,
	f: impl FnOnce(&mut Document, &mut JustView) -> R,
) -> Option<R> {
	with_state(doc, root, f)
}

/// The list's keys (the filter and the popover handle their own).
fn key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	let Some(key) = ev.key else { return };
	let mods = ev.mods;
	let handled = match key.lowercase() {
		Key::Up | Key::Down if !mods.primary && !mods.alt => {
			step(doc, root, if key == Key::Up { -1 } else { 1 });
			true
		},
		Key::Home | Key::End => {
			step(
				doc,
				root,
				if key == Key::Home {
					isize::MIN
				} else {
					isize::MAX
				},
			);
			true
		},
		Key::Right | Key::Left if !mods.primary => {
			let sel = with(doc, root, |_, j| j.sel.clone()).flatten();
			sel.is_some_and(|sel| fold(doc, root, sel, Some(key == Key::Right)))
		},
		Key::Enter if mods.primary => {
			let sel = with(doc, root, |_, j| j.sel.clone()).flatten();
			match sel {
				Some(Sel::Recipe(name)) => {
					run(doc, root, &name);
					true
				},
				_ => false,
			}
		},
		Key::Enter => {
			let sel = with(doc, root, |_, j| j.sel.clone()).flatten();
			match sel {
				Some(Sel::Import(i)) => {
					open_import(doc, root, i);
					true
				},
				Some(sel) => fold(doc, root, sel, None),
				None => false,
			}
		},
		Key::Escape => with(doc, root, |doc, j| {
			if j.query.is_empty() {
				let had = j.sel.is_some();
				j.set_sel(doc, None);
				had
			} else {
				doc.set_input_value(j.filter, "");
				j.query.clear();
				j.layout = Layout::of(&j.file, "");
				j.render(doc);
				true
			}
		})
		.unwrap_or(false),
		_ => false,
	};
	if handled {
		ev.prevent();
		ev.stop();
	}
}

/// Moves the selection by `by` rows (`isize::MIN`/`MAX`: to the ends).
fn step(doc: &mut Document, root: NodeId, by: isize) {
	let moved = with(doc, root, |doc, j| {
		let mut order: Vec<Sel> = Vec::new();
		for (s, _) in &j.marks {
			if !order.contains(s) {
				order.push(s.clone());
			}
		}
		if order.is_empty() {
			return false;
		}
		let at = j
			.sel
			.as_ref()
			.and_then(|s| order.iter().position(|o| o == s));
		let last = order.len() as isize - 1;
		let next = match (at, by) {
			(_, isize::MIN) => 0,
			(_, isize::MAX) => last,
			(None, b) if b > 0 => 0,
			(None, _) => last,
			(Some(i), b) => (i as isize + b).clamp(0, last),
		};
		let sel = order[next as usize].clone();
		let moved = j.sel.as_ref() != Some(&sel);
		j.set_sel(doc, Some(sel));
		j.reveal_sel(doc);
		moved
	});
	if moved == Some(true) {
		doc.emit(root, EditorAction::Feel(Feel::Selection));
	}
}

/// Unfolds (`Some(true)`), folds (`Some(false)`) or toggles (`None`)
/// `sel`: a recipe's body, the private recipes, the variables. False when
/// there is nothing to fold.
fn fold(doc: &mut Document, root: NodeId, sel: Sel, to: Option<bool>) -> bool {
	with(doc, root, |doc, j| {
		let was = match &sel {
			Sel::Recipe(name) => {
				if j.recipe(name).is_none_or(|r| r.body.is_empty()) {
					return false;
				}
				j.open.contains(name)
			},
			Sel::Fold => j.private_open,
			Sel::Vars => j.vars_open,
			Sel::Import(_) => return false,
		};
		let now = to.unwrap_or(!was);
		if now == was {
			return false;
		}
		match &sel {
			Sel::Recipe(name) if now => {
				j.open.insert(name.clone());
			},
			Sel::Recipe(name) => {
				j.open.remove(name);
			},
			Sel::Fold => j.private_open = now,
			Sel::Vars => j.vars_open = now,
			Sel::Import(_) => {},
		}
		j.sel = Some(sel);
		j.render(doc);
		j.reveal_sel(doc);
		true
	})
	.unwrap_or(false)
}

/// A click on a recipe's row: selects it and shows or hides its body.
fn clicked(doc: &mut Document, root: NodeId, name: &str) {
	let sel = Sel::Recipe(name.to_owned());
	if !fold(doc, root, sel.clone(), None) {
		with(doc, root, |doc, j| j.set_sel(doc, Some(sel)));
	}
	with(doc, root, |doc, j| j.focus(doc));
}

/// A dependency chip: selects recipe `name` (unfolding the private ones
/// when it is one, clearing a filter that hides it).
fn go_to(doc: &mut Document, root: NodeId, name: &str) {
	let found = with(doc, root, |doc, j| {
		let Some(r) = j.file.recipe(name) else {
			return false;
		};
		let offset = r.span.start;
		j.reveal(doc, offset);
		j.focus(doc);
		true
	});
	if found == Some(true) {
		doc.emit(root, EditorAction::Feel(Feel::Selection));
	}
}

/// Runs recipe `name`: at once, or through the popover when it asks for
/// arguments or confirmation.
fn run(doc: &mut Document, root: NodeId, name: &str) {
	let Some(asks) = with(doc, root, |_, j| j.recipe(name).map(Asks::of)).flatten() else {
		return;
	};
	if asks.nothing() {
		start(doc, root, name, &[]);
		return;
	}
	with(doc, root, |doc, j| {
		j.close_ask(doc);
		j.sel = Some(Sel::Recipe(name.to_owned()));
		j.paint_sel(doc);
		j.asking = Some(name.to_owned());
		j.render_ask(doc, None);
	});
}

/// Starts recipe `name` with `args` in a pane beside.
fn start(doc: &mut Document, root: NodeId, name: &str, args: &[String]) {
	let Some((command, cwd)) =
		with(doc, root, |_, j| (just::command_in(&j.name, name, args), j.dir.clone()))
	else {
		return;
	};
	tracing::debug!(recipe = name, command = command.as_str(), "recipe run");
	doc.emit(root, EditorAction::RunScript { script: name.to_owned(), command, cwd });
	doc.emit(root, EditorAction::Feel(Feel::Light));
}

/// The popover's ⏎: runs with the fields' arguments, or points at the
/// field still missing one.
fn submit(doc: &mut Document, root: NodeId) {
	let Some(out) = with(doc, root, |doc, j| {
		let name = j.asking.clone()?;
		match j.ask_command(doc)? {
			Ok(_) => {
				let r = j.recipe(&name)?;
				let inputs = !j.ask.as_ref()?.inputs.is_empty();
				let args = if inputs {
					model::args_for(&r.params, &j.ask_values(doc)).ok()?
				} else {
					Vec::new()
				};
				j.close_ask(doc);
				j.focus(doc);
				Some(Ok((name, args)))
			},
			Err(i) => {
				let input = *j.ask.as_ref()?.inputs.get(i)?;
				doc.add_class(input, "bad");
				doc.focus(input);
				Some(Err(()))
			},
		}
	})
	.flatten() else {
		return;
	};
	match out {
		Ok((name, args)) => start(doc, root, &name, &args),
		Err(()) => {
			doc.emit(root, EditorAction::Feel(Feel::Error));
		},
	}
}

/// Closes the popover without running.
fn cancel(doc: &mut Document, root: NodeId) {
	with(doc, root, |doc, j| {
		j.close_ask(doc);
		j.focus(doc);
	});
}

/// The popover's keys: ⏎ runs, Esc closes.
fn ask_key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	match ev.key {
		Some(Key::Enter) => submit(doc, root),
		Some(Key::Escape) => cancel(doc, root),
		_ => return,
	}
	ev.prevent();
	ev.stop();
}

/// A field of the popover changed.
fn asked(doc: &mut Document, root: NodeId) {
	with(doc, root, |doc, j| j.paint_ask(doc));
}

/// The filter changed.
fn filtered(doc: &mut Document, root: NodeId) {
	with(doc, root, |doc, j| {
		let query = doc.input_value(j.filter).to_owned();
		if query == j.query {
			return;
		}
		j.query = query;
		j.layout = Layout::of(&j.file, &j.query);
		let order = j.layout.order(true);
		let keep = matches!(&j.sel, Some(Sel::Recipe(n)) if order.iter().any(|&i| j.file.recipes[i].name == *n));
		if !keep {
			j.sel = order
				.first()
				.map(|&i| Sel::Recipe(j.file.recipes[i].name.clone()));
		}
		j.render(doc);
	});
}

/// The filter's keys: ↓ and ⏎ go to the list, ⌘⏎ runs the first hit, Esc
/// clears it.
fn filter_key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	let handled = match ev.key {
		Some(Key::Enter) if ev.mods.primary => {
			let sel = with(doc, root, |_, j| j.sel.clone()).flatten();
			if let Some(Sel::Recipe(name)) = sel {
				run(doc, root, &name);
			}
			true
		},
		Some(Key::Down | Key::Enter) => with(doc, root, |doc, j| {
			j.focus(doc);
			j.reveal_sel(doc);
		})
		.is_some(),
		Some(Key::Escape) => with(doc, root, |doc, j| {
			doc.set_input_value(j.filter, "");
			j.query.clear();
			j.layout = Layout::of(&j.file, "");
			j.render(doc);
			j.focus(doc);
		})
		.is_some(),
		_ => false,
	};
	if handled {
		ev.prevent();
		ev.stop();
	}
}

/// Opens import `i` beside.
fn open_import(doc: &mut Document, root: NodeId, i: usize) {
	let Some(path) = with(doc, root, |doc, j| {
		j.set_sel(doc, Some(Sel::Import(i)));
		j.file
			.imports
			.get(i)
			.and_then(|imp| model::resolve(&j.dir, imp))
	})
	.flatten() else {
		doc.emit(root, EditorAction::Feel(Feel::Error));
		return;
	};
	doc.emit(root, EditorAction::OpenBeside { path, key: Vec::new() });
}

/// A value on one line: line breaks as `⏎`.
fn one_line(s: &str) -> String {
	s.split('\n').map(str::trim).collect::<Vec<_>>().join(" ⏎ ")
}

/// The system an OS attribute names.
fn os_label(os: &str) -> String {
	match os {
		"linux" => "Linux",
		"macos" => "macOS",
		"windows" => "Windows",
		"unix" => "Unix",
		"openbsd" => "OpenBSD",
		"freebsd" => "FreeBSD",
		other => other,
	}
	.to_owned()
}

/// Elapsed time as a row shows it: `12s`, `4m`, `2h`, `3d`.
fn short(ms: f64) -> String {
	let s = (ms.max(0.0) / 1000.0) as u64;
	if s < 60 {
		tr!("data_just.secs", n = s)
	} else if s < 3600 {
		tr!("data_just.mins", n = s / 60)
	} else if s < 86_400 {
		tr!("data_just.hours", n = s / 3600)
	} else {
		tr!("data_just.days", n = s / 86_400)
	}
}
