aiden_i18n::catalog! {
	domain: "aiden-canvas",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn english_values_keep_original_spelling_and_spacing() {
		with_locale(Locale::EN, || {
			assert_eq!(
				aiden_i18n::tr!("selection.shapes", count = 1234, digits = 1234),
				"1234 shapes"
			);
			assert_eq!(
				aiden_i18n::tr!("chrome.rectangle_hint", key = "R"),
				"Draw, or press R for a rectangle"
			);
		});
	}

	#[test]
	fn catalog_and_pseudo_locale() {
		assert!(super::CATALOG.validate().is_ok());
		with_locale(Locale::EN_XA, || {
			let label = crate::editor::Command::InsertImage.label();
			assert!(label.starts_with('['), "{label}");
			assert_ne!(label, "Insert image…");
		});
	}
}
