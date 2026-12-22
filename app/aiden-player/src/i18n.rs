aiden_i18n::catalog! {
	domain: "aiden-aiden-player",
	files: ["locales/messages.toml"],
}

/// Describes a snapshot rejected by the terminal decoder.
#[cfg(any(wasm, test))]
pub(crate) fn corrupt_keyframe(error: aiden_term::Corrupt) -> String {
	aiden_i18n::tr!("web.corrupt_keyframe", error = error.to_string())
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};
	use aiden_term::Corrupt;

	use super::{CATALOG, corrupt_keyframe};

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_localizes_keyframe_error_but_preserves_decoder_detail() {
		with_locale(Locale::EN, || {
			assert_eq!(corrupt_keyframe(Corrupt), format!("corrupt keyframe: {Corrupt}"));
		});
		with_locale(Locale::EN_XA, || {
			let error = corrupt_keyframe(Corrupt);
			assert!(error.starts_with('[') && error.contains(&Corrupt.to_string()), "{error}");
		});
	}
}
