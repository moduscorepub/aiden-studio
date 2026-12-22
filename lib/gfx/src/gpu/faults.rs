//! What went wrong on a device ([`Faults`]): logged as it happens and kept
//! for whoever asks what a stretch of work ran into.

use parking_lot::Mutex;

use super::types::Error;

/// Most faults kept for [`Faults::take_since`]; older ones are only logged.
const KEPT: usize = 32;

/// The faults of one device: every creation the GPU refused, and whatever a
/// backend learns of later (an error flag read at submission, a command
/// buffer the GPU did not run, a lost device).
///
/// [`crate::ErrorScope`] reads the faults of a stretch of work from it.
#[derive(Debug, Default)]
pub struct Faults {
	log: Mutex<Log>,
}

#[derive(Debug, Default)]
struct Log {
	/// Faults raised so far.
	raised: u64,
	/// The last [`KEPT`] nobody took, each with its number, oldest first.
	recent: Vec<(u64, Error)>,
	/// The last message logged, and how many times in a row it came.
	last:   (String, u64),
}

impl Faults {
	/// Records `error` and logs it. One that repeats (a resource that failed
	/// to allocate, asked for again every frame) is logged as it first
	/// comes and then at each power of two of its run.
	pub fn raise(&self, error: Error) {
		let mut log = self.log.lock();
		let message = error.to_string();
		if log.last.0 == message {
			log.last.1 += 1;
		} else {
			log.last = (message, 1);
		}
		if log.last.1.is_power_of_two() {
			tracing::error!(repeats = log.last.1, error = %log.last.0, "gpu fault");
		}
		log.raised += 1;
		let number = log.raised;
		if log.recent.len() == KEPT {
			log.recent.remove(0);
		}
		log.recent.push((number, error));
	}

	/// A point in time: faults raised from now on come after it.
	#[must_use]
	pub fn mark(&self) -> u64 {
		self.log.lock().raised
	}

	/// Removes the faults raised after `mark` and returns the one to
	/// report: the first that ran out of memory, else the first.
	pub fn take_since(&self, mark: u64) -> Option<Error> {
		let taken: Vec<Error> = self
			.log
			.lock()
			.recent
			.extract_if(.., |(number, _)| *number > mark)
			.map(|(_, error)| error)
			.collect();
		let report = taken
			.iter()
			.position(|error| matches!(error, Error::OutOfMemory(_)))
			.unwrap_or(0);
		taken.into_iter().nth(report)
	}
}

#[cfg(test)]
mod tests {
	use super::{Faults, KEPT};
	use crate::gpu::Error;

	fn gpu(message: &str) -> Error {
		Error::Gpu(message.to_owned())
	}

	#[test]
	fn a_mark_sees_what_came_after_it_and_takes_it_away() {
		let faults = Faults::default();
		faults.raise(gpu("before"));
		let outer = faults.mark();
		faults.raise(gpu("first"));
		let inner = faults.mark();
		faults.raise(gpu("second"));
		faults.raise(Error::OutOfMemory("third".to_owned()));
		// Running out of memory is reported ahead of what came first.
		assert_eq!(faults.take_since(inner), Some(Error::OutOfMemory("third".to_owned())));
		// What an inner mark took is gone for the outer one.
		assert_eq!(faults.take_since(outer), Some(gpu("first")));
		assert_eq!(faults.take_since(outer), None);
		assert_eq!(faults.take_since(0), Some(gpu("before")));
	}

	#[test]
	fn old_faults_fall_off_once_too_many_are_kept() {
		let faults = Faults::default();
		for n in 0..KEPT + 3 {
			faults.raise(gpu(&n.to_string()));
		}
		assert_eq!(faults.take_since(0), Some(gpu("3")));
	}
}
