//! The tableau's geometry: where the hand's cards go.
//!
//! Lengths are the hand's own px: the stage's, over the interface's zoom.
//!
//! [`deal`] stands the cards in columns, one a standing ([`Group`]) in
//! [`COLUMNS`]'s order, centered on the stage. A column's cards stand
//! open, one under another, while the stage has room for them. One too
//! tall for it keeps its picked card open and as many more as fit, from
//! its top; the others are shut, each showing its top ([`PITCH`]) above
//! the card after it: its name and its line, or where that is still too
//! tall, its name alone (no pitch between, which would cut the line in
//! half). Past that the column shows the cards around the picked one and
//! counts the rest ([`Column::hidden`]).

use aiden_math::{Size, Vec2};

use crate::view::standing::Group;

/// Parked-pane standings from left to right; independent of the Agents widget.
pub(super) const COLUMNS: [Group; 5] =
	[Group::Waiting, Group::Done, Group::Failed, Group::Working, Group::Idle];

/// The position of a standing in the hand.
pub(super) fn column(group: Group) -> usize {
	COLUMNS
		.iter()
		.position(|&g| g == group)
		.expect("every standing has a column")
}

/// Room at the stage's sides.
pub(super) const PAD: f32 = 16.0;
/// Space between columns.
const GAP: f32 = 12.0;
/// Room above the columns' heads.
const TOP: f32 = 12.0;
/// A column's head, down to its first card.
pub(super) const HEAD: f32 = 34.0;
/// A column's least and greatest width.
const COLUMN: (f32, f32) = (176.0, 272.0);
/// A shut card's height.
pub(super) const SHUT: f32 = 60.0;
/// How much of a shut card shows above the one after it: its name alone,
/// or its line too.
const PITCH: (f32, f32) = (28.0, 50.0);
/// Space under an open card, before the one after it.
const LEAD: f32 = 8.0;
/// The keys' line at the stage's foot.
pub(super) const KEYS: f32 = 34.0;
/// A card to place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Entry {
	/// Its pane.
	pub pane:   u64,
	/// Its column.
	pub group:  Group,
	/// Its height when open.
	pub height: f32,
}

/// Where a card stands.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Slot {
	/// Its box's left.
	pub left:   f32,
	/// Its top.
	pub top:    f32,
	/// Its height: its own when open, [`SHUT`] otherwise.
	pub height: f32,
	/// It is open: its column's picked card, or one it has room for.
	pub open:   bool,
	/// It shows: a crowded column leaves out cards far from the picked one.
	pub shown:  bool,
}

/// One standing's column.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Column {
	/// Its left; a narrow stage leaves out ([`Self::shown`]) empty columns.
	pub left:   f32,
	/// It has a place on the stage.
	pub shown:  bool,
	/// How many cards it holds.
	pub cards:  usize,
	/// How many of them a crowded column leaves out.
	pub hidden: usize,
}

/// The cards' places.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Table {
	/// A column's width, and a card's.
	pub width:   f32,
	/// The columns, in [`COLUMNS`]'s order.
	pub columns: [Column; 5],
	/// Each card's place, in the order given.
	pub slots:   Vec<Slot>,
}

/// Which columns a stage `wide` px shows for `counts` cards a standing, and
/// how wide each is: every standing's while five fit at their least width,
/// else those with cards.
pub(super) fn columns(wide: f32, counts: [usize; 5]) -> ([bool; 5], f32) {
	#[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
	let room = |n: usize| (wide - 2.0 * PAD - GAP * (n.max(1) - 1) as f32) / n.max(1) as f32;
	let all = room(5) >= COLUMN.0;
	let shown = counts.map(|n| all || n > 0);
	let n = shown.iter().filter(|&&s| s).count();
	(shown, room(n).clamp(0.0, COLUMN.1))
}

/// Stands `entries` (in the columns' order, each column's cards in theirs)
/// on a `stage` px stage above the key hints; `picked` names the
/// card each column opens whatever its room (none, or one not there: its
/// first).
pub(super) fn deal(stage: Size, entries: &[Entry], picked: [Option<u64>; 5]) -> Table {
	let (w, h) = (stage.w, stage.h);
	let counts = COLUMNS.map(|g| entries.iter().filter(|e| e.group == g).count());
	let (shown, width) = columns(w, counts);
	let n = shown.iter().filter(|&&s| s).count();
	#[expect(clippy::cast_precision_loss, reason = "a handful of columns")]
	let span = n as f32 * width + GAP * (n.max(1) - 1) as f32;
	let top = TOP + HEAD;
	let floor = (h - KEYS).max(top);
	let mut table = Table { width, slots: vec![Slot::default(); entries.len()], ..Table::default() };
	let mut left = (w - span) / 2.0;
	for (g, group) in COLUMNS.into_iter().enumerate() {
		let column = &mut table.columns[g];
		*column = Column { left, shown: shown[g], cards: counts[g], hidden: 0 };
		if !shown[g] {
			continue;
		}
		let cards: Vec<usize> = (0..entries.len())
			.filter(|&i| entries[i].group == group)
			.collect();
		if !cards.is_empty() {
			let at = cards
				.iter()
				.position(|&i| Some(entries[i].pane) == picked[g])
				.unwrap_or(0);
			column.hidden = stack(&mut table.slots, &cards, at, entries, Vec2::new(left, top), floor);
		}
		left += width + GAP;
	}
	table
}

