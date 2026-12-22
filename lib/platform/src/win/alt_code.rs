//! Windows Alt codes: while Alt alone is held, numeric-keypad digits spell a
//! character code that releasing Alt types. A leading 0 picks the ANSI code
//! page, otherwise the OEM one (CP437's ☺…▼ for 1–31 and ⌂ for 127); like
//! Windows, only the code modulo 256 counts. Platform-independent so it is
//! tested on every host; decoding the byte is the Windows host's.

/// The code page an Alt code's byte is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodePage {
	/// The OEM (console) code page: codes typed without a leading 0.
	Oem,
	/// The ANSI code page: codes typed with a leading 0.
	Ansi,
}

/// A finished Alt code: the byte to decode and its code page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code {
	/// Code page of [`byte`](Self::byte).
	pub page: CodePage,
	/// The typed number modulo 256.
	pub byte: u8,
}

/// An Alt code being typed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AltCode {
	/// The code so far; `None` before the first digit.
	code: Option<Code>,
}

impl AltCode {
	/// Appends a keypad `digit` (`0..=9`); the first one chooses the code
	/// page.
	pub fn digit(&mut self, digit: u8) {
		debug_assert!(digit <= 9, "not a decimal digit: {digit}");
		let page = if digit == 0 {
			CodePage::Ansi
		} else {
			CodePage::Oem
		};
		let code = self.code.get_or_insert(Code { page, byte: 0 });
		// Modulo 256 throughout equals the whole number modulo 256.
		code.byte = code.byte.wrapping_mul(10).wrapping_add(digit);
	}

	/// Whether a digit has been typed since the last
	/// [`finish`](Self::finish) or [`cancel`](Self::cancel).
	pub const fn composing(self) -> bool {
		self.code.is_some()
	}

	/// Alt was released: the typed code (`None` without digits), starting
	/// over.
	pub const fn finish(&mut self) -> Option<Code> {
		self.code.take()
	}

	/// Another key interrupted the code: drops it.
	pub const fn cancel(&mut self) {
		self.code = None;
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The code `digits` compose.
	fn typed(digits: &[u8]) -> Option<Code> {
		let mut alt = AltCode::default();
		for &digit in digits {
			alt.digit(digit);
		}
		alt.finish()
	}

	#[test]
	fn leading_zero_picks_the_ansi_page() {
		assert_eq!(typed(&[3, 0]), Some(Code { page: CodePage::Oem, byte: 30 }));
		assert_eq!(typed(&[0, 1, 6, 9]), Some(Code { page: CodePage::Ansi, byte: 169 }));
		assert_eq!(typed(&[0]), Some(Code { page: CodePage::Ansi, byte: 0 }));
	}

	#[test]
	fn codes_wrap_modulo_256() {
		assert_eq!(typed(&[2, 5, 6]), Some(Code { page: CodePage::Oem, byte: 0 }));
		assert_eq!(typed(&[1, 2, 8, 6]), Some(Code { page: CodePage::Oem, byte: 6 }));
		assert_eq!(
			typed(&[9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9]),
			Some(Code { page: CodePage::Oem, byte: (999_999_999_999u64 % 256) as u8 })
		);
	}

	#[test]
	fn finish_and_cancel_start_over() {
		let mut alt = AltCode::default();
		assert_eq!(alt.finish(), None, "Alt alone types nothing");
		alt.digit(6);
		alt.digit(5);
		assert!(alt.composing());
		alt.cancel();
		assert!(!alt.composing());
		alt.digit(0);
		alt.digit(6);
		alt.digit(5);
		assert_eq!(alt.finish(), Some(Code { page: CodePage::Ansi, byte: 65 }));
		alt.digit(6);
		assert_eq!(alt.finish(), Some(Code { page: CodePage::Oem, byte: 6 }), "fresh code page");
	}
}
