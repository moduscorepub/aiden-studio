aiden_i18n::catalog! {
	domain: "aiden-termview",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, tr, with_locale};

	#[test]
	fn catalog_and_pseudo_locale() {
		assert!(super::CATALOG.validate().is_ok());
		with_locale(Locale::EN, || {
			assert_eq!(tr!("grid.lines_below", count = 1), "1 line below");
			assert_eq!(tr!("grid.lines_below", count = 2), "2 lines below");
		});
		with_locale(Locale::EN_XA, || {
			let label = tr!("grid.lines_below", count = 2);
			assert!(label.starts_with('['), "{label}");
			assert!(label.contains('2'), "{label}");
			assert_ne!(label, "2 lines below");
		});
	}
}
