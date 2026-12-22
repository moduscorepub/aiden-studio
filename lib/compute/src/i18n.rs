aiden_i18n::catalog! {
	domain: "aiden-compute",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use super::CATALOG;
	use crate::Error;

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn localizes_errors_without_changing_provider_details() {
		let error = Error::Api { status: 503, code: -42, message: "Provider message".into() };
		let english = with_locale(Locale::EN, || error.to_string());
		assert_eq!(english, "E2B HTTP 503 (-42): Provider message");
		let pseudo = with_locale(Locale::EN_XA, || error.to_string());
		assert!(pseudo.starts_with('['), "{pseudo}");
		assert!(pseudo.contains("503 (-42): Provider message"), "{pseudo}");
	}
}
