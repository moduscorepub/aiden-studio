aiden_i18n::catalog! {
	domain: "aiden-kit",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};
	use aiden_ui::Document;

	use super::CATALOG;
	use crate::chrome::controls::{Controls, WindowControls};

	#[test]
	fn validates_catalog() {
		assert!(CATALOG.validate().is_ok());
	}

	#[test]
	fn pseudo_localizes_window_controls() {
		for locale in [Locale::EN, Locale::EN_XA] {
			with_locale(locale.clone(), || {
				let mut doc = Document::new();
				let mut controls = WindowControls::default();
				controls.force(&mut doc, Controls::Buttons);
				let close = doc.query_all(".csd-close").expect("a valid selector")[0];
				let title = doc
					.attr(close, "title")
					.and_then(|attr| attr.text())
					.unwrap();
				let label = doc
					.attr(close, "aria-label")
					.and_then(|attr| attr.text())
					.unwrap();
				assert_eq!(title, label);
				if locale == Locale::EN {
					assert_eq!(label, "Close");
				} else {
					assert!(label.starts_with('[') && label.ends_with(']'), "{label}");
				}
			});
		}
	}

	#[test]
	fn pseudo_localizes_label() {
		use crate::caret::CaretShape;

		with_locale(Locale::EN, || assert_eq!(CaretShape::Block.label(), "Block"));
		with_locale(Locale::EN_XA, || {
			let label = CaretShape::Block.label();
			assert!(label.starts_with('[') && label.ends_with(']'), "{label}");
		});
	}
}
