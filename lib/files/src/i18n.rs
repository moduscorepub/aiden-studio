aiden_i18n::catalog! {
	domain: "aiden-files",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use super::CATALOG;
	use crate::{
		ops::NameError,
		proto::{LIST_PERMISSION_DENIED, listing_error_message},
		status::Status,
	};

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn localizes_file_messages() {
		with_locale(Locale::EN_XA, || {
			assert!(NameError::Empty.to_string().starts_with('['));
			assert!(Status::Modified.localized_word().starts_with('['));
			assert!(listing_error_message(LIST_PERMISSION_DENIED).starts_with('['));
			assert_eq!(listing_error_message("external OS error"), "external OS error");
		});
	}
}
