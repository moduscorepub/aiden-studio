aiden_i18n::catalog! {
	domain: "aiden-surface",
	files: [
		"locales/core.toml", "locales/kinds.toml", "locales/work-review.toml",
		"locales/work-review-inspector.toml", "locales/work-review-patch.toml",
	],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, tr, with_locale};

	#[test]
	fn catalog_and_pseudo_locale() {
		assert!(super::CATALOG.validate().is_ok());
		with_locale(Locale::EN, || {
			assert_eq!(tr!("page.diff_gap", count = 1), "⋯ 1 unchanged line");
			assert_eq!(tr!("page.diff_gap", count = 2), "⋯ 2 unchanged lines");
		});
		with_locale(Locale::EN_XA, || {
			let label = tr!("page.diff_gap", count = 2);
			assert!(label.starts_with('['), "{label}");
			assert!(label.contains('2'), "{label}");
			assert_ne!(label, "⋯ 2 unchanged lines");
		});
	}
}
