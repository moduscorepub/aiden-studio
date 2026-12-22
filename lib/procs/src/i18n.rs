aiden_i18n::catalog! {
	domain: "procs",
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
		let english = aiden_i18n::tr!("signal.synthetic");
		let pseudo = with_locale(Locale::EN_XA, || aiden_i18n::tr!("signal.synthetic"));
		assert_ne!(english, pseudo);
	}
}
