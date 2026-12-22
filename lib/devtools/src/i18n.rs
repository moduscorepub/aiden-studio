aiden_i18n::catalog! {
	domain: "aiden-devtools",
	files: [
		"locales/author.toml",
		"locales/capture.toml",
		"locales/diagnostics.toml",
		"locales/inspect.toml",
		"locales/shell.toml",
	],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn catalog_validates() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn localizes_devtools() {
		with_locale(Locale::EN_XA, || {
			assert_ne!(aiden_i18n::tr!("shell.name"), "DevTools");
			let title = aiden_i18n::tr!("shell.title", title = "Example");
			assert_ne!(title, "DevTools — Example");
			assert!(title.contains("Example"));
		});
	}
}
