aiden_i18n::catalog! {
	domain: "term",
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
		let english = with_locale(Locale::EN, || crate::PromptShape::Rounded.title());
		let pseudo = with_locale(Locale::EN_XA, || crate::PromptShape::Rounded.title());
		assert_eq!(english, "Rounded");
		assert_ne!(english, pseudo);
	}
}
