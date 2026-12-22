//! Replies to kitty graphics commands: the error codes, their message text, the
//! suppression rules of the `q` key and the `APC` framing.
//!
//! A reply is only ever sent when the command carried an image id (`i`) or an
//! image number (`I`), and `q=1` suppresses `OK` replies while `q=2` (or more)
//! suppresses failures as well.

use std::fmt::{Display, Write as _};

use super::command::{Action, Command};

/// The escape sequence bytes an `APC` reply is wrapped in.
pub const APC_PREFIX: &[u8] = b"\x1b_";
/// The string terminator an `APC` reply is wrapped in.
pub const APC_SUFFIX: &[u8] = b"\x1b\\";

/// A kitty graphics protocol error code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
	/// `EBADF`: a file or shared memory object could not be opened or read.
	EBadF,
	/// `EBADPNG`: the PNG data could not be decoded.
	EBadPng,
	/// `ECYCLE`: a relative placement would create a cycle.
	ECycle,
	/// `EFBIG`: too much image data was transmitted.
	EBig,
	/// `EILSEQ`: a chunked upload refers to an image that no longer exists.
	EIlseq,
	/// `EINVAL`: a key or a combination of keys is invalid.
	EInval,
	/// `ENODATA`: the transmitted data is shorter than the image it describes.
	ENoData,
	/// `ENOENT`: the image or frame referred to does not exist.
	ENoEnt,
	/// `ENOMEM`: not enough memory.
	ENoMem,
	/// `ENOPARENT`: a relative placement's parent does not exist.
	ENoParent,
	/// `ENOSPC`: the storage quota is full.
	ENoSpc,
	/// `ENOTSUP`: the operation is not supported on this platform (kitty uses
	/// this for shared memory objects on Windows).
	#[cfg_attr(unix, expect(dead_code, reason = "only the non-unix shared memory path builds it"))]
	ENotSup,
	/// `EPERM`: reading the file was refused for security reasons.
	EPerm,
	/// `ETOODEEP`: the chain of relative placements is too long.
	ETooDeep,
}

impl Code {
	/// The wire representation of the code.
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::EBadF => "EBADF",
			Self::EBadPng => "EBADPNG",
			Self::ECycle => "ECYCLE",
			Self::EBig => "EFBIG",
			Self::EIlseq => "EILSEQ",
			Self::EInval => "EINVAL",
			Self::ENoData => "ENODATA",
			Self::ENoEnt => "ENOENT",
			Self::ENoMem => "ENOMEM",
			Self::ENoParent => "ENOPARENT",
			Self::ENoSpc => "ENOSPC",
			Self::ENotSup => "ENOTSUP",
			Self::EPerm => "EPERM",
			Self::ETooDeep => "ETOODEEP",
		}
	}
}

/// The fields of a reply that identify the command it answers: at least one of
/// `id` and `image_number` must be non-zero for a reply to be sent at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplyHeader {
	/// `i`, the image id.
	pub(crate) id:           u32,
	/// `I`, the image number.
	pub(crate) image_number: u32,
	/// `p`, the placement id.
	pub(crate) placement_id: u32,
	/// `r`, the frame number, echoed for the animation actions.
	pub(crate) num_lines:    u32,
	/// The action, which decides whether the frame number is echoed.
	pub(crate) action:       Option<Action>,
	/// `q`, the response suppression level.
	pub(crate) quiet:        u32,
}

impl ReplyHeader {
	/// The header for a reply to `command`.
	pub const fn from_command(command: &Command) -> Self {
		Self {
			id:           command.id,
			image_number: command.image_number,
			placement_id: command.placement_id,
			num_lines:    command.num_lines,
			action:       command.action,
			quiet:        command.quiet,
		}
	}

	/// The header for the reply to an `a=q` query, which names only the id the
	/// client asked about.
	pub const fn for_query(id: u32, quiet: u32) -> Self {
		Self {
			id,
			image_number: 0,
			placement_id: 0,
			num_lines: 0,
			action: Some(Action::Query),
			quiet,
		}
	}
}

/// The response being built for one command: `OK`, or an error code and
/// message.
#[derive(Clone, Debug, Default)]
pub struct Reply {
	error: Option<String>,
}

impl Reply {
	/// A reply that starts out successful.
	pub fn new() -> Self {
		Self::default()
	}

	/// Record a failure, formatted as kitty does: `CODE:message`.
	pub fn fail(&mut self, code: Code, message: impl Display) {
		self.error = Some(format!("{}:{message}", code.as_str()));
	}

	/// Whether no failure has been recorded.
	pub const fn is_ok(&self) -> bool {
		self.error.is_none()
	}

