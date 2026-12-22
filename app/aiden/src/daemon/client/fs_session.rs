//! Files tree sessions on the daemon's machine ([`Client::fs_session`]).

use super::*;

/// What an [`FsSession`] shares with the reader.
#[derive(Debug, Default)]
pub(super) struct Tree {
	/// Its events and the requests a reconnect sends again.
	state: Mutex<TreeState>,
}

/// What a [`Tree`] guards.
#[derive(Debug, Default)]
struct TreeState {
	/// Events not taken yet.
	events:  VecDeque<fs::Event>,
	/// The last [`fs::Request::Open`] sent, sent again after a reconnect.
	open:    Option<fs::Request>,
	/// The last [`fs::Request::Resolve`] sent, until its
	/// [`fs::Event::Resolved`] came: sent again after a reconnect, as the
	/// engine that would have answered it is gone.
	resolve: Option<fs::Request>,
}

impl Tree {
	/// Files an event the engine sent; a [`fs::Event::Resolved`] answers
	/// the pending resolution.
	pub(super) fn file(&self, event: fs::Event) {
		let mut state = self.state.lock();
		if matches!(event, fs::Event::Resolved { .. }) {
			state.resolve = None;
		}
		state.events.push_back(event);
	}

	/// Asks a new engine for session `id` on `shared` again: the last open,
	/// and a resolution no answer came for.
	pub(super) fn reconnect(&self, shared: &Shared, id: u64) {
		let (open, resolve) = {
			let state = self.state.lock();
			(state.open.clone(), state.resolve.clone())
		};
		for request in open.into_iter().chain(resolve) {
			shared.send(&Request::Fs { id, request });
		}
	}

	/// Remembers `request` for reconnects as it goes out.
	fn note(&self, request: &fs::Request) {
		let mut state = self.state.lock();
		match request {
			fs::Request::Open { .. } => state.open = Some(request.clone()),
			fs::Request::Resolve { .. } => state.resolve = Some(request.clone()),
			fs::Request::Close => state.open = None,
			_ => {},
		}
	}
}

/// A Files tree session on the daemon's machine ([`Client::fs_session`]).
///
/// [`fs::Request`]s go to its engine there, [`fs::Event`]s come back. A
/// network link that reconnects re-sends the last [`fs::Request::Open`], so
/// [`fs::Event::Opened`] arrives again; once the connection is gone for good
/// requests go nowhere and nothing arrives ([`FsSession::reattach`] moves
/// the session to the next connection). Dropping it ends the engine.
#[derive(Debug)]
pub struct FsSession {
	/// Its id on the connection.
	pub(super) id: u64,
	/// Its events and last open.
	tree:          Arc<Tree>,
	/// The connection.
	shared:        Arc<Shared>,
}

impl FsSession {
	/// Sends `request` to the engine.
	pub fn send(&self, request: fs::Request) {
		self.tree.note(&request);
		self.shared.send(&Request::Fs { id: self.id, request });
	}

	/// The next event that arrived, if any.
	pub fn try_recv(&self) -> Option<fs::Event> {
		self.tree.state.lock().events.pop_front()
	}

	/// Moves the session to `client`, a new connection to the same daemon
	/// (after [`Update::Lost`], a redial reached it again): the last
	/// [`fs::Request::Open`] goes out again, so [`fs::Event::Opened`]
	/// arrives as after the first, and so does a [`fs::Request::Resolve`]
	/// still unanswered. Whether it moved.
	pub fn reattach(&mut self, client: &Client) -> bool {
		if Arc::ptr_eq(&self.shared, &client.shared) {
			return false;
		}
		self.shared.subsystems().trees.remove(self.id);
		self.shared = Arc::clone(&client.shared);
		self.id = self
			.shared
			.subsystems()
			.trees
			.insert(Arc::clone(&self.tree));
		self.tree.reconnect(&self.shared, self.id);
		true
	}
}

impl Drop for FsSession {
	fn drop(&mut self) {
		self.shared.subsystems().trees.remove(self.id);
		self
			.shared
			.send(&Request::Fs { id: self.id, request: fs::Request::Close });
	}
}

impl Client {
	/// A Files tree session on the daemon's machine: its engine starts with
	/// the first request, its events arrive in the background and wake the
	/// window; dropping it ends the engine.
	pub fn fs_session(&self) -> FsSession {
		let tree = Arc::new(Tree::default());
		let id = self.shared.subsystems().trees.insert(Arc::clone(&tree));
		FsSession { id, tree, shared: Arc::clone(&self.shared) }
	}
}
