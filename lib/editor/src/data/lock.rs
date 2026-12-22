//! A lockfile's packages: what changed since `HEAD`, why each is there,
//! the ones locked at several versions.
//!
//! The left column filters and lists the packages of a scope (All, Since
//! HEAD when the lockfile changed since its last commit, Duplicates,
//! Workspace when it locks several members) with a summary line; the right
//! column details the selected one: its versions (old → new), source and
//! step, the chains from a workspace member that pull it in, what it
//! depends on and what depends on it, and its source and checksum. When the
//! registry may be asked, its description, release notes and the Rust
//! version it needs join in. A member's detail tells the members it uses
//! apart from its other dependencies, how many outside packages it pulls
//! in, and opens its manifest beside. Lockfiles record no features, so
//! none are shown.
//!
//! Parses run off the UI thread; they read the workspace the lockfile is
//! the root of, so `[patch]` and other path packages stop reading as
//! members and pnpm importers carry their package names.

pub(super) mod model;

use std::{
	path::{Path, PathBuf},
	sync::Arc,
	time::Duration,
};

use aiden_data::net::Fetch;
use aiden_deps::{
	Ecosystem,
	lock::{self, Change, Lock},
	registry::{self, Info},
	semver::Jump,
	workspace::Workspace,
};
use aiden_hash::HashMap;
use aiden_i18n::tr;
use aiden_icons::{Icon, IconHandle};
use aiden_thread::Wake;
use aiden_ui::{Document, Event, EventKind, Items, Key, NodeId, ScrollBlock, Tag, ui};

use self::model::{Delta, Entry, Scope};
use super::{
	Net, Show,
	form::{Job, Poll},
	replace_children,
};
use crate::host::{EditorAction, with_state};

/// A list row's height (px).
const ROW: f32 = 28.0;
/// How many chains "Why it's here" shows before "+ N more paths".
const PATHS: usize = 3;
/// How many chains are counted at most.
const MAX_PATHS: usize = 99;
/// How long registry answers stay fresh in the cache.
const REGISTRY_AGE: Duration = Duration::from_hours(1);

/// A parsed lockfile with what `HEAD` had.
struct Parsed {
	/// The packages.
	lock:    Lock,
	/// `HEAD`'s packages, when the file changed since.
	head:    Option<Lock>,
	/// What changed since `HEAD`.
	changes: Vec<Change>,
	/// Names locked at several versions.
	dups:    Vec<Vec<usize>>,
	/// The workspace's `rust-version` (Cargo).
	rust:    Option<String>,
	/// The workspace the lockfile is the root of.
	ws:      Option<Workspace>,
	/// How many members the lock has.
	members: usize,
}

impl Parsed {
	/// Member `p`'s manifest, when its folder is known.
	fn manifest(&self, p: &lock::Package) -> Option<PathBuf> {
		let ws = self.ws.as_ref()?;
		let dir = p.dir.as_deref()?;
		ws.members
			.iter()
			.find(|m| m.dir == dir)
			.map(|m| ws.manifest_of(m))
	}
}

/// A mounted [`LockView`]: the `Copy` handle apps use to reach its state on
/// its `.ed-dl` root node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LockHandle {
	root: NodeId,
}

impl LockHandle {
	/// Wraps an already-mounted `.ed-dl` root node as a [`LockHandle`].
	#[must_use]
	pub const fn from_root(root: NodeId) -> Self {
		Self { root }
	}

	/// The `.ed-dl` root element.
	#[must_use]
	pub const fn root(self) -> NodeId {
		self.root
	}

	/// The package explorer, when mounted and not lent out.
	#[must_use]
	pub fn view(self, doc: &Document) -> Option<&LockView> {
		doc.state::<LockView>(self.root)
	}

	/// Calls `f` with the UI document and package explorer.
	pub fn with<R>(
		self,
		doc: &mut Document,
		f: impl FnOnce(&mut Document, &mut LockView) -> R,
	) -> Option<R> {
		with_state(doc, self.root, f)
	}
}

/// A lockfile's package explorer (see the module docs).
pub struct LockView {
	/// `.ed-dl`.
	root:     NodeId,
	/// The filter field.
	filter:   NodeId,
	/// `.ed-dl-scopes`.
	scopes:   NodeId,
	/// `.ed-dl-sum`.
	summary:  NodeId,
	/// `.ed-dl-list`, the virtual container.
	list:     NodeId,
	/// `.ed-dl-detail`.
	detail:   NodeId,
	/// Wakes the window when background work answers.
	waker:    Wake,
	/// The document version shown.
	seen:     Option<u64>,
	/// The parse out.
	job:      Option<Job<Result<Parsed, String>>>,
	/// The packages.
	data:     Option<Arc<Parsed>>,
	/// Why the lockfile didn't parse.
	error:    Option<String>,
	/// The scope listed.
	scope:    Scope,
	/// The filter.
	query:    String,
	/// The rows listed.
	entries:  Vec<Entry>,
	/// The selected row.
	sel:      Option<usize>,
	/// "+ N more paths" was opened.
	all_why:  bool,
	/// What may be fetched.
	net:      Net,
	/// Registry answers by package (`None`: no answer).
	infos:    HashMap<String, Option<Arc<Info>>>,
	/// Registry fetches out.
	fetching: Vec<(String, Job<Option<Info>>)>,
}

