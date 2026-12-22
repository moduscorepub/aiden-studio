//! Summoned panes: panes waiting on you, drawn in the middle of the window
//! over the tab it shows, front first (`view::summon` decides when).
//!
//! A summoned pane stays where it lives (a leaf, a `PiP` or a sheet of its
//! tab, a parked card): the window draws the front one over the stage and
//! gives it the keys ([`Session::focus_id`]), so it is answered there, the
//! tab shown left as it is. It goes back ([`Session::send_back`]) answered,
//! put off for later or visited, and by itself once the tab holding it
//! shows (it draws there) or it closes ([`Session::settle_summons`]). The
//! stack is this window's alone: never saved, never published.

use super::Session;

impl Session {
	/// The summoned panes, front first.
	pub fn summoned(&self) -> &[u64] {
		&self.summoned
	}

	/// Whether pane `id` is summoned.
	pub fn is_summoned(&self, id: u64) -> bool {
		self.summoned.contains(&id)
	}

	/// Summons pane `id` behind the panes summoned already (the front one
	/// keeps the keys). False, nothing changed, for an unknown pane, one
	/// summoned already, or one of the active tab's, which draws there.
	pub fn summon(&mut self, id: u64) -> bool {
		if self.is_summoned(id) || self.pane(id).is_none() || self.tab().is_some_and(|t| t.holds(id))
		{
			return false;
		}
		self.summoned.push(id);
		self.version += 1;
		true
	}

	/// Sends summoned pane `id` back where it lives; false when it was not
	/// summoned.
	pub fn send_back(&mut self, id: u64) -> bool {
		let Some(at) = self.summoned.iter().position(|&s| s == id) else {
			return false;
		};
		self.summoned.remove(at);
		self.version += 1;
		true
	}

	/// Brings summoned pane `id` to the front, the keys with it; false when
	/// it is not summoned.
	pub(super) fn raise_summoned(&mut self, id: u64) -> bool {
		let Some(at) = self.summoned.iter().position(|&s| s == id) else {
			return false;
		};
		self.summoned[..=at].rotate_right(1);
		self.version += 1;
		true
	}

	/// Holds the stack to its rules after a change ([`Self::touch`]): a pane
	/// that closed, or that the active tab now holds, goes.
	pub(super) fn settle_summons(&mut self) {
		if self.summoned.is_empty() {
			return;
		}
		let mut summoned = std::mem::take(&mut self.summoned);
		summoned.retain(|&id| self.pane(id).is_some() && !self.tab().is_some_and(|t| t.holds(id)));
		self.summoned = summoned;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::layout::Axis;

	/// A session whose shells never start, with two tabs: the first's pane
	/// (`away`) and the second's (`here`), which shows.
	fn two_tabs() -> (Session, u64, u64) {
		let mut s =
			Session::new(crate::settings::Settings::default(), std::path::PathBuf::from("/tmp"), true);
		let away = s.focus_id().expect("a pane");
		s.new_tab();
		let here = s.focus_id().expect("a pane");
		(s, away, here)
	}

	#[test]
	fn the_front_summoned_pane_has_the_keys_and_the_tab_stays_shown() {
		let (mut s, away, here) = two_tabs();
		let tab = s.tab().map(|t| t.id);
		s.split(Axis::Row);
		let beside = s.focus_id().expect("a pane");
		s.select_tab(s.tab_of(away).expect("the first tab"));
		let shown = s.tab().map(|t| t.id);
		assert!(!s.summon(away), "a pane of the tab shown draws there");
		assert!(s.summon(here));
		assert!(s.summon(beside));
		assert!(!s.summon(here), "summoned once");
		assert_eq!(s.summoned(), [here, beside], "a later one waits behind");
		assert_eq!(s.focus_id(), Some(here));
		// Focusing one behind brings it forward without leaving the tab shown.
		s.focus(beside);
		assert_eq!(s.summoned(), [beside, here]);
		assert_eq!(s.focus_id(), Some(beside));
		assert_eq!(s.tab().map(|t| (t.id, t.focus)), Some((shown.expect("a tab"), away)));
		assert_ne!(shown, tab);
		assert!(s.send_back(beside));
		assert!(!s.send_back(beside));
		assert_eq!(s.focus_id(), Some(here));
		s.send_back(here);
		assert_eq!(s.focus_id(), Some(away), "the keys come back to the tab's pane");
	}

	#[test]
	fn a_summoned_pane_goes_once_its_tab_shows_or_it_closes() {
		let (mut s, away, here) = two_tabs();
		assert!(s.summon(away));
		s.select_tab(s.tab_of(away).expect("its tab"));
		assert!(s.summoned().is_empty(), "shown in its own tab, it draws there");
		s.split(Axis::Row);
		let beside = s.focus_id().expect("a pane");
		s.select_tab(s.tab_of(here).expect("the second tab"));
		assert!(s.summon(beside));
		s.close_pane(beside);
		assert!(s.summoned().is_empty(), "a closed pane leaves the stack");
	}
}
