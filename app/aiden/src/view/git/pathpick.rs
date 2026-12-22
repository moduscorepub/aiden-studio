//! The path picker: the git forms' and Git preferences' replacement for
//! native file dialogs.
//!
//! A text field with live completion: as the user types, the directory the
//! path points into is listed below the field, filtered by the typed name
//! (case-insensitive prefix; dot-entries only when the prefix starts with
//! `.`), git repositories marked with a branch icon. `~` expands to the home
//! directory and relative paths resolve against it. ↑/↓ move through the
//! list, Tab completes the highlighted entry while there is something to
//! complete (a partly typed name, or a highlight the user moved; a
//! directory gains a trailing `/` so the next level lists at once; else
//! Tab moves focus on), Enter completes it once the user
//! moved the highlight (else it submits the surrounding form), a click
//! completes too.
//!
//! Inline pickers (dialogs) keep the list open under the field, like a
//! small browser; floating pickers (preferences) drop it down while the
//! field has focus. Hosts register the inputs for polling; each input owns
//! its listing, navigation and [`Opts::on_change`] callback.
//!
//! A picker lists where its [`Source`] is: this machine's folders at once,
//! a remote host's through its daemon ([`poll`] shows them as they
//! arrive; `~` is that host's home, and repositories are not marked
//! there).

use std::{
	path::{Path, PathBuf},
	rc::Rc,
};

use aiden_i18n::tr;
use aiden_kit::{
	Completion, CompletionHover, CompletionPointer, CompletionProps, Empty, EmptySize, FieldAction,
	ListboxAction, ListboxReveal, ListboxRow, TextField,
};
use aiden_ui::{Document, Event, EventKind, Key, NodeId, Tag, ui};
use aiden_studio_icons::Icon;

use crate::{browse::Source, daemon::client::Depth, view::Aiden};

/// Most entries listed at once.
const LIMIT: usize = 120;

/// What the picker completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	/// Directories only (open, create, clone into).
	Dir,
	/// Files and the directories leading to them (patches, keys, programs).
	File,
}

/// One listed directory entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
	/// Its file name.
	pub name: String,
	/// A directory (following symlinks).
	pub dir:  bool,
	/// A directory holding a git repository (`.git` inside).
	pub repo: bool,
}

/// The path `text` names: `~` and `~/…` expand to `home`, relative paths
/// resolve against `home` (else the current directory), absolute paths stay.
pub fn expand(text: &str, home: Option<&Path>) -> PathBuf {
	let text = text.trim();
	let base = || home.map_or_else(|| PathBuf::from("."), Path::to_path_buf);
	if text.is_empty() || text == "~" {
		return base();
	}
	if let Some(rest) = text.strip_prefix("~/") {
		return base().join(rest);
	}
	let path = Path::new(text);
	if path.is_absolute() {
		path.to_path_buf()
	} else {
		base().join(path)
	}
}

/// `path` for display, with the home directory shortened to `~`.
pub fn tilde(path: &Path, home: Option<&Path>) -> String {
	if let Some(home) = home
		&& let Ok(rest) = path.strip_prefix(home)
	{
		if rest.is_empty() {
			return String::from("~");
		}
		return format!("~/{}", rest.display());
	}
	path.display().to_string()
}

/// Splits typed `text` into the directory part (through the last `/`) and
/// the name prefix after it; `""` and `"~"` list the home directory.
pub fn split(text: &str) -> (String, String) {
	let text = text.trim_start();
	if text.is_empty() || text == "~" {
		return (String::from("~/"), String::new());
	}
	text.rfind('/').map_or_else(
		|| (String::new(), text.to_owned()),
		|at| (text[..=at].to_owned(), text[at + 1..].to_owned()),
	)
}

/// Whether `dir` holds a git repository.
pub fn is_repo(dir: &Path) -> bool {
	dir.join(".git").exists()
}

/// The entries of `dir` whose names start with `prefix` (case-insensitive):
/// directories (and files for [`Kind::File`]), dot-entries only when
/// `prefix` starts with `.`, directories first, then by name; at most
/// [`LIMIT`].
pub fn list(dir: &Path, prefix: &str, kind: Kind) -> Vec<Entry> {
	let Ok(read) = std::fs::read_dir(dir) else {
		return Vec::new();
	};
	let want = prefix.to_lowercase();
	let hidden = prefix.starts_with('.');
	let mut entries: Vec<Entry> = read
		.filter_map(Result::ok)
		.filter_map(|item| {
			let name = item.file_name().to_string_lossy().into_owned();
			if (!hidden && name.starts_with('.')) || !name.to_lowercase().starts_with(&want) {
				return None;
			}
			let path = item.path();
			// `metadata` follows symlinks, so a linked directory lists as one.
			let dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
			if !dir && kind == Kind::Dir {
				return None;
			}
			Some(Entry { repo: dir && is_repo(&path), name, dir })
		})
		.collect();
	entries.sort_by(|a, b| {
		b.dir
			.cmp(&a.dir)
			.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
	});
	entries.truncate(LIMIT);
	entries
}