impl LockView {
	/// Mounts the explorer under `parent`; `waker` wakes the window when
	/// off-thread parses and registry answers finish.
	pub fn mount(doc: &mut Document, parent: NodeId, waker: &Wake) -> LockHandle {
		let (mut find, mut filter, mut scopes, mut summary, mut scroll, mut list, mut detail) = (
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
			NodeId::default(),
		);
		let root = ui!(retain doc, parent =>
			<div class="ed-dl" role="region" aria-label={tr!("data_lock.region")}>
				<div class="ed-dl-grid">
					<div class="ed-dl-side">
						<div ref={&mut find} class="ed-dl-find">
							<input ref={&mut filter} class="ed-dl-filter" type="search" autocomplete="off" spellcheck="false"
								aria-label={tr!("data_lock.filter_label")}/>
						</div>
						<div ref={&mut scopes} class="ed-dl-scopes" role="tablist"/>
						<div ref={&mut summary} class="ed-dl-sum"/>
						<div ref={&mut scroll} class="ed-dl-scroll" tabindex="0" role="listbox" aria-label={tr!("data_lock.region")}>
							<div ref={&mut list} class="ed-dl-list"/>
						</div>
					</div>
					<div ref={&mut detail} class="ed-dl-detail"/>
				</div>
			</div>
		);
		let search = IconHandle::mount(Icon::Search, doc, find).root;
		doc.insert_before(find, search, Some(filter));
		doc.on(filter, EventKind::Input, move |doc, _| filtered(doc, root));
		doc.on(filter, EventKind::KeyDown, move |doc, ev| filter_key(doc, root, ev));
		doc.on(scroll, EventKind::KeyDown, move |doc, ev| list_key(doc, root, ev));
		doc.on(detail, EventKind::KeyDown, move |doc, ev| detail_key(doc, root, ev));
		let view = Self {
			root,
			filter,
			scopes,
			summary,
			list,
			detail,
			waker: waker.clone(),
			seen: None,
			job: None,
			data: None,
			error: None,
			scope: Scope::All,
			query: String::new(),
			entries: Vec::new(),
			sel: None,
			all_why: false,
			net: Net::default(),
			infos: HashMap::default(),
			fetching: Vec::new(),
		};
		doc.set_state(root, view);
		LockHandle { root }
	}

	/// The root element.
	pub const fn root(&self) -> NodeId {
		self.root
	}

	/// The `Copy` handle for this view.
	#[must_use]
	pub const fn handle(&self) -> LockHandle {
		LockHandle { root: self.root }
	}

	/// Shows the lockfile `text` at document `version` (its kind by
	/// `show.path`, "Since HEAD" against `show.head`); cheap when `version`
	/// is the one shown.
	pub fn show(&mut self, doc: &mut Document, text: &str, version: u64, show: &Show<'_>) {
		if *show.net != self.net {
			self.net = show.net.clone();
			self.infos.retain(|_, i| i.is_some());
			self.ask_registry();
		}
		if self.seen == Some(version) {
			return;
		}
		self.seen = Some(version);
		let path = Path::new(show.path);
		let name = path
			.file_name()
			.and_then(|n| n.to_str())
			.unwrap_or_default()
			.to_owned();
		let dir = path.parent().map(Path::to_path_buf);
		let text = text.to_owned();
		let head = show
			.head
			.map(|h| h.text(0..h.len()).into_owned())
			.filter(|h| *h != text);
		tracing::debug!(bytes = text.len(), name = name.as_str(), "lockfile read");
		doc.add_class(self.root, "loading");
		self.job = Some(Job::spawn(&self.waker, move || {
			parse(&name, &text, head.as_deref(), dir.as_deref())
		}));
	}

	/// Applies finished parses and registry answers; true when anything
	/// changed.
	pub fn refresh(&mut self, doc: &mut Document) -> bool {
		let parsed = self.took_parse(doc);
		let answered = self.took_infos();
		if answered {
			self.render_detail(doc);
		}
		parsed || answered
	}

	/// Applies a finished parse.
	fn took_parse(&mut self, doc: &mut Document) -> bool {
		let Some(Poll::Done(out)) = self.job.as_ref().map(Job::poll) else {
			return false;
		};
		self.job = None;
		doc.remove_class(self.root, "loading");
		match out {
			Some(Ok(parsed)) => {
				let keep = self.selected_name();
				if self.data.is_none() {
					self.scope = if parsed.head.is_some() && !parsed.changes.is_empty() {
						Scope::Head
					} else {
						Scope::All
					};
				}
				if self.scope == Scope::Workspace && parsed.members < 2 {
					self.scope = Scope::All;
				}
				self.error = None;
				self.data = Some(Arc::new(parsed));
				self.relist(doc, keep.as_deref());
			},
			Some(Err(error)) => {
				self.error = Some(error);
				self.data = None;
				self.relist(doc, None);
			},
			None => {},
		}
		true
	}