/// A shown column's stretch of the table and where its cards end: the
/// table under that is free.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clear {
	pub left:  f32,
	pub right: f32,
	/// Its last shown card's foot; an empty column's slot's.
	pub foot:  f32,
}

/// The shown columns of `laid`, left to right, with where their cards end.
pub(super) fn clears(laid: &Table) -> Vec<Clear> {
	laid
		.columns
		.iter()
		.filter(|column| column.shown)
		.map(|column| {
			let foot = laid
				.slots
				.iter()
				.filter(|slot| slot.shown && (slot.left - column.left).abs() < 0.5)
				.map(|slot| slot.top + slot.height)
				.fold(TOP + HEAD + SHUT, f32::max);
			Clear { left: column.left, right: column.left + laid.width, foot }
		})
		.collect()
}

/// Stands one column's `cards` (indexes into `entries` and `slots`) from
/// `top` down to `floor` at most: its card `at` open, and every other the
/// column has room for, from its top; returns how many it leaves out.
fn stack(
	slots: &mut [Slot],
	cards: &[usize],
	at: usize,
	entries: &[Entry],
	origin: Vec2,
	floor: f32,
) -> usize {
	let Vec2 { x: left, y: top } = origin;
	let own = |i: usize| entries[cards[i]].height;
	// How far card `i` of those ending with `to` pushes the next one down,
	// or how tall it stands as the last: an open card keeps its height, a
	// shut one shows its top (`pitch`) above the card after it.
	let step = |open: &[bool], i: usize, to: usize, pitch: f32| match (open[i], i == to) {
		(true, true) => own(i),
		(true, false) => own(i) + LEAD,
		(false, true) => SHUT,
		(false, false) => pitch,
	};
	let tall = |open: &[bool], from: usize, to: usize, pitch: f32| -> f32 {
		(from..=to).map(|i| step(open, i, to, pitch)).sum()
	};
	let last = cards.len() - 1;
	let room = floor - top;
	let mut open = vec![false; cards.len()];
	open[at] = true;
	// The shut cards show their lines where the column fits so, else their
	// names alone.
	let pitch = if tall(&open, 0, last, PITCH.1) <= room {
		PITCH.1
	} else {
		PITCH.0
	};
	for i in 0..=last {
		if !open[i] {
			open[i] = true;
			open[i] = tall(&open, 0, last, pitch) <= room;
		}
	}
	// Still too tall: the cards around the open one, the ones after it
	// first.
	let (mut from, mut to) = (0, last);
	if tall(&open, from, to, pitch) > room {
		(from, to) = (at, at);
		loop {
			let down = to < last && tall(&open, from, to + 1, pitch) <= room;
			if down {
				to += 1;
			}
			let up = from > 0 && tall(&open, from - 1, to, pitch) <= room;
			if up {
				from -= 1;
			}
			if !down && !up {
				break;
			}
		}
	}
	let mut y = top;
	for (i, &card) in cards.iter().enumerate() {
		let shown = (from..=to).contains(&i);
		let height = if open[i] { own(i) } else { SHUT };
		slots[card] = Slot { left, top: y, height, open: open[i], shown };
		if shown {
			y += step(&open, i, to, pitch);
		}
	}
	cards.len() - (to - from + 1)
}

#[cfg(test)]
mod tests {
	use super::*;

	fn entry(pane: u64, group: Group) -> Entry {
		Entry { pane, group, height: 190.0 }
	}

	/// Which of `table`'s cards are open.
	fn opens(table: &Table) -> Vec<bool> {
		table.slots.iter().map(|s| s.open).collect()
	}

	fn bottom(table: &Table) -> f32 {
		table
			.slots
			.iter()
			.filter(|s| s.shown)
			.map(|s| s.top + s.height)
			.fold(0.0, f32::max)
	}

