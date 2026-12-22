//! Screen sharing sessions with the daemon's machine
//! ([`Client::screen_session`]): frames draw into a mirror, and optional
//! sound plays locally without going through the window's event queue.

use aiden_platform::audio::LiveOutput;
use aiden_screen::Speaker;

use super::*;

/// What a [`ScreenSession`] shares with the reader.
#[derive(Debug, Default)]
pub(super) struct Shown {
	/// Frames decode into it on the connection's thread.
	pub(super) mirror: Mirror,
	/// Its events, local sound playback and the open a reconnect sends again.
	state:             Mutex<ShownState>,
}

/// What a [`Shown`] guards besides its mirror.
#[derive(Debug, Default)]
struct ShownState {
	/// Pending events other than frames and sound packets.
	events:        VecDeque<screen::Event>,
	/// The last [`screen::Request::Open`], updated with the latest fit and
	/// audio settings so a reconnect can send it again.
	open:          Option<screen::Open>,
	/// The buffer that receives Opus packets and produces samples for playback.
	speaker:       Speaker,
	/// Local playback, started only once the host sends sound.
	output:        Option<LiveOutput>,
	/// Whether the last sound request was for a bitrate rather than silence.
	wants_sound:   bool,
	/// A failed output start leaves this session silent.
	output_failed: bool,
}

impl ShownState {
	fn want_sound(&mut self, wanted: bool) {
		if self.wants_sound && !wanted {
			self.output = None;
			self.speaker.clear();
		}
		self.wants_sound = wanted;
	}

	fn play(&mut self, seq: u64, data: &[u8]) {
		if !self.wants_sound || self.output_failed {
			return;
		}
		self.speaker.push(seq, data);
		if self.output.is_none() {
			let speaker = self.speaker.clone();
			match LiveOutput::start(
				screen::AUDIO_RATE,
				screen::AUDIO_CHANNELS,
				false,
				Box::new(move |out| {
					speaker.pull(out);
					true
				}),
			) {
				Ok(output) => self.output = Some(output),
				Err(error) => {
					tracing::warn!(%error, "cannot play screen sharing sound");
					self.output_failed = true;
					self.speaker.clear();
				},
			}
		}
	}
}

impl Shown {
	/// Files an event the host sent: frames decode into the mirror, sound
	/// plays locally if requested, and other events wait for
	/// [`ScreenSession::try_recv`].
	pub(super) fn file(&self, event: screen::Event) {
		if let screen::Event::Audio { seq, data } = event {
			self.state.lock().play(seq, &data);
		} else if let Some(event) = self.mirror.apply(event) {
			self.state.lock().events.push_back(event);
		}
	}

	/// Sends session `id` on `shared` the last open again, with the last
	/// fit and sound settings, and forgets sound packets from the old host
	/// session.
	pub(super) fn reconnect(&self, shared: &Shared, id: u64) {
		let state = self.state.lock();
		state.speaker.clear();
		if let Some(open) = &state.open {
			shared.send(&Request::Screen { id, request: screen::Request::Open(open.clone()) });
		}
	}
}

/// A screen sharing session with the daemon's machine
/// ([`Client::screen_session`]).
///
/// [`screen::Request`]s go to the host, [`screen::Event::Frame`]s decode
/// into the [`ScreenSession::mirror`] on the connection's thread, and
/// [`screen::Event::Audio`] packets play locally while sound is requested.
/// Other events wait for [`ScreenSession::try_recv`]. The daemon hosts at
/// most four sessions per connection (another open fails with
/// [`screen::Event::Failed`]). A network link that reconnects re-sends the
/// last [`screen::Request::Open`], updated with the latest fit and sound
/// settings. Once the connection is gone for good, requests go nowhere
/// and nothing arrives until [`ScreenSession::reattach`]. Dropping the
/// session stops playback and tells the host to release every held key
/// and button.
#[derive(Debug)]
pub struct ScreenSession {
	/// Its id on the connection.
	id:     u64,
	/// Its mirror, sound playback, events and last open.
	shown:  Arc<Shown>,
	/// The connection.
	shared: Arc<Shared>,
}

impl ScreenSession {
	/// Sends `request` to the host. A reconnect repeats the last
	/// [`screen::Request::Open`] with any subsequent [`screen::Request::Fit`]
	/// and [`screen::Request::Audio`] settings.
	pub fn send(&self, request: screen::Request) {
		// Keep changes to the remembered open ordered with reconnect's resend.
		let mut state = self.shown.state.lock();
		match &request {
			screen::Request::Open(open) => {
				state.want_sound(open.audio.is_some());
				state.open = Some(open.clone());
			},
			screen::Request::Fit(fit) => {
				if let Some(open) = state.open.as_mut() {
					open.fit = *fit;
				}
			},
			screen::Request::Audio(audio) => {
				state.want_sound(audio.is_some());
				if let Some(open) = state.open.as_mut() {
					open.audio = *audio;
				}
			},
			screen::Request::Close => {
				state.open = None;
				state.want_sound(false);
			},
			_ => {},
		}
		self.shared.send(&Request::Screen { id: self.id, request });
	}

	/// The host's screen as the frames received so far drew it.
	pub fn mirror(&self) -> &Mirror {
		&self.shown.mirror
	}

	/// The next event, if any. Frames go to the [`ScreenSession::mirror`]
	/// and sound packets go to playback instead.
	pub fn try_recv(&self) -> Option<screen::Event> {
		self.shown.state.lock().events.pop_front()
	}

	/// Moves the session to `client`, a new connection to the same daemon
	/// (after [`Update::Lost`], a redial reached it again): the last
	/// [`screen::Request::Open`] goes out again with the last fit and sound
	/// settings.
	pub fn reattach(&mut self, client: &Client) {
		if Arc::ptr_eq(&self.shared, &client.shared) {
			return;
		}
		self.shared.subsystems().screens.remove(self.id);
		self.shared = Arc::clone(&client.shared);
		self.id = self
			.shared
			.subsystems()
			.screens
			.insert(Arc::clone(&self.shown));
		self.shown.reconnect(&self.shared, self.id);
	}
}

impl Drop for ScreenSession {
	fn drop(&mut self) {
		self.shared.subsystems().screens.remove(self.id);
		self.send(screen::Request::Close);
	}
}

impl Client {
	/// A screen sharing session with the daemon's machine: it shares
	/// nothing until [`ScreenSession::send`] sends
	/// [`screen::Request::Open`]; frames decode into its
	/// [`ScreenSession::mirror`] in the background and the host's sound plays
	/// if requested. Dropping it ends the session.
	pub fn screen_session(&self) -> ScreenSession {
		let shown = Arc::new(Shown::default());
		let id = self.shared.subsystems().screens.insert(Arc::clone(&shown));
		ScreenSession { id, shown, shared: Arc::clone(&self.shared) }
	}
}