	/// Applies registry answers.
	fn took_infos(&mut self) -> bool {
		let before = self.fetching.len();
		let mut i = 0;
		while i < self.fetching.len() {
			if let Poll::Done(info) = self.fetching[i].1.poll() {
				let (name, _) = self.fetching.remove(i);
				self.infos.insert(name, info.flatten().map(Arc::new));
			} else {
				i += 1;
			}
		}
		self.fetching.len() != before
	}

	/// Whether no background work is out.
	pub const fn settled(&self) -> bool {
		self.job.is_none() && self.fetching.is_empty()
	}

	/// Gives the explorer the keyboard.
	pub fn focus(&self, doc: &mut Document) {
		if let Some(scroll) = doc.parent(self.list) {
			doc.focus(scroll);
		}
	}

	/// The selected package (`tokio`): the toolbar's crumb.
	pub fn crumbs(&self) -> Vec<String> {
		self.selected_name().into_iter().collect()
	}

	/// Opens the package filter (⌘F).
	pub fn open_find(&mut self, doc: &mut Document) {
		doc.focus(self.filter);
		doc.select_input(self.filter);
	}

	/// The selected package's name.
	fn selected_name(&self) -> Option<String> {
		let data = self.data.as_ref()?;
		let e = self.entries.get(self.sel?)?;
		Some(e.name(&data.lock, data.head.as_ref()).to_owned())
	}

	/// Lists the scope again, keeping the package named `keep` selected
	/// when it is still listed.
	fn relist(&mut self, doc: &mut Document, keep: Option<&str>) {
		self.render_scopes(doc);
		let Some(data) = self.data.clone() else {
			self.entries.clear();
			self.sel = None;
			self.fill(doc);
			self.render_detail(doc);
			return;
		};
		self.entries = model::entries(
			&data.lock,
			data.head.as_ref(),
			&data.changes,
			&data.dups,
			self.scope,
			&self.query,
		);
		self.sel = keep
			.and_then(|k| {
				self
					.entries
					.iter()
					.position(|e| e.name(&data.lock, data.head.as_ref()) == k)
			})
			// Else the first that isn't a member: members tell no story.
			.or_else(|| {
				self
					.entries
					.iter()
					.position(|e| e.new.is_none_or(|n| !data.lock.packages[n].member))
			})
			.or_else(|| (!self.entries.is_empty()).then_some(0));
		let placeholder = tr!("data_lock.filter", n = data.lock.packages.len());
		doc.set_attr(self.filter, "placeholder", placeholder);
		self.fill(doc);
		self.select(doc, self.sel);
	}

	/// The scope tabs and the summary line.
	fn render_scopes(&self, doc: &mut Document) {
		let root = self.root;
		let Some(data) = self.data.as_ref() else {
			replace_children(doc, self.scopes, |_, _| {});
			replace_children(doc, self.summary, |doc, summary| {
				if let Some(error) = &self.error {
					let s = el(doc, summary, Tag::Span, "bad");
					doc.set_text(s, &tr!("data_lock.failed", error = error.as_str()));
				}
			});
			return;
		};
		let mut tabs = vec![(Scope::All, tr!("data_lock.all"), data.lock.packages.len())];
		if data.head.is_some() {
			tabs.push((Scope::Head, tr!("data_lock.since_head"), data.changes.len()));
		}
		tabs.push((Scope::Dups, tr!("data_lock.duplicates"), data.dups.len()));
		if data.members >= 2 {
			tabs.push((Scope::Workspace, tr!("data_lock.workspace"), data.members));
		}
		replace_children(doc, self.scopes, |doc, scopes| {
			for (scope, label, n) in tabs {
				let b = el(doc, scopes, Tag::Button, "ed-dl-scope tp-press");
				doc.set_attr(b, "type", "button");
				doc.set_attr(b, "role", "tab");
				doc.toggle_class(b, "on", scope == self.scope);
				doc.set_attr(b, "aria-selected", scope == self.scope);
				let l = el(doc, b, Tag::Span, "");
				doc.set_text(l, &label);
				let c = el(doc, b, Tag::Span, "n");
				doc.set_text(c, &n.to_string());
				doc.on(b, EventKind::Click, move |doc, _| {
					with(doc, root, |doc, v| {
						if v.scope != scope {
							let keep = v.selected_name();
							v.scope = scope;
							v.relist(doc, keep.as_deref());
						}
					});
				});
			}
		});
		replace_children(doc, self.summary, |doc, sum| match self.scope {
			Scope::Head => {
				let count = |f: fn(&Change) -> bool| data.changes.iter().filter(|c| f(c)).count();
				let updated = count(|c| matches!(c, Change::Updated(..)));
				let added = count(|c| matches!(c, Change::Added(_)));
				let removed = count(|c| matches!(c, Change::Removed(_)));
				let mut first = true;
				for (n, key, class) in [
					(updated, "data_lock.updated", "up"),
					(added, "data_lock.added", "ok"),
					(removed, "data_lock.removed", "bad"),
				] {
					if n == 0 {
						continue;
					}
					if !first {
						let s = el(doc, sum, Tag::Span, "sep");
						doc.set_text(s, " · ");
					}
					first = false;
					let s = el(doc, sum, Tag::Span, class);
					doc.set_text(s, &tr!(key, n = n));
				}
			},
			Scope::All => {
				let s = el(doc, sum, Tag::Span, "");
				doc.set_text(
					s,
					&tr!("data_lock.summary_all", n = data.lock.packages.len(), members = data.members),
				);
			},
			Scope::Workspace => {
				let s = el(doc, sum, Tag::Span, "");
				let outside = data.lock.packages.len() - data.members;
				doc.set_text(s, &tr!("data_lock.summary_members", n = data.members, outside = outside));
			},
			Scope::Dups => {
				let s = el(doc, sum, Tag::Span, "");
				doc.set_text(s, &tr!("data_lock.summary_dups", n = data.dups.len()));
			},
		});
	}