	#[test]
	fn every_standing_keeps_a_column_on_a_wide_stage() {
		let entries = [entry(1, Group::Waiting), entry(2, Group::Idle)];
		let table = deal(Size::new(1280.0, 800.0), &entries, [None; 5]);
		assert!(table.columns.iter().all(|c| c.shown));
		let (first, last) = (table.columns[0], table.columns[4]);
		assert!((first.left - (1280.0 - last.left - table.width)).abs() < 0.01, "centered");
		assert!((COLUMN.0..=COLUMN.1).contains(&table.width));
		assert_eq!(table.slots[0].left, first.left);
		assert_eq!(table.slots[1].left, last.left);
		assert_eq!(table.columns[1].cards, 0);
	}

	#[test]
	fn a_narrow_stage_shows_only_the_columns_with_cards() {
		let entries = [entry(1, Group::Failed), entry(2, Group::Idle)];
		let table = deal(Size::new(520.0, 700.0), &entries, [None; 5]);
		let shown: Vec<bool> = table.columns.iter().map(|c| c.shown).collect();
		assert_eq!(shown, [false, false, true, false, true]);
		assert!((table.width - (520.0 - 2.0 * PAD - GAP) / 2.0).abs() < 0.01);
		assert!(table.slots[0].left < table.slots[1].left);
	}

	#[test]
	fn a_column_with_room_stands_its_cards_open() {
		let entries = [1, 2, 3].map(|pane| entry(pane, Group::Working));
		let top = TOP + HEAD;
		let table = deal(Size::new(1280.0, 800.0), &entries, [None; 5]);
		let tops: Vec<f32> = table.slots.iter().map(|s| s.top).collect();
		assert_eq!(tops, [top, top + 190.0 + LEAD, top + 2.0 * (190.0 + LEAD)]);
		assert_eq!(opens(&table), [true; 3]);
		assert_eq!(bottom(&table), top + 3.0 * 190.0 + 2.0 * LEAD);
	}

	#[test]
	fn a_column_short_of_room_shuts_the_cards_it_cannot_open() {
		let entries = [1, 2, 3].map(|pane| entry(pane, Group::Working));
		let top = TOP + HEAD;
		// Room for two open cards and a shut one.
		let room = 2.0 * (190.0 + LEAD) + SHUT;
		let stage = Size::new(1280.0, top + room + KEYS);
		// From the top: the first two open, the last shut under them.
		let table = deal(stage, &entries, [None; 5]);
		assert_eq!(opens(&table), [true, true, false]);
		let tops: Vec<f32> = table.slots.iter().map(|s| s.top).collect();
		assert_eq!(tops, [top, top + 190.0 + LEAD, top + 2.0 * (190.0 + LEAD)]);
		assert_eq!(table.slots[2].height, SHUT);
		assert_eq!(bottom(&table), top + room);
		// The picked card opens whatever the room: the second shuts for it,
		// showing its top above it.
		let picked = [None, None, None, Some(3), None];
		let table = deal(stage, &entries, picked);
		assert_eq!(opens(&table), [true, false, true]);
		let tops: Vec<f32> = table.slots.iter().map(|s| s.top).collect();
		assert_eq!(tops, [top, top + 190.0 + LEAD, top + 190.0 + LEAD + PITCH.1]);
		assert_eq!(bottom(&table), top + 190.0 + LEAD + PITCH.1 + 190.0);
	}

	#[test]
	fn a_crowded_column_shows_names_alone_then_leaves_some_out() {
		let top = TOP + HEAD;
		let many = |n: u64| -> Vec<Entry> { (0..n).map(|p| entry(p, Group::Working)).collect() };
		// Six cards in 190 + 150 px: the first open, no room for the shut
		// ones' lines, nor for the last two.
		let stage = Size::new(1280.0, top + 190.0 + 150.0 + KEYS);
		let table = deal(stage, &many(6), [None; 5]);
		assert_eq!(opens(&table), [true, false, false, false, false, false]);
		let shown: Vec<bool> = table.slots.iter().map(|s| s.shown).collect();
		assert_eq!(shown, [true, true, true, true, false, false]);
		assert_eq!(table.slots[2].top - table.slots[1].top, PITCH.0);
		assert_eq!(table.columns[3].hidden, 2);
		assert_eq!(bottom(&table), top + 190.0 + LEAD + 2.0 * PITCH.0 + SHUT);
		// Twenty, the last picked: it and the five before it that 150 px
		// hold by their names.
		let picked = [None, None, None, Some(19), None];
		let table = deal(stage, &many(20), picked);
		let shown = table.slots.iter().filter(|s| s.shown).count();
		assert_eq!(shown, 6);
		assert_eq!(table.columns[3].hidden, 20 - shown);
		assert!(table.slots[19].shown && table.slots[19].open && !table.slots[0].shown);
		assert!(bottom(&table) <= stage.h - KEYS);
	}
}
