//! Fullscreen blocks: a block that has its tab to itself.
//!
//! Fullscreen is something a block of any kind can be, not a kind of its
//! own: a Workplane is ([`super::workplane`]), and so is a plugin block
//! whose manifest declares `fullscreen` ([`super::PluginPane::fullscreen`]).
//! Such a block is its tab's only block: the tab's split tree is that one
//! leaf and nothing floats over it ([`Tab::holds_only`]). It never splits,
//! floats, parks or moves in with other blocks, and no block moves in with
//! it: what would open beside it, over it or in its place gets a tab of
//! its own, as the block itself does wherever it is asked to open. Every
//! placement asks [`Session::indivisible`] of the pane it would put a block
//! beside. Its tab is a tab like any other (named, colored, reordered,
//! moved to another session, closed), and a glimpse shows over it as over
//! any tab. What a kind lays out inside its tab is its own business: the
//! sheets on a Workplane are no blocks beside it.
//!
//! A structure made elsewhere may break the rule (an older Aiden's edit,
//! another window's merged with this one's, a glimpse holding work that a
//! restart brings back floating): a window holds each block to it as it
//! adopts one ([`Session::settle_fullscreen`]).

use super::{Pane, Session, Tab, hosts};
use crate::layout::{self, Node, Removed};

impl Pane {
	/// Whether it has its tab to itself: a Workplane, or a plugin block
	/// declared fullscreen.
	pub fn is_fullscreen(&self) -> bool {
		self.is_workplane() || self.plugin.as_ref().is_some_and(|p| p.fullscreen)
	}
}

impl Tab {
	/// Whether pane `pane` is its only block: its split tree's one leaf,
	/// with nothing floating over it. A glimpse is a look over the tab, not
	/// one of its blocks, and neither are the sheets on a Workplane.
	pub fn holds_only(&self, pane: u64) -> bool {
		self.root == Node::Leaf(pane) && self.pips.is_empty()
	}

	/// Leaves block `block` alone in the tab, which stays its own (name,
	/// color, ceilings, sheets), and returns tab `id` of the tab's other
	/// blocks, their splits kept: those that floated over `block` float
	/// over the leaf that took its area over, or, `block` having been the
	/// only leaf, the front one lands as the new tab's pane and the others
	/// float over that. `None` when it has no other block.
	fn part(&mut self, block: u64, id: u64) -> Option<Self> {
		let mut pips = std::mem::take(&mut self.pips);
		pips.retain(|p| p.pane != block);
		let mut tree = std::mem::replace(&mut self.root, Node::Leaf(block));
		let focus = self.focus;
		if !self.on_plane(focus) {
			self.focus = block;
		}
		self.zoomed = false;
		let root = if tree.contains(block) {
			let heir = tree.heir(block);
			match layout::on_leaf_removed(&mut pips, block, heir) {
				Removed::Land(front) => Node::Leaf(front),
				Removed::Nothing | Removed::Rebound => {
					if !tree.remove(block) {
						return None;
					}
					tree
				},
			}
		} else {
			// It floated over the others' tree.
			tree
		};
		let first = *root.leaves().first()?;
		let rest = Self { root, pips, ..Self::alone(id, self.space, first) };
		let focus = if rest.holds(focus) { focus } else { first };
		Some(Self { focus, ..rest })
	}
}

impl Session {
	/// Whether pane `id` is a block that has its tab to itself
	/// ([`Pane::is_fullscreen`]): nothing splits it, floats over it or
	/// takes its place, and it goes nowhere but with its tab. Placements
	/// ask it of the pane they would put a block beside, and of the block
	/// they place.
	pub fn indivisible(&self, id: u64) -> bool {
		self.pane(id).is_some_and(Pane::is_fullscreen)
	}