	/// Remounts the list's rows.
	fn fill(&self, doc: &mut Document) {
		doc.take_items(self.list);
		doc.clear_items(self.list);
		let show_empty = self.entries.is_empty() && self.data.is_some();
		replace_children(doc, self.list, |doc, list| {
			if show_empty {
				let e = el(doc, list, Tag::Div, "ed-dl-empty");
				doc.set_text(e, &tr!("data_lock.empty"));
			}
		});
		let zoom = doc.zoom_of(self.list);
		let rev = self.seen.unwrap_or(0) ^ (self.scope as u64) << 48;
		doc.sync_items(
			self.list,
			aiden_ui::ItemSelection::Widget,
			(0..self.entries.len()).map(|i| (i as u64, rev)),
			|_, _| zoom.window(ROW),
		);
		let root = self.root;
		doc.set_items(self.list, Items {
			mount:   Box::new(move |doc, i| mount_row(doc, root, i)),
			unmount: Box::new(|doc, _, node| doc.remove(node)),
		});
	}

	/// Builds list row `i` (detached).
	fn row(&self, doc: &mut Document, i: usize) -> NodeId {
		let row = doc.create(Tag::Div);
		doc.add_class(row, "ed-dl-row");
		doc.set_attr(row, "role", "option");
		let (Some(data), Some(e)) = (&self.data, self.entries.get(i)) else {
			return row;
		};
		doc.toggle_class(row, "sel", self.sel == Some(i));
		let root = self.root;
		doc.on(row, EventKind::Click, move |doc, _| {
			with(doc, root, |doc, v| {
				v.select(doc, Some(i));
				v.focus(doc);
			});
		});
		let glyph = el(doc, row, Tag::Span, "ed-dl-glyph");
		match e.delta {
			Delta::Up => {
				IconHandle::mount(Icon::ArrowUp, doc, glyph);
			},
			Delta::Down => {
				IconHandle::mount(Icon::ArrowDown, doc, glyph);
			},
			Delta::Added => {
				IconHandle::mount(Icon::Plus, doc, glyph);
			},
			Delta::Removed => {
				IconHandle::mount(Icon::Minus, doc, glyph);
			},
			Delta::Same => {},
		}
		doc.add_class(row, match e.delta {
			Delta::Up | Delta::Down => "up",
			Delta::Added => "added",
			Delta::Removed => "removed",
			Delta::Same => "same",
		});
		let new = e.new.map(|n| &data.lock.packages[n]);
		let old = e
			.old
			.and_then(|o| data.head.as_ref().map(|h| &h.packages[o]));
		let name = el(doc, row, Tag::Span, "ed-dl-name");
		doc.set_text(name, e.name(&data.lock, data.head.as_ref()));
		if new.is_some_and(|p| p.member) {
			doc.add_class(name, "member");
		}
		if self.scope == Scope::Workspace
			&& let Some(p) = new
			&& let Some(dir) = p
				.dir
				.as_deref()
				.and_then(|d| model::folder_hint(&p.name, d))
		{
			doc.add_class(row, "dir");
			let f = el(doc, row, Tag::Span, "ed-dl-dir");
			doc.set_text(f, dir);
			doc.set_attr(f, "title", dir.to_owned());
		}
		let vers = el(doc, row, Tag::Span, "ed-dl-vers mono");
		match (old, new) {
			(Some(o), Some(n)) => {
				let a = el(doc, vers, Tag::Span, "old");
				doc.set_text(a, &o.version);
				IconHandle::mount(Icon::ArrowRight, doc, vers);
				let b = el(doc, vers, Tag::Span, "new");
				doc.set_text(b, &n.version);
			},
			(Some(p), None) | (None, Some(p)) => doc.set_text(vers, &p.version),
			(None, None) => {},
		}
		row
	}