	/// The complete `APC` reply bytes for this command, or `None` when kitty
	/// would stay silent: no id was given, `q` suppresses this kind of response,
	/// or the response is `OK` for a command that did not finish loading data.
	pub fn finish(&self, header: ReplyHeader, data_loaded: bool) -> Option<Vec<u8>> {
		let is_ok = self.is_ok();
		if header.quiet != 0 && (is_ok || header.quiet > 1) {
			return None;
		}
		if header.id == 0 && header.image_number == 0 {
			return None;
		}
		let message = if is_ok {
			if !data_loaded {
				return None;
			}
			"OK".to_string()
		} else {
			self.error.clone()?
		};
		let mut text = String::with_capacity(64 + message.len());
		text.push('G');
		if header.id != 0 {
			// Writing into a String cannot fail.
			let _ = write!(text, "i={}", header.id);
		}
		if header.image_number != 0 {
			let _ = write!(text, ",I={}", header.image_number);
		}
		if header.placement_id != 0 {
			let _ = write!(text, ",p={}", header.placement_id);
		}
		if header.num_lines != 0 && matches!(header.action, Some(Action::Frame | Action::Animate)) {
			let _ = write!(text, ",r={}", header.num_lines);
		}
		text.push(';');
		text.push_str(&message);
		let mut out = Vec::with_capacity(APC_PREFIX.len() + text.len() + APC_SUFFIX.len());
		out.extend_from_slice(APC_PREFIX);
		out.extend_from_slice(text.as_bytes());
		out.extend_from_slice(APC_SUFFIX);
		Some(out)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The reply as text; panics when there is no reply at all.
	fn text(reply: Option<Vec<u8>>) -> String {
		String::from_utf8_lossy(&reply.expect("a reply")).into_owned()
	}

	fn header() -> ReplyHeader {
		ReplyHeader {
			id:           7,
			image_number: 0,
			placement_id: 0,
			num_lines:    0,
			action:       Some(Action::Transmit),
			quiet:        0,
		}
	}

	#[test]
	fn ok_reply_is_a_full_apc() {
		let reply = Reply::new();
		assert_eq!(text(reply.finish(header(), true)), "\u{1b}_Gi=7;OK\u{1b}\\");
	}

	#[test]
	fn failure_reply_carries_the_code_and_message() {
		let mut reply = Reply::new();
		reply.fail(Code::ENoData, "Insufficient image data: 4 < 400");
		assert_eq!(
			text(reply.finish(header(), false)),
			"\u{1b}_Gi=7;ENODATA:Insufficient image data: 4 < 400\u{1b}\\"
		);
	}

	#[test]
	fn replies_need_an_id_or_number() {
		let mut reply = Reply::new();
		reply.fail(Code::EInval, "boom");
		let none = ReplyHeader { id: 0, image_number: 0, ..header() };
		assert!(reply.finish(none, false).is_none());
		let number_only = ReplyHeader { id: 0, image_number: 3, ..header() };
		assert_eq!(text(reply.finish(number_only, false)), "\u{1b}_G,I=3;EINVAL:boom\u{1b}\\");
	}

	#[test]
	fn ok_without_loaded_data_is_silent() {
		assert!(Reply::new().finish(header(), false).is_none());
	}

	#[test]
	fn quiet_suppresses_ok_only_at_one() {
		let ok = Reply::new();
		let mut failed = Reply::new();
		failed.fail(Code::ENoEnt, "nope");
		let q1 = ReplyHeader { quiet: 1, ..header() };
		let q2 = ReplyHeader { quiet: 2, ..header() };
		let q3 = ReplyHeader { quiet: 3, ..header() };
		assert!(ok.finish(q1, true).is_none());
		assert!(failed.finish(q1, false).is_some());
		assert!(ok.finish(q2, true).is_none());
		assert!(failed.finish(q2, false).is_none());
		assert!(failed.finish(q3, false).is_none());
	}

	#[test]
	fn header_fields_are_echoed_in_order() {
		let mut reply = Reply::new();
		reply.fail(Code::ENoEnt, "no such image");
		let header = ReplyHeader {
			id:           1,
			image_number: 2,
			placement_id: 3,
			num_lines:    0,
			action:       Some(Action::Put),
			quiet:        0,
		};
		assert_eq!(
			text(reply.finish(header, false)),
			"\u{1b}_Gi=1,I=2,p=3;ENOENT:no such image\u{1b}\\"
		);
	}

	#[test]
	fn frame_number_is_echoed_for_animation_actions() {
		let reply = Reply::new();
		let base = ReplyHeader {
			id:           1,
			image_number: 0,
			placement_id: 0,
			num_lines:    5,
			action:       Some(Action::Frame),
			quiet:        0,
		};
		assert_eq!(text(reply.finish(base, true)), "\u{1b}_Gi=1,r=5;OK\u{1b}\\");
		let put = ReplyHeader { action: Some(Action::Put), ..base };
		assert_eq!(text(reply.finish(put, true)), "\u{1b}_Gi=1;OK\u{1b}\\");
	}

	#[test]
	fn query_header_names_only_the_id() {
		let reply = Reply::new();
		assert_eq!(
			text(reply.finish(ReplyHeader::for_query(31, 0), true)),
			"\u{1b}_Gi=31;OK\u{1b}\\"
		);
	}

	#[test]
	fn codes_are_spelled_as_on_the_wire() {
		assert_eq!(Code::ENoData.as_str(), "ENODATA");
		assert_eq!(Code::EBadPng.as_str(), "EBADPNG");
		assert_eq!(Code::ENoParent.as_str(), "ENOPARENT");
		assert_eq!(Code::ETooDeep.as_str(), "ETOODEEP");
	}
}
