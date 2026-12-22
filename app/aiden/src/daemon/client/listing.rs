//! Directory listings on the daemon's machine ([`Client::list_dir`]).

use super::*;

/// What a [`Listing`] received so far.
#[derive(Debug, Default)]
pub(super) struct Listed {
	/// Entries not drained yet.
	pub(super) entries: Vec<Entry>,
	/// The last batch came.
	pub(super) done:    bool,
	/// The absolute directory the daemon listed.
	pub(super) root:    Option<String>,
	/// Why it failed.
	pub(super) error:   Option<String>,
}

impl Listed {
	/// Files a batch the daemon sent.
	pub(super) fn receive(
		&mut self,
		entries: Vec<Entry>,
		root: String,
		done: bool,
		error: Option<String>,
	) {
		self.entries.extend(entries);
		self.root = Some(root);
		self.done = done;
		self.error = error;
	}

	/// Ends the listing with `error` (the connection dropped).
	pub(super) fn fail(&mut self, error: &str) {
		self.done = true;
		self.error = Some(error.to_owned());
	}
}

/// A directory listing in progress ([`Client::list_dir`]); dropping it
/// before it is done cancels it.
#[derive(Debug)]
pub struct Listing {
	/// Its id on the connection.
	id:     u64,
	/// What arrived.
	listed: Arc<Mutex<Listed>>,
	/// The connection, to cancel.
	shared: Arc<Shared>,
}

impl Listing {
	/// Takes the entries that arrived since the last call, and whether the
	/// listing is complete (as `browse::Walk::drain`).
	pub fn drain(&self) -> (Vec<Entry>, bool) {
		let mut listed = self.listed.lock();
		(std::mem::take(&mut listed.entries), listed.done)
	}

	/// The absolute directory listed, once the daemon answered.
	pub fn root(&self) -> Option<String> {
		self.listed.lock().root.clone()
	}

	/// Why the listing failed (not a directory, unreadable, the connection
	/// dropped).
	pub fn error(&self) -> Option<String> {
		self.listed.lock().error.clone()
	}
}

impl Drop for Listing {
	fn drop(&mut self) {
		if self.listed.lock().done {
			return;
		}
		let removed = self.shared.subsystems().listings.remove(self.id).is_some();
		if removed {
			self.shared.send(&Request::CancelList { id: self.id });
		}
	}
}

impl Client {
	/// Starts listing `path` on the daemon's machine (`~` is its user's
	/// home): its children or the tree below it, directories only with
	/// `dirs_only`. Batches arrive in the background and wake the window;
	/// dropping the [`Listing`] cancels it.
	pub fn list_dir(&self, path: &str, depth: Depth, dirs_only: bool) -> Listing {
		let listed = Arc::new(Mutex::new(Listed::default()));
		let id = self
			.shared
			.subsystems()
			.listings
			.insert(Arc::clone(&listed));
		self
			.shared
			.send(&Request::ListDir { id, path: path.to_owned(), depth, dirs_only });
		Listing { id, listed, shared: Arc::clone(&self.shared) }
	}
}
