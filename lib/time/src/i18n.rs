aiden_i18n::catalog! {
	domain: "aiden-time",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use super::CATALOG;
	use crate::{Format, Unit, ago, ago_for};

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn explicit_and_active_locales() {
		let pseudo = with_locale(Locale::EN, || {
			assert_eq!(ago(7_200, 0, Format::PROSE), "2 hours ago");
			ago_for(&Locale::EN_XA, 7_200, 0, Format::PROSE)
		});
		assert!(pseudo.starts_with("[2 ħôüřš àğô"), "{pseudo}");
		with_locale(Locale::EN_XA, || {
			assert_eq!(ago(7_200, 0, Format::PROSE), pseudo);
			assert_eq!(ago(86_400, 0, Format::PROSE), "[ÿëšţëřðàÿ·]");
			assert_eq!(ago_for(&Locale::EN, 7_200, 0, Format::PROSE), "2 hours ago");
		});
	}

	#[test]
	fn grouping_is_only_used_in_prose() {
		let secs = 1_000 * 86_400;
		let compact = Format { max: Unit::Day, ..Format::COMPACT };
		let prose = Format { max: Unit::Day, ..Format::PROSE };
		assert_eq!(ago_for(&Locale::EN, secs, 0, compact), "1000d");
		assert_eq!(ago_for(&Locale::EN, secs, 0, prose), "1,000 days ago");
	}
}