	/// Holds host `host`'s adopted structure to the rule: every fullscreen
	/// block gets its tab to itself. One parked comes back in a tab of its
	/// own, last in its deck's session. One sharing its tab keeps the tab,
	/// and the tab's other blocks go together into a new tab right after it
	/// ([`Tab::part`]).
	pub(super) fn settle_fullscreen(&mut self, host: hosts::HostId) {
		let blocks: Vec<u64> = self
			.panes
			.iter()
			.filter(|p| p.is_fullscreen() && hosts::host_of(p.id) == host)
			.map(|p| p.id)
			.collect();
		for block in blocks {
			if let Some(space) = self.parked_in(block) {
				tracing::debug!(id = block, "parked fullscreen block back in a tab of its own");
				self.unpark(block);
				let id = self.id_on(host);
				self.push_tab(Tab::alone(id, space, block));
				continue;
			}
			let Some(at) = self.tab_of(block) else {
				continue;
			};
			if self.tabs[at].holds_only(block) {
				continue;
			}
			let id = self.id_on(host);
			let Some(rest) = self.tabs[at].part(block, id) else {
				continue;
			};
			tracing::debug!(id = block, tab = id, "blocks sharing a fullscreen block's tab parted");
			self
				.plugin
				.events
				.push(crate::plugins::Event::TabCreated { tab: id });
			self.tabs.insert(at + 1, rest);
			if self.nav.active > at {
				self.nav.active += 1;
			}
		}
	}

