aiden_i18n::catalog! {
	domain: "aiden-css",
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
		let english = with_locale(Locale::EN, || {
			super::t("error.time_must_be_finite_and_nonnegative_positive_where")
		});
		let pseudo = with_locale(Locale::EN_XA, || {
			super::t("error.time_must_be_finite_and_nonnegative_positive_where")
		});
		assert_ne!(english, pseudo);
	}
}
