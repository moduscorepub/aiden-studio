aiden_i18n::catalog! {
	domain: "aiden-effects",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};
	use aiden_ui::{Plugin, css::parse_value};

	use crate::{Effects, shape};

	#[test]
	fn catalog_validates() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn localizes_diagnostics_without_changing_css_function_names() {
		Effects::register();
		let diagnostic = || {
			parse_value(shape::property(), "shape-union(0px, round-rect(0 0 20px 20px / 4px / 9))")
				.unwrap_err()
				.message
		};
		let english = with_locale(Locale::EN, diagnostic);
		assert!(english.contains("round-rect exponent must be in [2, 8]"), "{english}");
		let pseudo = with_locale(Locale::EN_XA, diagnostic);
		assert!(pseudo.contains("round-rect"), "{pseudo}");
		assert_ne!(pseudo, english);
	}
}