	/// Selects row `i`, marking it and showing its detail.
	fn select(&mut self, doc: &mut Document, i: Option<usize>) {
		let old = self.sel;
		self.sel = i.filter(|&i| i < self.entries.len());
		if old != self.sel {
			self.all_why = false;
		}
		if let Some(el) = old.and_then(|i| doc.item_element(self.list, i)) {
			doc.remove_class(el, "sel");
		}
		if let Some(i) = self.sel {
			if let Some(el) = doc.item_element(self.list, i) {
				doc.add_class(el, "sel");
			}
			doc.reveal_item(self.list, i, ScrollBlock::Nearest);
		}
		self.ask_registry();
		self.render_detail(doc);
	}

	/// The selected package: its lock, its index there, and the other
	/// side of an update.
	fn current(&self) -> Option<(&Lock, usize, Option<&str>, &Entry)> {
		let data = self.data.as_deref()?;
		let e = self.entries.get(self.sel?)?;
		match (e.new, e.old) {
			(Some(n), o) => Some((
				&data.lock,
				n,
				o.and_then(|o| Some(data.head.as_ref()?.packages[o].version.as_str())),
				e,
			)),
			(None, Some(o)) => Some((data.head.as_ref()?, o, None, e)),
			(None, None) => None,
		}
	}

	/// Asks the registry about the selected package.
	fn ask_registry(&mut self) {
		let Some(cache) = self.net.cache.clone() else {
			return;
		};
		let Some((lock, pkg, ..)) = self.current() else {
			return;
		};
		let p = &lock.packages[pkg];
		let eco = lock.ecosystem;
		let registry = matches!(
			model::source_label(p.source.as_deref(), p.member, eco).as_str(),
			"crates.io" | "npm"
		);
		let name = p.name.clone();
		if !registry
			|| self.infos.contains_key(&name)
			|| self.fetching.iter().any(|(n, _)| *n == name)
		{
			return;
		}
		let (online, n) = (self.net.online, name.clone());
		let job = Job::spawn(&self.waker, move || {
			let fetch = Fetch { cache: &cache, max_age: REGISTRY_AGE, online };
			registry::info(eco, &n, fetch)
				.map_err(|e| tracing::debug!(%e, package = n.as_str(), "registry unanswered"))
				.ok()
		});
		self.fetching.push((name, job));
	}

