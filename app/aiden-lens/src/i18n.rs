aiden_i18n::catalog! {
	domain: "lens",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn catalog_is_valid() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_locale_translates_text() {
		let english = with_locale(Locale::EN, || crate::docs::FAMILY.title());
		let pseudo = with_locale(Locale::EN_XA, || crate::docs::FAMILY.title());
		assert_eq!(english, "Documentation");
		assert_ne!(english, pseudo);
	}

	#[test]
	fn plural_counts_keep_the_raw_english_number_format() {
		with_locale(Locale::EN, || {
			assert_eq!(aiden_i18n::tr!("counts.files", count = 1), "1 file");
			assert_eq!(aiden_i18n::tr!("counts.files", count = 1000), "1000 files");
		});
	}
}
