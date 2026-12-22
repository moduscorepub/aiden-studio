aiden_i18n::catalog! {
	domain: "aiden-screen",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use crate::proto::DecodeError;

	#[test]
	fn validates_catalog() {
		super::CATALOG.validate().unwrap();
	}

	#[test]
	fn decode_error_uses_active_locale() {
		assert_eq!(
			with_locale(Locale::EN, || DecodeError::Malformed.to_string()),
			"malformed screen message"
		);
		let pseudo = with_locale(Locale::EN_XA, || DecodeError::Malformed.to_string());
		assert!(pseudo.starts_with('[') && pseudo.ends_with(']'), "{pseudo}");
	}

	#[cfg(desktop)]
	#[test]
	fn synthetic_display_localizes_name_but_not_wire_id() {
		let english = with_locale(Locale::EN, crate::synthetic::displays);
		let pseudo = with_locale(Locale::EN_XA, crate::synthetic::displays);
		assert_eq!(english[0].name, "Synthetic Display");
		assert_eq!(english[0].id, "synthetic");
		assert_eq!(pseudo[0].id, english[0].id);
		assert!(pseudo[0].name.starts_with('[') && pseudo[0].name.ends_with(']'));
	}
}
