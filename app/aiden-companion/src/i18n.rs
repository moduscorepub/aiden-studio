aiden_i18n::catalog! {
	domain: "aiden-companion",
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
			let text = aiden_i18n::tr!("status.stopped");
			assert!(text.starts_with('['), "{text}");
			assert_ne!(text, "Stopped");
		});
	}
}
