//! Search (files-browse-06 A): the thumb zone's pill becomes the field and
//! rides the keyboard up; scope chips choose the whole root, this folder, or
//! ignored files too (the desktop's Search Ignored Files, made visible).
//! Results are the tree's filter ([`filetree::set_filter`]): each a strong
//! leaf with the hit marked over its dim folder. Return opens the top hit;
//! Cancel puts the folder back as it was.

use aiden_ui::NodeId;

use super::{
	gesture::{self, Target},
	rows::{ListRowProps, RowIcon, RowSub, RowTitle, RowTrail},
};
use crate::{
	filetree,
	view::{
		Aiden,
		touch::{self, Haptic},
	},
};

/// Most results listed.
const SHOWN: usize = 200;

/// Which scope chip in Search was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchChipKind {
	Root,
	Here,
	Ignored,
}

/// Declarative chip entry for Search (`div.fb-chips`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SearchChip {
	pub label: String,
	pub on:    bool,
	pub kind:  SearchChipKind,
}

/// Declarative results model for Search (`div.fb-list`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SearchView {
	Hint(String),
	Results { title: String, count: usize, rows: Vec<ListRowProps> },
}

/// The search in progress.
pub struct Search {
	/// Only under the shown folder.
	here: bool,
}

/// Starts searching: the pill becomes the field, the keyboard rises.
pub fn start(app: &mut Aiden) {
	super::acts::dismiss(app);
	gesture::reset(app);
	app.tree.phone.picked = None;
	app.tree.phone.search = Some(Search { here: false });
	app.render();
	let input = super::search_input_node(app);
	if input != NodeId::default() {
		app.ui.focus(input);
	}
}

/// Cancel: the folder comes back with its scroll.
pub fn cancel(app: &mut Aiden) {
	if app.tree.phone.search.take().is_none() {
		return;
	}
	filetree::set_filter(&mut app.session, "");
	app.ui.blur();
	super::restore_scroll(app);
	app.render();
}

/// Current search query string.
pub(super) fn query(app: &Aiden) -> String {
	app.session
		.files
		.root()
		.and_then(|r| r.filter.as_ref())
		.map_or_default(|f| f.query.clone())
}

/// Updates the active filter query from the search input.
pub(super) fn set_query(app: &mut Aiden, q: &str) {
	filetree::set_filter(&mut app.session, q);
	app.render();
}

/// Builds the scope chips for Search (`All of root`, `In folder`, `Ignored`).
pub(super) fn chips(app: &Aiden) -> Vec<SearchChip> {
	let here = app.tree.phone.search.as_ref().is_some_and(|s| s.here);
	let ignored = app.session.settings.file_tree.search_ignored;
	let root = super::root_name(app);
	let folder = super::leaf(app, &app.tree.phone.dir);
	let at_root = app.tree.phone.dir.is_empty();
	let mut out = Vec::with_capacity(3);
	out.push(SearchChip {
		label: aiden_i18n::tr!(
			"files_companion.files_phone_search.all_of_root",
			root = aiden_i18n::Arg::display(&root)
		),
		on:    !here,
		kind:  SearchChipKind::Root,
	});
	if !at_root {
		out.push(SearchChip {
			label: aiden_i18n::tr!(
				"files_companion.files_phone_search.in_folder",
				folder = aiden_i18n::Arg::display(&folder)
			),
			on:    here,
			kind:  SearchChipKind::Here,
		});
	}
	out.push(SearchChip {
		label: aiden_i18n::tr!("files_companion.files_phone_search.ignored").into_owned(),
		on:    ignored,
		kind:  SearchChipKind::Ignored,
	});
	out
}

/// Applies a scope chip tap.
pub(super) fn pick_chip(app: &mut Aiden, kind: SearchChipKind) {
	touch::haptic(app, Haptic::Selection);
	match kind {
		SearchChipKind::Root => set_here(app, false),
		SearchChipKind::Here => set_here(app, true),
		SearchChipKind::Ignored => {
			let s = &mut app.session.settings.file_tree;
			s.search_ignored = !s.search_ignored;
			app.session.save_settings();
			filetree::rebuild_rows(&mut app.session);
			let q = query(app);
			filetree::set_filter(&mut app.session, &q);
			app.render();
		},
	}
}