/// The completions for typed `text`: [`list`] of the directory it points
/// into, filtered by the name prefix.
pub fn completions(text: &str, kind: Kind, home: Option<&Path>) -> Vec<Entry> {
	let (dir, prefix) = split(text);
	list(&expand(&dir, home), &prefix, kind)
}

/// `text` with its name part replaced by `entry` (directories end in `/`
/// so the next level lists at once).
pub fn complete(text: &str, entry: &Entry) -> String {
	let (dir, _) = split(text);
	format!("{dir}{}{}", entry.name, if entry.dir { "/" } else { "" })
}

/// Called after the user edits or completes a picker's text.
pub type OnChange = Rc<dyn Fn(&mut Aiden, &str)>;

/// A remote listing a picker waits for.
struct Pending {
	/// The listing.
	listing: crate::daemon::client::Listing,
	/// The typed name prefix it filters by.
	prefix:  String,
	/// The entries that arrived so far.
	listed:  Vec<crate::browse::Entry>,
}

/// The host's registration for a mounted picker.
#[derive(Clone, Copy)]
pub struct Picker {
	/// The text input, also the owner of the listing.
	pub input: NodeId,
}

struct Listing {
	root:       NodeId,
	kind:       Kind,
	source:     Source,
	on_change:  OnChange,
	entries:    Vec<Entry>,
	completion: Option<Completion>,
	/// Enter completes only after the user moved the highlight.
	navigated:  bool,
	pending:    Option<Pending>,
}

/// How to mount a picker.
pub struct Opts<'a> {
	/// Initial text.
	pub value:       &'a str,
	/// Placeholder.
	pub placeholder: &'a str,
	/// What completes.
	pub kind:        Kind,
	/// Keep the list open under the field (dialogs) instead of dropping it
	/// down while focused (preferences).
	pub inline:      bool,
	/// Where it lists (the host the path is on).
	pub source:      Source,
	/// Hears edits and completions.
	pub on_change:   OnChange,
}

/// Mounts a picker into `parent` and lists the initial completions.
pub fn mount(app: &mut Aiden, parent: NodeId, opts: &Opts<'_>) -> Picker {
	let doc = &mut app.ui;
	let root = doc.create(Tag::Div);
	doc.append(parent, root);
	let mut field_node = NodeId::default();
	ui!(patch doc, root =>
		<div class="pp" class:inline={opts.inline} class:float={!opts.inline}>
			<div class="pp-field">
				<i:folder/>
				<TextField ref={&mut field_node} value={opts.value} placeholder={opts.placeholder}
					on:action={|doc, node, act| {
						if !matches!(act, FieldAction::Input(_)) {
							return false;
						}
						let field = doc.component_state::<TextField>(node)
							.expect("mounted path picker").field().input;
						crate::view::defer(doc, move |app| input(app, field));
						true
					}}/>
				<span class="pp-git" title={tr!("git.pathpick.a_git_repository")}>
					<i:branch/>{tr!("git.pathpick.git")}
				</span>
			</div>
		</div>
	);
	let field_input = doc
		.component_state::<TextField>(field_node)
		.expect("mounted pathpick field")
		.field()
		.input;
	doc.on(field_input, EventKind::KeyDown, keydown);
	let mut listing = Listing {
		root,
		kind: opts.kind,
		source: opts.source.clone(),
		on_change: Rc::clone(&opts.on_change),
		entries: Vec::new(),
		completion: None,
		navigated: false,
		pending: None,
	};
	fill(doc, field_input, &mut listing);
	doc.set_state(field_input, listing);
	Picker { input: field_input }
}

/// What an empty list says: why the folder could not be listed
/// (`missing`), else why nothing matches `prefix`.
fn empty_note(kind: Kind, prefix: &str, missing: Option<String>) -> String {
	if let Some(missing) = missing {
		missing
	} else if prefix.is_empty() {
		tr!("git.pathpick.empty_folder").into_owned()
	} else if kind == Kind::File {
		tr!("git.pathpick.prefix_is_a_new_file", prefix = aiden_i18n::Arg::display(&prefix))
	} else {
		tr!(
			"git.pathpick.nothing_named_prefix_here_yet",
			prefix = aiden_i18n::Arg::display(&prefix)
		)
	}
}

