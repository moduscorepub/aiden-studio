aiden_i18n::catalog! {
	domain: "aiden-aiden-console",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use crate::unsupported_platform;

	#[test]
	fn validates_catalog() {
		super::CATALOG.validate().unwrap();
	}
	#[test]
	fn launcher_message_preserves_command_names() {
		assert_eq!(
			with_locale(Locale::EN, unsupported_platform),
			"aiden-console is Aiden's Windows console launcher (aiden.com); run aiden itself here",
		);
		let pseudo = with_locale(Locale::EN_XA, unsupported_platform);
		assert!(pseudo.starts_with('[') && pseudo.ends_with(']'), "{pseudo}");
		assert!(pseudo.contains("aiden-console") && pseudo.contains("aiden.com"), "{pseudo}");
		assert!(!pseudo.contains("run aiden itself here"), "{pseudo}");
	}
}
