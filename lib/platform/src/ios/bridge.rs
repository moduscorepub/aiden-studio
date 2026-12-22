//! What crosses the Live Activity bridge beside the calls themselves
//! (`live`): what `aiden_activity_start_or_update` answers, how long an ended
//! activity stays, and text as NUL-terminated UTF-8. It stands apart from
//! the calls, which need a device, so that it is tested everywhere.

use std::ffi::{CStr, CString, c_char};

use crate::{LiveActivityEnd, LiveActivityError};

/// What `aiden_activity_start_or_update` returned: 0 is shown, 1 to 5 the
/// errors in their order. A code this build does not know is a refusal,
/// never a success.
pub const fn outcome(code: i32) -> Result<(), LiveActivityError> {
	match code {
		0 => Ok(()),
		1 => Err(LiveActivityError::Unsupported),
		2 => Err(LiveActivityError::Disabled),
		3 => Err(LiveActivityError::Background),
		4 => Err(LiveActivityError::State),
		_ => Err(LiveActivityError::System),
	}
}

/// `aiden_activity_end`'s `dismiss_s`: how many seconds the final state
/// stays, 0 for gone at once.
pub const fn dismiss_s(end: LiveActivityEnd) -> u32 {
	match end {
		LiveActivityEnd::Now => 0,
		LiveActivityEnd::After(seconds) => seconds,
	}
}

/// `text` as the bridge reads it. Text with a NUL inside would arrive cut
/// short, and no grant id or content state has one:
/// [`LiveActivityError::State`].
pub fn outgoing(text: &str) -> Result<CString, LiveActivityError> {
	CString::new(text).map_err(|_| LiveActivityError::State)
}

/// A copy of the text a handler was called with, `None` for `NULL`. Bytes
/// that are not UTF-8 are replaced rather than refused: `NULL` has a meaning
/// of its own to every handler, which text must never take.
///
/// # Safety
/// `text` is null or points to a NUL-terminated string that stays valid for
/// the call.
pub unsafe fn incoming(text: *const c_char) -> Option<String> {
	if text.is_null() {
		return None;
	}
	// SAFETY: not null, so a NUL-terminated string valid for this call, as
	// the caller promises.
	let text = unsafe { CStr::from_ptr(text) };
	Some(text.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn each_code_is_its_error() {
		assert_eq!(outcome(0), Ok(()));
		assert_eq!(outcome(1), Err(LiveActivityError::Unsupported));
		assert_eq!(outcome(2), Err(LiveActivityError::Disabled));
		assert_eq!(outcome(3), Err(LiveActivityError::Background));
		assert_eq!(outcome(4), Err(LiveActivityError::State));
		assert_eq!(outcome(5), Err(LiveActivityError::System));
	}

	#[test]
	fn an_unknown_code_is_a_refusal() {
		for code in [6, -1, i32::MIN, i32::MAX] {
			assert_eq!(outcome(code), Err(LiveActivityError::System), "code {code}");
		}
	}

	#[test]
	fn an_ended_activity_stays_for_its_seconds() {
		assert_eq!(dismiss_s(LiveActivityEnd::Now), 0);
		assert_eq!(dismiss_s(LiveActivityEnd::After(240)), 240);
		assert_eq!(dismiss_s(LiveActivityEnd::After(0)), 0, "no time left is at once");
		assert_eq!(dismiss_s(LiveActivityEnd::After(u32::MAX)), u32::MAX);
	}

	#[test]
	fn text_crosses_as_its_bytes_and_a_nul() {
		let state = r#"{"state":"waiting","seq":41,"sealed":"é→"}"#;
		let crossed = outgoing(state).unwrap();
		assert_eq!(crossed.as_bytes(), state.as_bytes());
		assert_eq!(crossed.as_bytes_with_nul().last(), Some(&0));
		assert_eq!(outgoing("").unwrap().as_bytes_with_nul(), b"\0", "empty text crosses");
	}

	#[test]
	fn text_with_a_nul_inside_does_not_cross() {
		assert_eq!(outgoing("grant\0tail"), Err(LiveActivityError::State));
		assert_eq!(outgoing("\0"), Err(LiveActivityError::State));
		assert_eq!(outgoing("state\0"), Err(LiveActivityError::State), "nor at its end");
	}

	#[test]
	fn a_handlers_text_is_copied_and_null_is_none() {
		// SAFETY: NUL-terminated strings that outlive the calls, and null.
		let (token, empty, none) = unsafe {
			(incoming(c"0a1b2c".as_ptr()), incoming(c"".as_ptr()), incoming(std::ptr::null()))
		};
		assert_eq!(token.as_deref(), Some("0a1b2c"));
		assert_eq!(empty.as_deref(), Some(""), "empty text is not null");
		assert_eq!(none, None);
	}

	#[test]
	fn a_handlers_text_that_is_not_utf8_is_still_text() {
		let grant = c"gr\xffnt";
		// SAFETY: a NUL-terminated string that outlives the call.
		let copied = unsafe { incoming(grant.as_ptr()) };
		assert_eq!(copied.as_deref(), Some("gr\u{fffd}nt"));
	}
}
