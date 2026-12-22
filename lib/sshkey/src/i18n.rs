aiden_i18n::catalog! {
	domain: "aiden-sshkey",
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
	fn localizes_errors_without_changing_the_algorithm_identifier() {
		let error = Error::Unsupported("ssh-dss".into());
		let english = with_locale(Locale::EN, || error.to_string());
		assert_eq!(english, "ssh-dss keys are not supported");
		let pseudo = with_locale(Locale::EN_XA, || error.to_string());
		assert!(pseudo.starts_with("[ssh-dss "), "{pseudo}");
		assert_ne!(pseudo, format!("[{english}]"));
	}
}
