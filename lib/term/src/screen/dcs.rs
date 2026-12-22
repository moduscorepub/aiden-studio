//! DCS strings: DECRQSS, XTGETTCAP, synchronized-update BSU/ESU, kitty's
//! remote-control framing, `kitten ssh`'s requests and a `tmux -CC`
//! client's control mode.

use super::Screen;

/// What a `tmux -CC` client in control mode wrote (the DCS string
/// `ESC P 1000 p` … ST), for the embedder running it
/// ([`Screen::take_tmux_control`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmuxControl {
	/// Control mode began.
	Begin,
	/// Protocol lines as tmux wrote them; a line may span two of these.
	Data(Vec<u8>),
	/// Control mode ended (the string's ST).
	End,
}

/// A screen's side of a `tmux -CC` client in control mode.
#[derive(Debug, Default)]
pub(super) struct TmuxState {
	/// The embedder takes what it writes ([`Screen::set_tmux_control`]);
	/// else it is dropped, as other screens drop unknown DCS strings.
	wanted: bool,
	/// Control mode began and has not ended.
	active: bool,
	/// What was heard since the embedder last took it, oldest first.
	heard:  Vec<TmuxControl>,
}

impl Screen {
	/// Whether the embedder takes what a `tmux -CC` client writes in control
	/// mode ([`Screen::take_tmux_control`]): only the one that owns the
	/// program's pseudoterminal does.
	pub fn set_tmux_control(&mut self, on: bool) {
		self.host.tmux.wanted = on;
		if !on {
			self.host.tmux.heard.clear();
		}
	}

	/// What a `tmux -CC` client wrote in control mode since the last call,
	/// oldest first.
	pub fn take_tmux_control(&mut self) -> Vec<TmuxControl> {
		std::mem::take(&mut self.host.tmux.heard)
	}

	/// A chunk of control mode (`end`: its last).
	pub(super) fn tmux_control_heard(&mut self, data: &[u8], end: bool) {
		let tmux = &mut self.host.tmux;
		if !tmux.wanted {
			return;
		}
		if !tmux.active {
			tmux.active = true;
			tmux.heard.push(TmuxControl::Begin);
		}
		if !data.is_empty() {
			match tmux.heard.last_mut() {
				Some(TmuxControl::Data(bytes)) => bytes.extend_from_slice(data),
				_ => tmux.heard.push(TmuxControl::Data(data.to_vec())),
			}
		}
		if end {
			tmux.active = false;
			tmux.heard.push(TmuxControl::End);
		}
	}
}

impl Screen {
	/// A DCS string (every byte after `ESC P`, without the `ESC \`).
	pub(super) fn dcs_dispatch(&mut self, data: &[u8]) {
		if data.len() < 2 {
			return;
		}
		match (data[0], data[1]) {
			// DECRQSS (`DCS $ q …`) and XTGETTCAP (`DCS + q …`).
			(b'$', b'q') => self.decrqss(&data[2..]),
			(b'+', b'q') => {
				let mut info = self.config.query.clone();
				info.with_screen(super::reports::KITTY_VERSION, &self.palette, &self.config);
				let reply = crate::terminfo::xtgettcap(&data[2..], &info);
				self.replies.extend_from_slice(&reply);
			},
			// BSU / ESU: mode 2026 as a DCS string.
			(b'=', b'1' | b'2') if data.len() > 2 && data[2] == b's' => {
				self.set_synchronized(data[1] == b'1');
			},
			_ => {
				if let Some(request) = crate::kitten::Request::parse(data) {
					self.kitten_request(request);
				} else if let Some(command) = data.strip_prefix(b"@kitty-cmd") {
					self.remote_control(command);
				}
			},
		}
	}
}
