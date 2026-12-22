use std::collections::VecDeque;

use aiden_hash::HashMap;

use super::Tile;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Request {
	pub id:   usize,
	pub tile: Tile,
}

/// One row per live viewer. Only the current camera's missing tiles are kept.
pub(super) struct Viewer<S, R> {
	pub id:      usize,
	pub source:  S,
	pub missing: HashMap<Tile, f32>,
	pub ready:   Vec<(Tile, R)>,
	pub fresh:   bool,
}

pub(super) struct Queue<S, R> {
	pub viewers:   VecDeque<Viewer<S, R>>,
	pub flight:    Option<Request>,
	serial:        usize,
	/// Viewers present when overviews began jumping ahead of detail.
	overview_wave: Option<usize>,
}

impl<S, R> Queue<S, R> {
	pub const fn new() -> Self {
		Self {
			viewers:       VecDeque::new(),
			flight:        None,
			serial:        0,
			overview_wave: None,
		}
	}

	pub fn add(&mut self, source: S) -> usize {
		self.serial += 1;
		self.viewers.push_back(Viewer {
			id: self.serial,
			source,
			missing: HashMap::default(),
			ready: Vec::new(),
			fresh: false,
		});
		self.serial
	}

	pub fn remove(&mut self, id: usize) -> Option<Viewer<S, R>> {
		let i = self.viewers.iter().position(|v| v.id == id)?;
		// Even when removing the last viewer, keep its flight until the GPU
		// completes. A viewer reopened on this device must use the same lane.
		self.viewers.remove(i)
	}

	pub fn viewer(&mut self, id: usize) -> &mut Viewer<S, R> {
		self
			.viewers
			.iter_mut()
			.find(|v| v.id == id)
			.expect("live tile client")
	}

	pub fn next(&mut self) -> Option<(Request, &S)> {
		if self.flight.is_some() {
			return None;
		}
		let first = self.viewers.iter().position(|v| !v.missing.is_empty())?;
		// Finish the whole visible wave of overviews before detail. If
		// viewers continually reopen during that wave, a waiting detail
		// viewer still gets its turn before the next wave begins.
		let wave = self.overview_wave.unwrap_or(self.serial);
		let i = self
			.viewers
			.iter()
			.position(|v| v.id <= wave && v.missing.contains_key(&Tile::BASE))
			.unwrap_or(first);
		self.overview_wave = (i != first).then_some(wave);
		let v = self.viewers.remove(i).unwrap();
		let tile = if v.missing.contains_key(&Tile::BASE) {
			Tile::BASE
		} else {
			*v.missing
				.iter()
				.min_by(|(a, da), (b, db)| {
					da.total_cmp(db)
						.then_with(|| (a.level, a.y, a.x).cmp(&(b.level, b.y, b.x)))
				})
				.unwrap()
				.0
		};
		let request = Request { id: v.id, tile };
		self.flight = Some(request);
		self.viewers.push_back(v);
		Some((request, &self.viewers.back().unwrap().source))
	}

	pub fn wants(&self, r: Request) -> bool {
		self
			.viewers
			.iter()
			.any(|v| v.id == r.id && v.missing.contains_key(&r.tile))
	}

	/// Keep the flight reserved until after the targeted wake has fired. A
	/// headless settler must see both the result and its paint invalidation.
	pub fn publish(&mut self, r: Request, image: impl FnOnce() -> R) -> Option<&S> {
		debug_assert_eq!(self.flight, Some(r));
		let v = self.viewers.iter_mut().find(|v| v.id == r.id)?;
		v.missing.remove(&r.tile)?;
		// If results are already waiting, the node has a repaint pending.
		let wake = v.ready.is_empty();
		v.ready.push((r.tile, image()));
		v.fresh = true;
		wake.then_some(&v.source)
	}

	pub fn completed(&mut self, r: Request) {
		debug_assert_eq!(self.flight, Some(r));
		self.flight = None;
	}
}

impl<S, R> Viewer<S, R> {
	/// Swap in this paint's demand, reusing the previous map for the next
	/// paint. Return obsolete results to be destroyed outside the lane lock.
	pub fn replace(&mut self, missing: &mut HashMap<Tile, f32>) -> Vec<(Tile, R)> {
		let stale = self
			.ready
			.extract_if(.., |(t, _)| missing.remove(t).is_none())
			.collect();
		std::mem::swap(&mut self.missing, missing);
		self.fresh &= !self.ready.is_empty();
		stale
	}

	/// Cancel unsatisfied work, not completed images a hidden viewer has
	/// yet to adopt. With no pending tile, even a late fence can't publish.
	pub fn cancel(&mut self) {
		self.missing.clear();
	}

	pub fn take(&mut self) -> Vec<(Tile, R)> {
		self.fresh = false;
		std::mem::take(&mut self.ready)
	}
}
