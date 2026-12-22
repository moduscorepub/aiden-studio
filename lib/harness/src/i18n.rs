aiden_i18n::catalog! {
	domain: "aiden-harness",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn catalog_validates() {
		super::CATALOG.validate().unwrap();
	}

	#[test]
	fn english_and_pseudo_locale() {
		let text = || aiden_i18n::tr!("scenario.invalid_locale", tag = "\"bad\"");
		assert_eq!(with_locale(Locale::EN, text), "locale: invalid locale tag \"bad\"");
		let pseudo = with_locale(Locale::EN_XA, text);
		assert!(pseudo.starts_with('['), "{pseudo}");
		assert_ne!(pseudo, "locale: invalid locale tag \"bad\"");
	}
}
