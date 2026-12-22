aiden_i18n::catalog! {
	domain: "aiden-text",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use super::CATALOG;

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_locale_changes_text() {
		let english = with_locale(Locale::EN, || super::t("error.cannot_read_font"));
		let pseudo = with_locale(Locale::EN_XA, || super::t("error.cannot_read_font"));
		assert_ne!(english, pseudo);
	}
}
