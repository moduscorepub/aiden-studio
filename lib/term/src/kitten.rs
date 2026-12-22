//! The terminal's side of what `kitten ssh` (kitty's ssh kitten) asks of it.
//!
//! `kitten ssh` runs ssh with a bootstrap script for the host and talks to the
//! terminal in `DCS @kitty-<kind>|<payload> ST` strings, which
//! [`crate::Screen`] collects as [`Request`]s and [`crate::Terminal`] answers
//! for a program on its own pseudoterminal:
//!
//! - `@kitty-ssh|` asks for the data the bootstrap installs on the host
//!   (terminfo, shell integration, settings). The kitten left it in a POSIX
//!   shared memory object with a password; the terminal types it back as lines
//!   the script reads ([`ssh_data`]).
//! - `@kitty-ask|` comes from the kitten's askpass: ssh wants a password, a
//!   passphrase or a yes or no, and the question waits in a shared memory
//!   object for the answer. Where kitty opens an overlay, the terminal asks on
//!   the screen itself ([`Ask`]).
//! - `@kitty-echo|` asks for a few digits back, which tell the kitten that its
//!   input is drained once ssh ends ([`echo`]).
//!
//! Without answers, the bootstrap and the askpass wait forever: `kitten ssh`
//! hangs with an empty screen.
//!
//! The formats follow the ssh kitten's protocol. Where kitty takes a request
//! on trust, this checks more, since any program's output can make one: the
//! object must be named as the kitten names it (`kssh-…`, `askpass-…`), be
//! this user's and be closed to everyone else, and the data object is unlinked
//! only once its password matched. The request id kitty compares with the
//! window's `KITTY_PID-KITTY_WINDOW_ID` is not compared: both change when a
//! daemon hands its panes to its successor, and the password in the user's own
//! object is what proves the request genuine.

#[cfg(native)]
mod answer;

#[cfg(all(test, unix))]
pub(crate) use self::answer::fixtures;
#[cfg(unix)]
pub(crate) use self::answer::{Ask, Outcome};
#[cfg(native)]
pub(crate) use self::answer::{echo, ssh_data};

/// Longest payload a request may carry; real ones are a few hundred bytes.
const MAX_PAYLOAD: usize = 4096;

/// A request from `kitten ssh`, as its DCS string carried it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Request {
	/// `@kitty-ssh|`: the base64 of `id=…:pwfile=…:pw=…`.
	Ssh(Vec<u8>),
	/// `@kitty-ask|`: the name of the object holding the question.
	Ask(Vec<u8>),
	/// `@kitty-echo|`: the base64 of the digits to send back.
	Echo(Vec<u8>),
}

impl Request {
	/// The request a DCS string (the bytes after `ESC P`) makes, if any.
	pub(crate) fn parse(dcs: &[u8]) -> Option<Self> {
		let rest = dcs.strip_prefix(b"@kitty-")?;
		let bar = rest.iter().position(|&b| b == b'|')?;
		let (kind, payload) = (&rest[..bar], &rest[bar + 1..]);
		if payload.len() > MAX_PAYLOAD {
			return None;
		}
		match kind {
			b"ssh" => Some(Self::Ssh(payload.to_vec())),
			b"ask" => Some(Self::Ask(payload.to_vec())),
			b"echo" => Some(Self::Echo(payload.to_vec())),
			_ => None,
		}
	}
}

#[cfg(test)]
mod tests {
	use super::Request;

	#[test]
	fn requests_are_told_apart_by_kind() {
		assert_eq!(Request::parse(b"@kitty-ssh|aWQ9"), Some(Request::Ssh(b"aWQ9".to_vec())));
		assert_eq!(
			Request::parse(b"@kitty-ask|askpass-X"),
			Some(Request::Ask(b"askpass-X".to_vec()))
		);
		assert_eq!(Request::parse(b"@kitty-echo|MTI="), Some(Request::Echo(b"MTI=".to_vec())));
		// Remote control has no `|`; other kinds are not the kitten's.
		assert_eq!(Request::parse(br#"@kitty-cmd{"cmd":"ls|x"}"#), None);
		assert_eq!(Request::parse(b"@kitty-print|aGk="), None);
		let long = [b"@kitty-ssh|".as_slice(), &[b'A'; 4097]].concat();
		assert_eq!(Request::parse(&long), None);
	}
}