	/// The selected package's detail.
	fn render_detail(&self, doc: &mut Document) {
		let root = self.root;
		replace_children(doc, self.detail, |doc, d| {
			let Some((lock, pkg, from, entry)) = self.current() else {
				if self.data.is_some() || self.error.is_some() {
					return;
				}
				let s = el(doc, d, Tag::Div, "ed-dl-wait");
				doc.set_text(s, &tr!("data_lock.reading"));
				return;
			};
			let data = self.data.as_deref();
			let p = &lock.packages[pkg];
			let info = self.infos.get(&p.name).and_then(Option::as_ref);
			// Head: name, versions, chips, release notes.
			let head = el(doc, d, Tag::Div, "ed-dl-dhead");
			let title = el(doc, head, Tag::H2, "ed-dl-title");
			doc.set_text(title, &p.name);
			let vers = el(doc, head, Tag::Span, "ed-dl-dvers mono");
			if let Some(from) = from {
				let a = el(doc, vers, Tag::Span, "old");
				doc.set_text(a, from);
				IconHandle::mount(Icon::ArrowRight, doc, vers);
			}
			let b = el(doc, vers, Tag::Span, "new");
			doc.set_text(b, &p.version);
			let chip = el(doc, head, Tag::Span, "ed-dl-chip");
			doc.set_text(chip, &model::source_label(p.source.as_deref(), p.member, lock.ecosystem));
			match entry.delta {
				Delta::Up | Delta::Down => {
					let step = from.and_then(|f| model::step(f, &p.version));
					let label = match (entry.delta, step) {
						(Delta::Down, _) => Some(tr!("data_lock.downgrade")),
						(_, Some(Jump::Major)) => Some(tr!("data_form.jump_major")),
						(_, Some(Jump::Minor)) => Some(tr!("data_form.jump_minor")),
						(_, Some(Jump::Patch)) => Some(tr!("data_form.jump_patch")),
						_ => None,
					};
					if let Some(label) = label {
						let c = el(doc, head, Tag::Span, "ed-dl-chip step");
						doc.toggle_class(
							c,
							"major",
							step == Some(Jump::Major) || entry.delta == Delta::Down,
						);
						doc.set_text(c, &label);
					}
				},
				Delta::Added => {
					let c = el(doc, head, Tag::Span, "ed-dl-chip added");
					doc.set_text(c, &tr!("data_lock.added_chip"));
				},
				Delta::Removed => {
					let c = el(doc, head, Tag::Span, "ed-dl-chip removed");
					doc.set_text(c, &tr!("data_lock.removed_chip"));
				},
				Delta::Same => {},
			}
			el(doc, head, Tag::Span, "ed-dl-gap");
			let manifest = data.filter(|_| p.member).and_then(|d| d.manifest(p));
			if let Some(open) = manifest.clone() {
				let file = open
					.file_name()
					.map_or_else(String::new, |f| f.to_string_lossy().into_owned());
				let b = button(doc, head, "ed-dl-notes", move |doc| {
					doc.emit(root, EditorAction::OpenBeside { path: open.clone(), key: Vec::new() });
				});
				doc.set_attr(b, "title", tr!("data_just.open_beside"));
				IconHandle::mount(Icon::Split, doc, b);
				let l = el(doc, b, Tag::Span, "");
				doc.set_text(l, &tr!("data_lock.open_manifest", file = file.as_str()));
			}
			let notes = info.and_then(|i| i.notes(&aiden_deps::semver::Version::parse(&p.version)?));
			if let Some(url) = notes {
				let b = button(doc, head, "ed-dl-notes", move |doc| {
					doc.emit(root, EditorAction::OpenUrl(url.clone()));
				});
				let l = el(doc, b, Tag::Span, "");
				doc.set_text(l, &tr!("data_lock.release_notes"));
				IconHandle::mount(Icon::ArrowDiag, doc, b);
			}
			if let Some(desc) = info.and_then(|i| i.description.as_deref()) {
				let p = el(doc, d, Tag::P, "ed-dl-desc");
				doc.set_text(p, desc);
			} else if p.member {
				let line = el(doc, d, Tag::P, "ed-dl-desc");
				doc.set_text(line, &tr!("data_lock.pulls_in", n = model::pulls_in(lock, pkg)));
			}
			// Why it's here.
			if !p.member {
				let total = lock.why(pkg, MAX_PATHS);
				let sec =
					section(doc, d, &tr!("data_lock.why"), &tr!("data_lock.paths", n = total.len()));
				let shown = if self.all_why {
					total.len()
				} else {
					PATHS.min(total.len())
				};
				for chain in &total[..shown] {
					let line = el(doc, sec, Tag::Div, "ed-dl-chain");
					for (i, &step) in chain.iter().enumerate() {
						if i > 0 {
							IconHandle::mount(Icon::ArrowRight, doc, line);
						}
						let q = &lock.packages[step];
						let c = self.jump_chip(doc, line, &q.name);
						doc.toggle_class(c, "member", q.member);
						doc.toggle_class(c, "here", step == pkg);
					}
				}
				if total.len() > shown {
					let more = total.len() - shown;
					let b = button(doc, sec, "ed-dl-more", move |doc| {
						with(doc, root, |doc, v| {
							v.all_why = true;
							v.render_detail(doc);
						});
					});
					doc.set_text(b, &tr!("data_lock.more_paths", n = more));
				}
			}
			// Depends on (a member's fellow members apart), Required by.
			let names = |ids: &[usize]| -> Vec<String> {
				let mut v: Vec<String> = ids.iter().map(|&i| lock.packages[i].name.clone()).collect();
				v.sort();
				v.dedup();
				v
			};
			let users = lock.dependents(pkg);
			let several = lock.packages.iter().filter(|q| q.member).count() >= 2;
			if p.member && several {
				let (members, others) = model::member_deps(lock, pkg);
				let n = members.len().to_string();
				let sec = section(doc, d, &tr!("data_lock.workspace_deps"), &n);
				self.chips(doc, sec, lock, &members);
				let others = names(&others);
				let sec = section(doc, d, &tr!("data_lock.other_deps"), &others.len().to_string());
				self.links(doc, sec, &others);
				let sec = section(doc, d, &tr!("data_lock.required_by"), &users.len().to_string());
				self.chips(doc, sec, lock, &users);
			} else {
				let deps = names(&p.deps);
				let users = names(&users);
				for (title, list) in
					[(tr!("data_lock.depends_on"), deps), (tr!("data_lock.required_by"), users)]
				{
					let sec = section(doc, d, &title, &list.len().to_string());
					self.links(doc, sec, &list);
				}
			}
			// Facts.
			let needs = info
				.and_then(|i| {
					i.releases
						.iter()
						.find(|r| r.version.to_string() == p.version)
				})
				.and_then(|r| r.rust_version.clone());
			if p.source.is_none() && p.checksum.is_none() && needs.is_none() && manifest.is_none() {
				return;
			}
			let facts = el(doc, d, Tag::Div, "ed-dl-facts");
			let fact = |doc: &mut Document, label: &str, value: &str, title: &str| {
				let k = el(doc, facts, Tag::Span, "k");
				doc.set_text(k, label);
				let v = el(doc, facts, Tag::Span, "v");
				doc.set_text(v, value);
				doc.set_attr(v, "title", title.to_owned());
				v
			};
			if let Some(path) = &manifest {
				let ws_root = data.and_then(|d| d.ws.as_ref()).map(|ws| ws.root.as_path());
				let shown = ws_root
					.and_then(|r| path.strip_prefix(r).ok())
					.unwrap_or(path)
					.to_string_lossy();
				fact(doc, &tr!("data_lock.manifest"), &shown, &path.to_string_lossy());
			}
			if let Some(s) = &p.source {
				fact(doc, &tr!("data_lock.source"), &model::middle(s, 64), s);
			}
			if let Some(c) = &p.checksum {
				let v = fact(doc, &tr!("data_lock.checksum"), &model::middle(c, 27), c);
				doc.add_class(v, "mono");
			}
			if let Some(need) = needs {
				let have = data.and_then(|d| d.rust.clone());
				let line = match have
					.as_deref()
					.and_then(|h| Some((h, model::fits(&need, h)?)))
				{
					Some((h, true)) => tr!("data_lock.fits", need = need.as_str(), have = h),
					Some((h, false)) => tr!("data_lock.too_new", need = need.as_str(), have = h),
					None => tr!("data_lock.needs_rust", need = need.as_str()),
				};
				fact(doc, &tr!("data_lock.needs"), &line, "");
			}
		});
	}

