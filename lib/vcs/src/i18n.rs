aiden_i18n::catalog! {
	domain: "aiden-vcs",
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
	fn localizes_git_errors_without_changing_the_path() {
		let error = Error::NotARepository { path: "/tmp/repository".into() };
		with_locale(Locale::EN, || {
			assert_eq!(error.to_string(), "not a repository: /tmp/repository");
		});
		with_locale(Locale::EN_XA, || {
			let message = error.to_string();
			assert!(message.starts_with('['));
			assert!(message.contains("/tmp/repository"));
		});
	}
}
