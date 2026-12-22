aiden_i18n::catalog! {
	domain: "aiden-textbuf",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use super::CATALOG;

	#[test]
	fn validates_catalog() {
		CATALOG.validate().unwrap();
	}

	#[test]
	fn display_uses_active_locale() {
		use aiden_i18n::{Locale, with_locale};

		use crate::{change::ChangeError, encoding::Eol};

		let error = ChangeError::OutOfBounds { range: 2..5, base_len: 3 };
		with_locale(Locale::EN, || {
			assert_eq!(error.to_string(), "edit 2..5 is past the end (3 bytes)");
			assert_eq!(Eol::Mixed.localized_label(), "Mixed");
		});
		with_locale(Locale::EN_XA, || {
			let pseudo = error.to_string();
			assert!(pseudo.starts_with('[') && pseudo.contains("2..5"), "{pseudo}");
			assert!(Eol::Mixed.localized_label().starts_with('['));
			assert_eq!(Eol::CrLf.localized_label(), "CRLF");
		});
	}
}
