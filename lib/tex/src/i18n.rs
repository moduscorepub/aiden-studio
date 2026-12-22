aiden_i18n::catalog! {
	domain: "aiden-tex",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	#[test]
	fn validates_catalog() {
		super::CATALOG.validate().unwrap();
	}

	#[test]
	fn parser_error_preserves_tex_source_in_active_locale() {
		let diagnostic = || {
			crate::parse::parse(r"\begin{matrix}a")
				.unwrap_err()
				.to_string()
		};
		assert_eq!(with_locale(Locale::EN, diagnostic), r"missing `\end{matrix}` at byte 0");
		let pseudo = with_locale(Locale::EN_XA, diagnostic);
		assert!(pseudo.starts_with('[') && pseudo.ends_with(']'), "{pseudo}");
		assert!(pseudo.contains(r"`\end{matrix}`"), "{pseudo}");
		assert!(!pseudo.contains("missing") && !pseudo.contains("at byte"), "{pseudo}");
	}
}
