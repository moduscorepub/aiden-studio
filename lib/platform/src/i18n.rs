aiden_i18n::catalog! {
	domain: "aiden-platform",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, tr, with_locale};

	#[test]
	fn catalog_is_valid() {
		assert!(super::CATALOG.validate().is_ok());
	}

	#[test]
	fn english_fallback_keeps_menu_labels_and_app_names() {
		let unshipped = Locale::parse("sw-KE").unwrap();
		for locale in [Locale::EN, unshipped] {
			with_locale(locale, || {
				assert_eq!(tr!("menu.edit"), "&Edit");
				assert_eq!(tr!("menu.about", app = "Fish & Chips"), "About Fish & Chips");
				assert_eq!(crate::reveal_label(), crate::REVEAL);
				assert_eq!(crate::in_file_manager_label("Open"), crate::in_file_manager!("Open"));
			});
		}
		let fr_ca = Locale::parse("fr-CA").unwrap();
		with_locale(fr_ca, || {
			assert_eq!(tr!("menu.edit"), "&Édition");
		});
	}

	#[test]
	fn pseudo_locale_applies_to_platform_strings() {
		with_locale(Locale::EN_XA, || {
			assert_ne!(crate::menu::Submenu::edit_menu().label, "&Edit");
			assert!(tr!("menu.about", app = "Fish & Chips").contains("Fish & Chips"));
		});
	}
}
