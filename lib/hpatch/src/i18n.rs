aiden_i18n::catalog! {
	domain: "aiden-hpatch",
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
		let english =
			with_locale(Locale::EN, || super::t("error.the_patch_is_damaged_or_does_not_fit"));
		let pseudo =
			with_locale(Locale::EN_XA, || super::t("error.the_patch_is_damaged_or_does_not_fit"));
		assert_ne!(english, pseudo);
	}
}
