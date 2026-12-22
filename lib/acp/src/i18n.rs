aiden_i18n::catalog! {
	domain: "aiden-acp",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn validates() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_localizes() {
		with_locale(Locale::EN_XA, || {
			let text = aiden_i18n::tr!("error.missing_pipes");
			assert!(text.starts_with('['), "{text}");
			assert_ne!(text, "its pipes are missing");
		});
	}
}