/// Re-lists `picker`'s completions from its text: at once on this
/// machine, as they arrive from a remote host ([`poll`]).
fn fill(doc: &mut Document, input: NodeId, picker: &mut Listing) {
	let text = doc.input_value(input);
	picker.navigated = false;
	let (dir, prefix) = split(text);
	if let Source::Remote(client) = &picker.source {
		let dir_path = expand(&dir, Some(Path::new("~")));
		let depth = Depth::Children { hidden: prefix.starts_with('.') };
		let listing = client.list_dir(&dir_path.to_string_lossy(), depth, picker.kind == Kind::Dir);
		picker.entries.clear();
		picker.pending = Some(Pending { listing, prefix, listed: Vec::new() });
		render(doc, input, picker, &dir_path.to_string_lossy(), false, "", || {
			tr!("git.pathpick.listing").into_owned()
		});
		return;
	}
	let home = crate::session::home_dir();
	let dir_path = expand(&dir, Some(&home));
	let target = expand(text, Some(&home));
	let repo = target.is_dir() && is_repo(&target);
	let here = tilde(&dir_path, Some(&home));
	let kind = picker.kind;
	picker.entries = list(&dir_path, &prefix, kind);
	picker.pending = None;
	render(doc, input, picker, &here, repo, &prefix, || {
		let missing =
			(!dir_path.is_dir()).then(|| tr!("git.pathpick.value_does_not_exist", value = &here));
		empty_note(kind, &prefix, missing)
	});
}

/// Shows remote listings that finished in the pickers waiting for them.
pub fn poll(app: &mut Aiden) {
	let doc = &mut app.ui;
	for &Picker { input } in app.git.dialog.pickers.iter().chain(&app.prefs.git.pickers) {
		let Some(pending) = doc
			.state_mut::<Listing>(input)
			.and_then(|p| p.pending.as_mut())
		else {
			continue;
		};
		let (more, done) = pending.listing.drain();
		pending.listed.extend(more);
		if !done {
			continue;
		}
		let mut picker = doc.take_state::<Listing>(input).expect("pending picker");
		let pending = picker.pending.take().expect("pending listing");
		let want = pending.prefix.to_lowercase();
		let kind = picker.kind;
		picker.entries.extend(
			pending
				.listed
				.into_iter()
				.filter(|e| e.name().to_lowercase().starts_with(&want))
				.filter(|e| e.dir || kind == Kind::File)
				.map(|e| Entry { name: e.name().to_owned(), dir: e.dir, repo: false }),
		);
		picker.entries.sort_by(|a, b| {
			b.dir
				.cmp(&a.dir)
				.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
		});
		picker.entries.truncate(LIMIT);
		let here = pending.listing.root().unwrap_or_else(|| {
			let (dir, _) = split(doc.input_value(input));
			expand(&dir, Some(Path::new("~"))).display().to_string()
		});
		render(doc, input, &mut picker, &here, false, &pending.prefix, || {
			empty_note(kind, &pending.prefix, pending.listing.error())
		});
		doc.set_state(input, picker);
	}
}

