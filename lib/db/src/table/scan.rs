//! A cursor's pass over the file: which rows it visits in which order
//! ([`Walk`]), and each column decoded only when SQLite first asks for one
//! of its values ([`Lane`]).
//!
//! In row order a lane streams batches from one reader and starts a new
//! reader at the cursor when it falls far behind (a column SQLite asks for
//! only on rows that pass a filter on another), skipping what lies between
//! as the format can (Parquet pages through its offset index). In a served
//! sort the lanes of every column the statement uses gather the next
//! [`GATHER`] rows of the order from the file at once, in one read
//! ([`super::Table::read_columns`]), and put them in order.

use std::{cell::RefCell, ops::Range, sync::Arc};

use arrow_array::{ArrayRef, UInt32Array};

use crate::table::{Batches, Error, source::Source};

/// Rows a lane decodes at a time in row order.
const BATCH: usize = 8192;

/// Rows of a served sort a lane gathers at a time: a page of the order
/// (Browse Data's prefetch) at once, since scattered rows touch most pages
/// of a column whatever their number.
const GATHER: usize = 1 << 16;

/// The rows a cursor visits, in order.
#[derive(Debug)]
pub enum Walk {
	/// The rows of these ranges, ascending (sorted, disjoint).
	Ranges(Vec<Range<u64>>),
	/// The rows `order[span]`, in that order, reading the `used` columns.
	Sorted { order: Arc<UInt32Array>, span: Range<usize>, used: Vec<usize> },
}

/// A cursor's position in its [`Walk`] and the columns it decoded.
pub struct Scan {
	walk:    Walk,
	/// The current range (in [`Walk::Ranges`]).
	range:   usize,
	/// The current row.
	row:     u64,
	/// How many rows came before the current one.
	ordinal: u64,
	/// Past the last row.
	done:    bool,
	lanes:   Vec<RefCell<Lane>>,
	/// Text built for SQLite (dates, JSON): lives until the next value.
	scratch: RefCell<String>,
}

/// One column's decoded values around the cursor.
#[derive(Default)]
struct Lane {
	/// Values for rows with ordinals `first..first + values.len()`.
	values: Option<ArrayRef>,
	first:  u64,
	/// The reader streaming on from ordinal `next` (row order only).
	reader: Option<Batches>,
	next:   u64,
}

impl Scan {
	/// A scan of `walk` over a source with `columns` columns.
	pub fn new(walk: Walk, columns: usize) -> Self {
		let mut scan = Self {
			walk,
			range: 0,
			row: 0,
			ordinal: 0,
			done: false,
			lanes: (0..columns).map(|_| RefCell::default()).collect(),
			scratch: RefCell::default(),
		};
		scan.seek();
		scan
	}

	/// An empty scan (before the first `xFilter`).
	pub fn empty(columns: usize) -> Self {
		Self::new(Walk::Ranges(Vec::new()), columns)
	}

	/// Puts the position on the first row of the walk.
	fn seek(&mut self) {
		match &self.walk {
			Walk::Ranges(ranges) => match ranges.first() {
				Some(first) => self.row = first.start,
				None => self.done = true,
			},
			Walk::Sorted { order, span, .. } => match order.values().get(span.start) {
				Some(&row) if !span.is_empty() => self.row = u64::from(row),
				_ => self.done = true,
			},
		}
	}

	/// Past the last row.
	pub const fn done(&self) -> bool {
		self.done
	}

	/// The current row (its rowid).
	pub const fn row(&self) -> u64 {
		self.row
	}

	/// Moves to the next row.
	pub fn advance(&mut self) {
		if self.done {
			return;
		}
		self.ordinal += 1;
		match &self.walk {
			Walk::Ranges(ranges) => {
				self.row += 1;
				if self.row == ranges[self.range].end {
					self.range += 1;
					match ranges.get(self.range) {
						Some(next) => self.row = next.start,
						None => self.done = true,
					}
				}
			},
			Walk::Sorted { order, span, .. } => {
				let at = span.start + self.ordinal as usize;
				if at < span.end {
					self.row = u64::from(order.value(at));
				} else {
					self.done = true;
				}
			},
		}
	}

