aiden_i18n::catalog! {
	domain: "board",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn english_catalog_is_valid() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_locale_changes_the_message() {
		use crate::Board;

		let english = with_locale(Locale::EN, || Board::template().to_markdown());
		let pseudo = with_locale(Locale::EN_XA, || Board::template().to_markdown());
		assert_eq!(english, "## Todo\n\n## Doing\n\n## Done\n");
		assert_ne!(english, pseudo);
		assert_eq!(with_locale(Locale::EN, || Board::parse(&pseudo).done_lane()), Some(2));
	}
}