/// The popup retains its completion list across edits. Its listbox owns the
/// selected row and the input's active-descendant relation.
fn render(
	doc: &mut Document,
	input: NodeId,
	picker: &mut Listing,
	here: &str,
	repo: bool,
	prefix: &str,
	note: impl FnOnce() -> String,
) {
	let cut = prefix.chars().count();
	let rows: Vec<_> = picker
		.entries
		.iter()
		.map(|entry| {
			let icon = if entry.repo {
				Icon::Branch
			} else if entry.dir {
				Icon::Folder
			} else {
				Icon::File
			};
			ListboxRow {
				icon: Some(aiden_icons::IconSet::any(icon)),
				label: entry.name.clone(),
				marks: Some((0..cut).collect()),
				detail: if entry.repo {
					tr!("git.pathpick.repository").into_owned()
				} else {
					String::new()
				},
				revision: u64::from(entry.dir),
				..Default::default()
			}
		})
		.collect();
	if rows.is_empty()
		&& let Some(old) = picker.completion.take()
	{
		old.list().set_anchor(doc, None);
	}
	let label = tr!("git.pathpick.paths");
	let mut popup = None;
	ui!(patch doc, picker.root => <div class:repo={repo} class:has={!rows.is_empty()}/>);
	ui!(retain doc, picker.root =>
		<div class="pp-pop">
			<div class="pp-here">{here}</div>
			<div class="pp-list">
				if rows.is_empty() {
					<Empty body={note()} size={EmptySize::Inline}
						skin={aiden_kit::EmptySkin { root: "pp-empty", ..Default::default() }}/>
				} else {
					<Completion ref={&mut popup} props={CompletionProps {
						class: "pp-completion",
						label: &label,
						rows: &rows,
						max_rows: LIMIT,
						pointer: CompletionPointer::KeepFocus,
						hover: CompletionHover::Ignore,
					}} on:action={move |doc, _, action| {
						if let ListboxAction::Activate(i, _) = *action {
							crate::view::defer(doc, move |app| apply(app, input, i));
						}
						true
					}}/>
				}
			</div>
		</div>
	);
	let Some(popup) = popup else { return };
	let completion = *doc
		.component_state::<Completion>(popup)
		.expect("mounted path completions");
	completion.attach_anchor(doc, input);
	completion.select(doc, 0, ListboxReveal::Nearest);
	for (i, row) in completion.list().shown_nodes(doc) {
		let entry = &picker.entries[i];
		ui!(patch doc, row => <div class="pp-item" class:dir={entry.dir} class:repo={entry.repo}/>);
		if entry.dir {
			ui!(retain doc, row => <Icon props={Icon::ChevR}/>);
		}
	}
	picker.completion = Some(completion);
}

/// Re-lists the completions of the picker at `input` (after the host set
/// its text).
pub fn refresh(app: &mut Aiden, input: NodeId) {
	let _span = tracing::trace_span!("git_path_complete").entered();
	let Some(mut picker) = app.ui.take_state::<Listing>(input) else {
		return;
	};
	fill(&mut app.ui, input, &mut picker);
	app.ui.set_state(input, picker);
}

/// The field changed: re-list and tell the host.
fn input(app: &mut Aiden, node: NodeId) {
	refresh(app, node);
	let Some(on_change) = app
		.ui
		.state::<Listing>(node)
		.map(|p| Rc::clone(&p.on_change))
	else {
		return;
	};
	let text = app.ui.input_value(node).to_owned();
	on_change(app, &text);
}

/// Replaces the name part with entry `i` and re-lists.
fn apply(app: &mut Aiden, input: NodeId, i: usize) {
	let Some(picker) = app.ui.state::<Listing>(input) else {
		return;
	};
	let Some(entry) = picker.entries.get(i) else {
		return;
	};
	let text = complete(app.ui.input_value(input), entry);
	let on_change = Rc::clone(&picker.on_change);
	app.ui.set_input_value(input, &text);
	app.ui.focus(input);
	refresh(app, input);
	on_change(app, &text);
}