	/// Packages `ids` of `lock` as chips that select them, members marked
	/// ("Nothing" for none).
	fn chips(&self, doc: &mut Document, sec: NodeId, lock: &Lock, ids: &[usize]) {
		let line = el(doc, sec, Tag::Div, "ed-dl-chips");
		if ids.is_empty() {
			let s = el(doc, line, Tag::Span, "none");
			doc.set_text(s, &tr!("data_lock.nothing"));
		}
		for &i in ids {
			let q = &lock.packages[i];
			let c = self.jump_chip(doc, line, &q.name);
			doc.toggle_class(c, "member", q.member);
		}
	}

	/// Package names as a ` · `-separated line of links that select them
	/// ("Nothing" for none).
	fn links(&self, doc: &mut Document, sec: NodeId, names: &[String]) {
		let line = el(doc, sec, Tag::Div, "ed-dl-names");
		if names.is_empty() {
			let s = el(doc, line, Tag::Span, "none");
			doc.set_text(s, &tr!("data_lock.nothing"));
		}
		for (i, n) in names.iter().enumerate() {
			if i > 0 {
				let s = el(doc, line, Tag::Span, "sep");
				doc.set_text(s, " · ");
			}
			let b = self.jump_link(doc, line, n);
			doc.add_class(b, "ed-dl-link");
		}
	}

	/// A chip naming package `name` that selects it.
	fn jump_chip(&self, doc: &mut Document, parent: NodeId, name: &str) -> NodeId {
		let b = self.jump_link(doc, parent, name);
		doc.add_class(b, "ed-dl-pchip");
		b
	}

	/// A button naming package `name` that selects it (in All when this
	/// scope doesn't list it).
	fn jump_link(&self, doc: &mut Document, parent: NodeId, name: &str) -> NodeId {
		let root = self.root;
		let target = name.to_owned();
		let b = button(doc, parent, "", move |doc| {
			with(doc, root, |doc, v| v.go_to(doc, &target));
		});
		doc.set_text(b, name);
		b
	}

	/// Selects package `name`, switching to All when needed.
	fn go_to(&mut self, doc: &mut Document, name: &str) {
		let Some(data) = self.data.clone() else {
			return;
		};
		let found = |v: &Self| {
			v.entries
				.iter()
				.position(|e| e.name(&data.lock, data.head.as_ref()) == name)
		};
		if found(self).is_none() {
			self.scope = Scope::All;
			self.query.clear();
			doc.set_input_value(self.filter, "");
			self.relist(doc, Some(name));
		}
		let i = found(self);
		self.select(doc, i);
	}
}

/// Reads lockfile `text` named `name` and, when given, `HEAD`'s `head`,
/// both fitted to the workspace `dir` (the lockfile's folder) is the root
/// of; the workspace's Rust version comes from the `Cargo.toml` in `dir`.
fn parse(name: &str, text: &str, head: Option<&str>, dir: Option<&Path>) -> Result<Parsed, String> {
	let mut lock = Lock::parse(name, text).map_err(|e| e.to_string())?;
	let mut head = head.and_then(|h| Lock::parse(name, h).ok());
	let ws = dir
		.and_then(|dir| match lock.ecosystem {
			Ecosystem::Cargo => Workspace::cargo(dir),
			Ecosystem::Npm => Workspace::npm(dir),
		})
		.filter(|ws| Some(ws.root.as_path()) == dir);
	if let Some(ws) = &ws {
		lock.fit(ws);
		if let Some(head) = &mut head {
			head.fit(ws);
		}
	}
	let members = lock.packages.iter().filter(|p| p.member).count();
	let changes = head
		.as_ref()
		.map_or_else(Vec::new, |h| lock::diff(h, &lock));
	let dups = lock.duplicates();
	let rust = (lock.ecosystem == Ecosystem::Cargo)
		.then(|| {
			let text = std::fs::read_to_string(dir?.join("Cargo.toml")).ok()?;
			let m = aiden_deps::cargo::Manifest::parse(&text).ok()?;
			match m.package.map(|p| p.rust_version) {
				Some(aiden_deps::cargo::Field::Set(v)) => Some(v),
				_ => m
					.workspace?
					.package
					.into_iter()
					.find(|(k, _)| k == "rust-version")
					.map(|(_, v)| v),
			}
		})
		.flatten();
	Ok(Parsed { lock, head, changes, dups, rust, ws, members })
}

