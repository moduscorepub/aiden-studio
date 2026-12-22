//! Profile recordings on the daemon's machine ([`Client::profile_session`]).

use super::*;

/// What a [`ProfileSession`] shares with the reader.
#[derive(Debug, Default)]
pub(super) struct Followed {
	/// Its replies and the request a reconnect sends again.
	state: Mutex<FollowedState>,
}

/// What a [`Followed`] guards.
#[derive(Debug, Default)]
struct FollowedState {
	/// Replies not taken yet.
	news: VecDeque<crate::daemon::profile::ProfileReply>,
	/// Sent again after a reconnect: the `Record` until the host answered,
	/// then a `Watch` of its key.
	last: Option<crate::daemon::profile::ProfileRequest>,
}

impl Followed {
	/// Files a reply ([`crate::daemon::profile::ProfileReply`] JSON); the first
	/// turns a `Record` to replay into a `Watch`.
	pub(super) fn file(&self, id: u64, json: &str) {
		use crate::daemon::profile::{ProfileReply, ProfileRequest};
		match serde_json::from_str::<ProfileReply>(json) {
			Ok(reply) => {
				let mut state = self.state.lock();
				if let Some(ProfileRequest::Record { key, .. }) = state.last {
					state.last = Some(ProfileRequest::Watch { key });
				}
				// The host followed nothing: nothing to replay.
				if matches!(reply, ProfileReply::Unknown | ProfileReply::Refused(_)) {
					state.last = None;
				}
				state.news.push_back(reply);
			},
			Err(error) => tracing::warn!(id, %error, "malformed profile reply"),
		}
	}

	/// Sends session `id` on `shared` the last `Record` or `Watch` again.
	pub(super) fn reconnect(&self, shared: &Shared, id: u64) {
		let last = self.state.lock().last.clone();
		if let Some(last) = last {
			send_profile(shared, id, &last);
		}
	}
}

/// Sends profile session `id` `request` ([`Request::Profile`]).
fn send_profile(shared: &Shared, id: u64, request: &crate::daemon::profile::ProfileRequest) {
	match serde_json::to_string(request) {
		Ok(json) => shared.send(&Request::Profile { id, json }),
		Err(error) => tracing::warn!(id, %error, "cannot encode a profile request"),
	}
}

/// A profile recording on the daemon's machine ([`Client::profile_session`]).
///
/// The recording belongs to the host, under its key: it goes on when the
/// session drops, the link drops or the window closes. Its replies arrive
/// in the background ([`ProfileSession::take_news`]). A network link that
/// reconnects re-sends the last `Record` (until the host answered) or
/// `Watch`; [`ProfileSession::reattach`] moves the session to the next
/// connection.
#[derive(Debug)]
pub struct ProfileSession {
	/// Its id on the connection.
	id:       u64,
	/// What arrived for it.
	followed: Arc<Followed>,
	/// The connection.
	shared:   Arc<Shared>,
}

impl ProfileSession {
	/// Records `pid` (`process`) for up to `secs` under `key`; the host
	/// removes `forget`, the block's previous file, when it recorded it.
	pub fn record(
		&self,
		key: crate::daemon::profile::Key,
		pid: u32,
		process: String,
		secs: u32,
		forget: Option<String>,
	) {
		let record =
			crate::daemon::profile::ProfileRequest::Record { key, pid, process, secs, forget };
		send_profile(&self.shared, self.id, &record);
		self.followed.state.lock().last = Some(record);
	}

	/// Follows the recording under `key`.
	pub fn watch(&self, key: crate::daemon::profile::Key) {
		let watch = crate::daemon::profile::ProfileRequest::Watch { key };
		send_profile(&self.shared, self.id, &watch);
		self.followed.state.lock().last = Some(watch);
	}

	/// Ends the recording's sampling now; what was sampled is kept.
	pub fn stop(&self) {
		send_profile(&self.shared, self.id, &crate::daemon::profile::ProfileRequest::Stop);
	}

	/// Drops the recording and its file.
	pub fn cancel(&self) {
		send_profile(&self.shared, self.id, &crate::daemon::profile::ProfileRequest::Cancel);
		self.followed.state.lock().last = None;
	}

	/// What the host reported since the last call.
	pub fn take_news(&self) -> Vec<crate::daemon::profile::ProfileReply> {
		self.followed.state.lock().news.drain(..).collect()
	}

	/// Moves the session to `client`, a new connection to the same daemon
	/// (after [`Update::Lost`], a redial reached it again): the last
	/// `Record` or `Watch` goes out again.
	pub fn reattach(&mut self, client: &Client) {
		if Arc::ptr_eq(&self.shared, &client.shared) {
			return;
		}
		self.shared.subsystems().profiles.remove(self.id);
		self.shared = Arc::clone(&client.shared);
		self.id = self
			.shared
			.subsystems()
			.profiles
			.insert(Arc::clone(&self.followed));
		self.followed.reconnect(&self.shared, self.id);
	}
}

impl Drop for ProfileSession {
	fn drop(&mut self) {
		self.shared.subsystems().profiles.remove(self.id);
		send_profile(&self.shared, self.id, &crate::daemon::profile::ProfileRequest::Close);
	}
}

impl Client {
	/// A session following one of the daemon's profile recordings: it
	/// starts one ([`ProfileSession::record`]) or follows another window's
	/// ([`ProfileSession::watch`]); dropping it stops following.
	pub fn profile_session(&self) -> ProfileSession {
		let followed = Arc::new(Followed::default());
		let id = self
			.shared
			.subsystems()
			.profiles
			.insert(Arc::clone(&followed));
		ProfileSession { id, followed, shared: Arc::clone(&self.shared) }
	}
}
