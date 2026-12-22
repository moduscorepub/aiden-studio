aiden_i18n::catalog! {
	domain: "aiden-model",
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
			for (text, english) in [
				(aiden_i18n::tr!("fence.reset_view_hint"), "Reset view  Double-click"),
				(crate::Navigate::Examine.label(), "Examine"),
			] {
				assert!(text.starts_with('['), "{text}");
				assert_ne!(text, english);
			}
		});
	}
}