	/// Checks the fullscreen invariant: each fullscreen block is in no
	/// deck, and the only block of the tab holding it.
	#[cfg(debug_assertions)]
	pub(super) fn check_fullscreen(&self) {
		for pane in self.panes.iter().filter(|p| p.is_fullscreen()) {
			debug_assert!(!self.parked(pane.id), "fullscreen block {} is parked", pane.id);
			if let Some(at) = self.tab_of(pane.id) {
				debug_assert!(
					self.tabs[at].holds_only(pane.id),
					"fullscreen block {} shares its tab",
					pane.id
				);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::*;
	use crate::{
		layout::{Axis, Corner, Dir, Pip, Place},
		session::{
			Arrange, Launch, PluginPane, Rest, TabGroup,
			attach::Structure,
			file::{FileRef, Open, Where},
			pip,
		},
		settings::{BlockKind, NewBlocks, Settings},
	};

	/// A plugin block declared fullscreen.
	fn dashboard() -> PluginPane {
		PluginPane {
			kind:       String::from("ops.dashboard"),
			args:       Vec::new(),
			title:      String::from("Dashboard"),
			icon:       String::from("box"),
			fullscreen: true,
		}
	}

	/// Makes the focused block of `s`, alone in its tab, a fullscreen
	/// plugin block; returns it.
	fn fullscreen(s: &mut Session) -> u64 {
		let block = s.focus_id().expect("a focused block");
		s.pane_mut(block).expect("its pane").plugin = Some(dashboard());
		block
	}

	/// A session with a shell's tab, then a fullscreen plugin block's,
	/// shown.
	fn session() -> (Session, u64, u64) {
		let mut s = Session::new(Settings::default(), PathBuf::from("/tmp"), true);
		let shell = s.focus_id().expect("the first tab's shell");
		s.new_tab_in(PathBuf::from("/tmp"));
		let block = fullscreen(&mut s);
		(s, shell, block)
	}

	/// Whether pane `id` has its tab to itself.
	fn whole(s: &Session, id: u64) -> bool {
		s.tab_of(id).is_some_and(|at| s.tabs[at].holds_only(id))
	}

	/// A way to open a block in a session showing the fullscreen block
	/// given; returns the block opened.
	type Opens = fn(&mut Session, u64) -> u64;

	/// The focused block after `open` ran.
	fn focused(s: &mut Session, open: impl FnOnce(&mut Session)) -> u64 {
		open(s);
		s.focus_id().expect("a focused block")
	}

	/// A picture in picture of `pane` over `owner`.
	fn floating(pane: u64, owner: u64) -> Pip {
		Pip {
			pane,
			owner,
			corner: Corner::BottomRight,
			size: pip::TERMINAL_SIZE,
			focus_size: None,
			stashed: None,
			raised: pane,
			home: None,
			natural: None,
		}
	}

	#[test]
	fn whatever_opens_beside_it_gets_a_tab_of_its_own() {
		const URL: &str = "https://example.com/";
		let opens: [(&str, Opens); 11] = [
			("a split", |s, _| focused(s, |s| s.split(Axis::Row))),
			("a shell block", |s, _| focused(s, |s| s.new_block(BlockKind::Shell))),
			("an agent block", |s, _| focused(s, |s| s.new_block(BlockKind::Agent))),
			("a Companion block", |s, _| s.new_companion()),
			("a plugin's split", |s, block| {
				s.split_at(block, Dir::Right, Launch::default())
					.expect("a block")
			}),
			("a block beside", |s, _| s.new_browser(URL, Where::Beside)),
			("a block below", |s, _| s.new_browser(URL, Where::Below)),
			("a block floating over it", |s, _| s.new_browser(URL, Where::Pip)),
			("a block in its place", |s, block| s.new_browser(URL, Where::Over(block))),
			("a block on its edge", |s, block| s.new_browser(URL, Where::Split(block, Dir::Left))),
			("a parked block dealt", |s, _| {
				let parked = s.tabs[0].focus;
				assert!(s.park_pane(parked));
				assert!(s.deal(parked));
				parked
			}),
		];
		for (what, open) in opens {
			let (mut s, _, block) = session();
			assert!(whole(&s, block));
			let new = open(&mut s, block);
			assert!(whole(&s, block), "{what} leaves it its tab");
			assert!(whole(&s, new), "{what} gets a tab of its own");
			assert_eq!(s.focus_id(), Some(new), "{what} shows");
		}
	}

	#[test]
	fn it_goes_nowhere_but_with_its_tab_and_takes_no_block_in() {
		let (mut s, shell, block) = session();
		let before = s.tabs.clone();
		for place in [Place::Edge(Dir::Right), Place::Swap, Place::Float(Corner::TopLeft)] {
			assert!(!s.move_pane(block, shell, place), "it moves in with no block");
			assert!(!s.move_pane(shell, block, place), "no block moves in with it");
		}
		let at = s.tab_of(block).expect("its tab");
		assert!(!s.move_pane_to_tab(shell, at));
		assert!(!s.move_pane_to_new_tab(block), "it has its tab already");
		assert!(!s.float(block, None, None));
		assert!(!s.park_pane(block));
		assert_eq!(s.tabs, before);
		// A parked block dropped on it stays in its deck.
		assert!(s.park_pane(shell));
		assert!(!s.move_pane(shell, block, Place::Edge(Dir::Left)));
		assert!(s.parked(shell) && whole(&s, block));
	}

	#[test]
	fn a_block_that_is_one_opens_in_a_tab_of_its_own_wherever_it_is_asked_to() {
		let mut s = Session::new(Settings::default(), PathBuf::from("/tmp"), true);
		let shell = s.focus_id().expect("the first tab's shell");
		for how in [
			Where::Beside,
			Where::Below,
			Where::Pip,
			Where::Glimpse,
			Where::Over(shell),
			Where::Split(shell, Dir::Left),
		] {
			let id = s.id();
			s.push_pane(Pane { plugin: Some(dashboard()), ..Pane::new(id, "/tmp".into(), None) });
			s.focus(shell);
			s.put(Some(shell), id, how);
			assert!(whole(&s, id) && whole(&s, shell), "{how:?}");
			assert_eq!(s.focus_id(), Some(id), "{how:?} shows it");
		}
	}

	#[test]
	fn a_chooser_gives_it_its_place_only_when_alone_in_its_tab() {
		let settings = Settings { new_blocks: NewBlocks::Ask, ..Settings::default() };
		let mut s = Session::new(settings, PathBuf::from("/tmp"), true);
		let lone = s.focus_id().expect("the first tab's chooser");
		s.await_choice(lone);
		let block = s.new_workplane();
		s.settle_choice();
		assert!(s.pane(lone).is_none() && whole(&s, block));
		assert_eq!(s.tabs.len(), 1, "it took the chooser's tab");

		s.new_tab_in(PathBuf::from("/tmp"));
		let first = s.focus_id().expect("a chooser");
		let second = focused(&mut s, |s| s.split_in(Axis::Row, PathBuf::from("/tmp")));
		s.await_choice(second);
		let other = s.new_workplane();
		s.settle_choice();
		assert!(s.pane(second).is_none(), "the chooser beside another block closed");
		assert!(whole(&s, first) && whole(&s, other));
		assert_eq!(s.focus_id(), Some(other));
	}

	#[test]
	fn a_glimpse_shows_over_it_and_keeps_its_work_in_a_tab_of_its_own() {
		let (mut s, _, block) = session();
		let file = FileRef { host: hosts::LOCAL, path: PathBuf::from("/tmp/one.rs") };
		let look = s
			.open_file(&Open::new(file, Where::Glimpse))
			.expect("opens")
			.id;
		assert_eq!(s.glimpse().map(|g| (g.pane, g.owner)), Some((look, block)));
		assert!(whole(&s, block));
		s.pane_mut(look)
			.and_then(Pane::file_mut)
			.expect("a file block")
			.dirty = true;
		// Showing another tab ends the glimpse; its unsaved text stays.
		s.select_tab(0);
		assert!(whole(&s, block) && whole(&s, look));
		assert_eq!(s.nav.active, 0, "the tab shown stays shown");
	}

	#[test]
	fn arranging_never_groups_it_with_other_blocks() {
		let (mut s, shell, block) = session();
		let before = s.tabs.clone();
		let grouped = Arrange {
			tabs: vec![TabGroup { blocks: vec![shell, block], ..TabGroup::default() }],
			..Arrange::default()
		};
		assert!(s.arrange(&grouped).is_err());
		assert_eq!(s.tabs, before, "a refused arrangement changes nothing");
		// Gathering the unnamed blocks leaves it where it is.
		s.arrange(&Arrange { rest: Rest::Last, ..Arrange::default() })
			.expect("arranges");
		assert!(whole(&s, block) && whole(&s, shell));
	}

	#[test]
	fn a_plugin_block_stays_one_through_the_structure() {
		let (s, shell, block) = session();
		let json = serde_json::to_string(&s.structure(hosts::LOCAL)).expect("structure serializes");
		let back: Structure = serde_json::from_str(&json).expect("structure parses");
		let saved = |id: u64| {
			back
				.panes
				.iter()
				.find(|p| p.id == hosts::native(id))
				.expect("its pane")
				.pane(hosts::LOCAL, id)
		};
		assert!(saved(block).is_fullscreen() && !saved(shell).is_fullscreen());
		// Only a fullscreen block writes the flag, so other plugin blocks
		// read the same everywhere.
		assert_eq!(json.matches(r#""fullscreen":true"#).count(), 1);
		assert!(!json.contains(r#""fullscreen":false"#));
	}

	#[test]
	fn an_adopted_structure_that_crowds_it_is_parted() {
		// Another client split a shell off beside it and floated a page over
		// it: both go to the tab after its own, the page over the shell.
		let (mut s, shell, block) = session();
		let web = s.new_browser("https://example.com/", Where::Tab);
		s.tabs.retain(|t| t.holds(block));
		s.nav.active = 0;
		let tab = &mut s.tabs[0];
		tab.name = Some(String::from("work"));
		assert!(tab.root.split(block, shell, 99, Axis::Row));
		tab.pips.push(floating(web, block));
		tab.focus = shell;
		s.settle_fullscreen(hosts::LOCAL);
		assert!(whole(&s, block));
		let (own, rest) = (&s.tabs[0], &s.tabs[1]);
		assert_eq!((own.name.as_deref(), own.focus), (Some("work"), block));
		assert_eq!(
			(rest.root.clone(), rest.focus, rest.name.as_deref()),
			(Node::Leaf(shell), shell, None)
		);
		assert_eq!(
			rest
				.pips
				.iter()
				.map(|p| (p.pane, p.owner))
				.collect::<Vec<_>>(),
			[(web, shell)]
		);

		// A page alone over it lands as the next tab's block.
		let (mut s, _, block) = session();
		let web = s.new_browser("https://example.com/", Where::Tab);
		s.tabs.retain(|t| !t.holds(web));
		let at = s.tab_of(block).expect("its tab");
		s.nav.active = at;
		s.tabs[at].pips.push(floating(web, block));
		s.settle_fullscreen(hosts::LOCAL);
		assert!(whole(&s, block) && whole(&s, web));
		assert_eq!(s.tab_of(web), Some(at + 1));

		// A parked one comes back as a tab.
		let (mut s, _, block) = session();
		s.tabs.retain(|t| !t.holds(block));
		s.nav.active = 0;
		s.spaces[0].park.push(block, false);
		s.settle_fullscreen(hosts::LOCAL);
		assert!(!s.parked(block) && whole(&s, block));
	}
}