	/// Calls `with` on column `column`'s value at the current row.
	pub fn value<R>(
		&self,
		source: &Source,
		column: usize,
		with: impl FnOnce(rusqlite::types::ValueRef<'_>) -> R,
	) -> Result<R, Error> {
		let mut lane = self.lanes[column].borrow_mut();
		lane.reach(self, source, column)?;
		let values = lane
			.values
			.as_ref()
			.ok_or_else(|| Error::Changed(source.path().to_owned()))?;
		let index = (self.ordinal - lane.first) as usize;
		let mut scratch = self.scratch.borrow_mut();
		let uuid = source.columns[column].kind.uuid;
		Ok(with(crate::table::cell::value(values.as_ref(), index, uuid, &mut scratch)))
	}

	/// The rows from the current one to the end of the walk (row order).
	fn rest(&self) -> impl Iterator<Item = Range<u64>> + '_ {
		let ranges = match &self.walk {
			Walk::Ranges(ranges) => &ranges[self.range..],
			Walk::Sorted { .. } => &[],
		};
		ranges
			.iter()
			.enumerate()
			.map(|(i, r)| if i == 0 { self.row..r.end } else { r.clone() })
	}
}

impl Lane {
	/// Makes `values` hold the scan's current row.
	fn reach(&mut self, scan: &Scan, source: &Source, column: usize) -> Result<(), Error> {
		let ordinal = scan.ordinal;
		if let Some(values) = &self.values
			&& (self.first..self.first + values.len() as u64).contains(&ordinal)
		{
			return Ok(());
		}
		match &scan.walk {
			Walk::Ranges(_) => self.stream(scan, source, column),
			Walk::Sorted { order, span, used } => {
				let start = span.start + ordinal as usize;
				let end = span.end.min(start + GATHER);
				// This column first, then the others the statement uses: they
				// all reach this window together.
				let mut columns = vec![column];
				columns.extend(
					used
						.iter()
						.filter(|&&c| c != column && c < scan.lanes.len()),
				);
				let mut values = gather(source, &columns, &order.values()[start..end])?.into_iter();
				self.values = values.next();
				self.first = ordinal;
				for (&c, values) in columns[1..].iter().zip(values) {
					if let Ok(mut lane) = scan.lanes[c].try_borrow_mut() {
						lane.values = Some(values);
						lane.first = ordinal;
					}
				}
				Ok(())
			},
		}
	}

	/// Row order: reads on to the current row, or starts reading at it when
	/// that is more than a batch ahead.
	fn stream(&mut self, scan: &Scan, source: &Source, column: usize) -> Result<(), Error> {
		let ordinal = scan.ordinal;
		let close = self.reader.is_some() && (self.next..self.next + BATCH as u64).contains(&ordinal);
		if !close {
			let left = scan.rest().map(|r| r.end - r.start).sum::<u64>();
			let batch = left.min(BATCH as u64) as usize;
			let rest = scan.rest().collect::<Vec<_>>();
			self.reader = Some(source.reader(column, &rest, batch)?);
			self.next = ordinal;
		}
		let changed = || Error::Changed(source.path().to_owned());
		let reader = self.reader.as_mut().ok_or_else(changed)?;
		loop {
			let values = reader.next().ok_or_else(changed)??;
			self.first = self.next;
			self.next += values.len() as u64;
			self.values = Some(values);
			if ordinal < self.next {
				return Ok(());
			}
		}
	}
}

/// Each of `columns`' values for `rows`, in that order. String and binary
/// views are compacted, so the rows kept don't hold on to every chunk they
/// came from.
fn gather(source: &Source, columns: &[usize], rows: &[u32]) -> Result<Vec<ArrayRef>, Error> {
	// Read each row once in file order, then put them in the asked order.
	let mut ascending = rows.to_vec();
	ascending.sort_unstable();
	let mut ranges: Vec<Range<u64>> = Vec::new();
	for &row in &ascending {
		let row = u64::from(row);
		match ranges.last_mut() {
			Some(last) if last.end == row => last.end += 1,
			_ => ranges.push(row..row + 1),
		}
	}
	let positions = rows
		.iter()
		.map(|row| ascending.binary_search(row).map_or_default(|i| i as u32))
		.collect::<UInt32Array>();
	source
		.table
		.read_columns(columns, &ranges)?
		.into_iter()
		.map(|values| {
			let taken = arrow_select::take::take(values.as_ref(), &positions, None)
				.map_err(|e| source.arrow(e))?;
			Ok(super::compact(taken))
		})
		.collect()
}