/// An element of `tag` with `class` appended to `parent`.
fn el(doc: &mut Document, parent: NodeId, tag: Tag, class: &str) -> NodeId {
	let node = doc.create(tag);
	for c in class.split_whitespace() {
		doc.add_class(node, c);
	}
	doc.append(parent, node);
	node
}

/// A button of `class` running `f` on a click.
fn button(
	doc: &mut Document,
	parent: NodeId,
	class: &str,
	f: impl Fn(&mut Document) + 'static,
) -> NodeId {
	let b = el(doc, parent, Tag::Button, class);
	doc.add_class(b, "tp-press");
	doc.set_attr(b, "type", "button");
	doc.on(b, EventKind::Click, move |doc, ev| {
		ev.stop();
		f(doc);
	});
	b
}

/// A detail section headed `title` with `aside` on the right.
fn section(doc: &mut Document, parent: NodeId, title: &str, aside: &str) -> NodeId {
	let sec = el(doc, parent, Tag::Section, "ed-dl-sec");
	let head = el(doc, sec, Tag::Div, "ed-dl-sec-head");
	let t = el(doc, head, Tag::H3, "");
	doc.set_text(t, title);
	let a = el(doc, head, Tag::Span, "aside");
	doc.set_text(a, aside);
	sec
}

/// The explorer at `root` with its UI, if mounted.
fn with<R>(
	doc: &mut Document,
	root: NodeId,
	f: impl FnOnce(&mut Document, &mut LockView) -> R,
) -> Option<R> {
	with_state(doc, root, f)
}

/// Mounts list row `i` of explorer `root` (the virtual container's builder).
fn mount_row(doc: &mut Document, root: NodeId, i: usize) -> NodeId {
	if let Some(node) = with(doc, root, |doc, lock| lock.row(doc, i)) {
		return node;
	}
	doc.create(Tag::Div)
}

/// The filter changed: the list follows.
fn filtered(doc: &mut Document, root: NodeId) {
	with(doc, root, |doc, v| {
		let query = doc.input_value(v.filter).to_owned();
		if query != v.query {
			let keep = v.selected_name();
			v.query = query;
			v.relist(doc, keep.as_deref());
		}
	});
}

/// The filter's keys: ↓ and ⏎ go to the list, Esc clears it.
fn filter_key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	let handled = match ev.key {
		Some(Key::Down | Key::Enter) => with(doc, root, |doc, v| v.focus(doc)).is_some(),
		Some(Key::Escape) => with(doc, root, |doc, v| {
			doc.set_input_value(v.filter, "");
			if !v.query.is_empty() {
				let keep = v.selected_name();
				v.query.clear();
				v.relist(doc, keep.as_deref());
			}
			v.focus(doc);
		})
		.is_some(),
		_ => false,
	};
	if handled {
		ev.prevent();
		ev.stop();
	}
}

/// The list's keys: ↑↓ Home End move, ⏎ and → go into the detail.
fn list_key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	if ev.mods.primary || ev.mods.alt {
		return;
	}
	let handled = with(doc, root, |doc, v| {
		let n = v.entries.len();
		if n == 0 {
			return false;
		}
		let at = v.sel.unwrap_or(0);
		let next = match ev.key {
			Some(Key::Up) => at.saturating_sub(1),
			Some(Key::Down) => (at + 1).min(n - 1),
			Some(Key::Home) => 0,
			Some(Key::End) => n - 1,
			Some(Key::PageUp) => at.saturating_sub(10),
			Some(Key::PageDown) => (at + 10).min(n - 1),
			Some(Key::Enter | Key::Right) => {
				let first = first_button(doc, v.detail);
				if let Some(b) = first {
					doc.focus(b);
				}
				return first.is_some();
			},
			_ => return false,
		};
		v.select(doc, Some(next));
		true
	})
	.unwrap_or(false);
	if handled {
		ev.prevent();
		ev.stop();
	}
}

/// The detail's keys: ← and Esc go back to the list.
fn detail_key(doc: &mut Document, root: NodeId, ev: &mut Event) {
	if matches!(ev.key, Some(Key::Left | Key::Escape))
		&& with(doc, root, |doc, v| v.focus(doc)).is_some()
	{
		ev.prevent();
		ev.stop();
	}
}

/// The first button under `node`, depth first.
fn first_button(doc: &Document, node: NodeId) -> Option<NodeId> {
	for &c in doc.children(node) {
		if doc.has_class(c, "tp-press") {
			return Some(c);
		}
		if let Some(b) = first_button(doc, c) {
			return Some(b);
		}
	}
	None
}