/// ↑/↓ highlight; Tab completes a partial name or moved highlight (otherwise
/// moves focus on); Enter completes after navigating.
fn keydown(doc: &mut Document, ev: &mut Event) {
	let input = ev.current;
	let Some(picker) = doc.state::<Listing>(input) else {
		return;
	};
	let Some(completion) = picker.completion else {
		return;
	};
	let m = ev.mods;
	let plain = !m.primary && !m.secondary && !m.alt;
	match ev.key {
		Some(Key::Down | Key::Up) => {
			let step = if ev.key == Some(Key::Down) { 1 } else { -1 };
			let sel = completion.step_to(doc, step);
			doc.state_mut::<Listing>(input)
				.expect("mounted picker")
				.navigated = true;
			completion.select(doc, sel, ListboxReveal::Nearest);
		},
		Some(Key::Tab) if plain && !m.shift => {
			let sel = completion.sel(doc);
			if !picker.navigated {
				let value = doc.input_value(input);
				if split(value).1.is_empty() || complete(value, &picker.entries[sel]) == value {
					return;
				}
			}
			crate::view::defer(doc, move |app| apply(app, input, sel));
		},
		Some(Key::Enter) if plain && picker.navigated => {
			let sel = completion.sel(doc);
			crate::view::defer(doc, move |app| apply(app, input, sel));
		},
		_ => return,
	}
	ev.prevent();
	ev.stop();
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};

	use super::{Entry, Kind, complete, completions, expand, list, split, tilde};

	/// A directory tree under the temp dir, removed on drop.
	struct Tree(PathBuf);

	impl Tree {
		/// Creates `dirs` (with `repos` holding a `.git`) and `files`.
		fn new(tag: &str, dirs: &[&str], repos: &[&str], files: &[&str]) -> Self {
			let root = std::env::temp_dir().join(format!("git-pathpick-{tag}-{}", std::process::id()));
			let _ = std::fs::remove_dir_all(&root);
			for dir in dirs.iter().chain(repos) {
				std::fs::create_dir_all(root.join(dir)).unwrap();
			}
			for repo in repos {
				std::fs::create_dir_all(root.join(repo).join(".git")).unwrap();
			}
			for file in files {
				std::fs::write(root.join(file), b"x").unwrap();
			}
			Self(root)
		}
	}

	impl Drop for Tree {
		fn drop(&mut self) {
			let _ = std::fs::remove_dir_all(&self.0);
		}
	}

	/// The names of `entries`.
	fn names(entries: &[Entry]) -> Vec<&str> {
		entries.iter().map(|e| e.name.as_str()).collect()
	}

	#[test]
	fn split_keeps_the_typed_directory_part() {
		assert_eq!(split(""), (String::from("~/"), String::new()));
		assert_eq!(split("~"), (String::from("~/"), String::new()));
		assert_eq!(split("~/wo"), (String::from("~/"), String::from("wo")));
		assert_eq!(split("/usr/lo"), (String::from("/usr/"), String::from("lo")));
		assert_eq!(split("/usr/"), (String::from("/usr/"), String::new()));
		assert_eq!(split("proj"), (String::new(), String::from("proj")));
	}

	#[test]
	fn expand_resolves_tilde_and_relative_paths_against_home() {
		let home = Path::new("/home/ada");
		assert_eq!(expand("~", Some(home)), home);
		assert_eq!(expand("", Some(home)), home);
		assert_eq!(expand("~/src/x", Some(home)), home.join("src/x"));
		assert_eq!(expand("src", Some(home)), home.join("src"));
		assert_eq!(expand("/tmp/a", Some(home)), Path::new("/tmp/a"));
		assert_eq!(tilde(&home.join("src"), Some(home)), "~/src");
		assert_eq!(tilde(home, Some(home)), "~");
		assert_eq!(tilde(Path::new("/tmp"), Some(home)), "/tmp");
	}

	#[test]
	fn lists_matching_directories_first_and_marks_repositories() {
		let tree = Tree::new("list", &["alpha", "Apps", "beta", ".hidden"], &["api"], &[
			"archive.txt",
			"b.txt",
		]);
		let dirs = list(&tree.0, "a", Kind::Dir);
		assert_eq!(
			names(&dirs),
			["alpha", "api", "Apps"],
			"case-insensitive, files excluded, sorted"
		);
		assert!(
			dirs
				.iter()
				.find(|e| e.name == "api")
				.is_some_and(|e| e.repo)
		);
		assert!(dirs.iter().all(|e| e.name == "api" || !e.repo));
		let files = list(&tree.0, "a", Kind::File);
		assert_eq!(
			names(&files),
			["alpha", "api", "Apps", "archive.txt"],
			"directories before files"
		);
		assert!(
			names(&list(&tree.0, "", Kind::Dir))
				.iter()
				.all(|n| !n.starts_with('.')),
			"dot entries hidden"
		);
		assert_eq!(names(&list(&tree.0, ".h", Kind::Dir)), [".hidden"], "shown when asked for");
		assert!(list(&tree.0.join("missing"), "", Kind::Dir).is_empty());
	}

	#[test]
	fn completion_descends_through_typed_paths() {
		let tree = Tree::new(
			"complete",
			&["work/aiden/crates", "work/scratch", "music"],
			&["work/tools"],
			&[],
		);
		let root = tree.0.display().to_string();
		let typed = format!("{root}/wo");
		let found = completions(&typed, Kind::Dir, None);
		assert_eq!(names(&found), ["work"]);
		let next = complete(&typed, &found[0]);
		assert_eq!(next, format!("{root}/work/"));
		let found = completions(&next, Kind::Dir, None);
		assert_eq!(names(&found), ["scratch", "aiden", "tools"]);
		assert!(found[2].repo);
		let home = tree.0.clone();
		let found = completions("~/mu", Kind::Dir, Some(&home));
		assert_eq!(complete("~/mu", &found[0]), "~/music/", "keeps the tilde form");
		let file = Entry { name: String::from("a.patch"), dir: false, repo: false };
		assert_eq!(complete("~/x/a.p", &file), "~/x/a.patch", "files get no slash");
	}
}
