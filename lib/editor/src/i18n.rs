aiden_i18n::catalog! {
	domain: "aiden-editor",
	files: ["locales/data.toml", "locales/file.toml", "locales/markdown.toml", "locales/media.toml"],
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
			let size = crate::human_size(18_000_000);
			assert!(size.starts_with('['), "{size}");
			assert_ne!(size, "18 MB");
			assert!(size.contains("18"), "{size}");
		});
	}
}