/// Searches the folder (`true`) or the whole root.
fn set_here(app: &mut Aiden, here: bool) {
	if let Some(s) = app.tree.phone.search.as_mut() {
		s.here = here;
	}
	app.render();
}

/// The results, best first: (root-relative path, a folder).
fn results(app: &Aiden) -> Vec<(Vec<u8>, bool)> {
	let Some(root) = app.session.files.root() else {
		return Vec::new();
	};
	let Some(f) = root.filter.as_ref().filter(|f| f.answered) else {
		return Vec::new();
	};
	let here = app.tree.phone.search.as_ref().is_some_and(|s| s.here);
	let dir = &app.tree.phone.dir;
	let best = f.sel.cursor().copied();
	let mut out: Vec<(Vec<u8>, bool)> = Vec::new();
	for row in f.flat.rows() {
		let node = row.tail;
		if !f.matched.contains(&node) {
			continue;
		}
		let rel = f.tree.rel(node);
		if here && !(rel.starts_with(dir) && rel.get(dir.len()) == Some(&b'/')) {
			continue;
		}
		let item = (rel, f.tree.kind(node).is_dir());
		if Some(node) == best {
			out.insert(0, item);
		} else {
			out.push(item);
		}
		if out.len() >= SHOWN {
			break;
		}
	}
	out
}

/// Builds the declarative search results view model.
pub(super) fn view(app: &Aiden) -> SearchView {
	let query = app
		.session
		.files
		.root()
		.and_then(|r| r.filter.as_ref())
		.map_or_default(|f| (f.query.clone(), f.done));
	let q = query.0;
	if q.is_empty() {
		return SearchView::Hint(
			aiden_i18n::tr!("files_companion.files_phone_search.type_a_name_or_part_of_a_path")
				.into_owned(),
		);
	}
	let found = results(app);
	if found.is_empty() {
		let text = if query.1 {
			aiden_i18n::tr!(
				"files_companion.files_phone_search.nothing_matches_q",
				q = aiden_i18n::Arg::display(&q)
			)
		} else {
			aiden_i18n::tr!("files_companion.files_phone_search.searching").into_owned()
		};
		return SearchView::Hint(text);
	}
	let open_label = aiden_i18n::tr!("files_companion.files_phone_search.open").into_owned();
	let count = found.len();
	let rows = found
		.into_iter()
		.enumerate()
		.map(|(k, (rel, dir))| {
			let text = String::from_utf8_lossy(&rel).into_owned();
			let (parent, name) = text
				.rsplit_once('/')
				.map_or(("", text.as_str()), |(d, n)| (d, n));
			ListRowProps {
				target:     Target::Entry { rel: rel.clone(), dir },
				aria_label: aiden_i18n::tr!(
					"files_companion.files_phone_search.name_in_parent",
					name = aiden_i18n::Arg::display(&name),
					parent = aiden_i18n::Arg::display(&parent)
				),
				data_name:  None,
				classes:    if k == 0 { vec!["top"] } else { Vec::new() },
				picked:     None,
				icon:       RowIcon::Entry(name.to_owned(), dir, false),
				title:      RowTitle::Marked { name: name.to_owned(), query: q.clone() },
				sub:        RowSub::Text(if parent.is_empty() {
					String::from("./")
				} else {
					format!("{parent}/")
				}),
				trail:      RowTrail {
					kbd: (k == 0).then(|| open_label.clone()),
					..RowTrail::default()
				},
			}
		})
		.collect();
	SearchView::Results {
		title: aiden_i18n::tr!(
			"files_companion.files_phone_search.names_matching_q",
			q = aiden_i18n::Arg::display(&q)
		),
		count,
		rows,
	}
}

/// Return: opens the top hit.
pub(super) fn open_top(app: &mut Aiden) {
	let Some((rel, dir)) = results(app).into_iter().next() else {
		touch::haptic(app, Haptic::Error);
		return;
	};
	gesture::activate(app, &Target::Entry { rel, dir });
}
