//! Syntax colors for search hits, the project search bar's and the
//! palette's Search scope's: a [`Light`] highlights a file's matching
//! lines in the background, and a [`Landed`] wakes the window as their
//! colors land, so the view pulls them only then.

use std::{
	ops::Range,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering::Relaxed},
	},
};

use aiden_files::search::Line;
use aiden_highlight::{Grammar, Job, Token};
use aiden_thread::Wake;

/// A file's matching lines highlighting in the background, each from
/// scratch: lines apart in a file share no parser state.
pub(in crate::view) struct Light {
	job:     Job,
	/// The number of each line the job highlights, ascending; dropping a
	/// line from the results leaves the job's lines as they were.
	numbers: Box<[u32]>,
	/// How many times colors landed, so the rows they color redraw.
	landed:  u32,
}

impl Light {
	/// Starts highlighting `lines` of the file at `path` (its extension or
	/// name picks the grammar), waking `landed`'s owner as colors land.
	pub(in crate::view) fn start(path: &str, lines: &[Line], landed: &Landed) -> Self {
		let job = Job::start(Grammar::Path(path.to_owned()), landed.wake.clone());
		for line in lines {
			job.push(0, Arc::from([line.text.clone()]));
			job.reset(0);
		}
		Self { job, numbers: lines.iter().map(|l| l.number).collect(), landed: 0 }
	}

	/// Line `number`'s tokens: none until they land, or without a grammar.
	pub(in crate::view) fn tokens(&self, number: u32) -> &[(Token, Range<usize>)] {
		self
			.numbers
			.binary_search(&number)
			.ok()
			.and_then(|at| self.job.spans(0, at))
			.map_or_default(Vec::as_slice)
	}

	/// Pulls the colors that landed for each of `lights` since the last
	/// call; whether any did.
	pub(in crate::view) fn sync_all<'a>(lights: impl IntoIterator<Item = &'a mut Self>) -> bool {
		lights.into_iter().fold(false, |landed, light| {
			let now = light.job.sync();
			light.landed += u32::from(now);
			landed | now
		})
	}

	/// How many times colors landed: what a row's redraw stamp includes.
	pub(in crate::view) const fn landed(&self) -> u32 {
		self.landed
	}
}

/// The wake a view's [`Light`]s share: it marks that colors landed before
/// waking the window, so the view syncs its lights only after one did.
#[derive(Clone, Default)]
pub(in crate::view) struct Landed {
	fired: Arc<AtomicBool>,
	wake:  Wake,
}

impl Landed {
	/// A landing that wakes `window` (the document's work wake).
	pub(in crate::view) fn new(window: Wake) -> Self {
		let fired = Arc::new(AtomicBool::new(false));
		let flag = Arc::clone(&fired);
		let wake = Wake::new(move || {
			flag.store(true, Relaxed);
			window.wake();
		});
		Self { fired, wake }
	}

	/// Whether colors landed since the last call.
	pub(in crate::view) fn take(&self) -> bool {
		self.fired.swap(false, Relaxed)
	}
}
