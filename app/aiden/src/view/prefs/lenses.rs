//! The Lenses page: a section per family of built-in command lenses
//! ([`aiden_lens::FAMILIES`]), a row per lens (what it shows, the
//! commands it reads) with the switch that keeps it off
//! ([`Settings::lenses_disabled`](crate::settings::Settings::lenses_disabled)).

use aiden_kit::prefs::{self as kit, row, section};
use aiden_ui::Document;
use aiden_lens::FAMILIES;

use super::AidenPrefsModel;

/// Builds the page.
pub fn build(doc: &mut Document, prefs: kit::Prefs, model: &mut AidenPrefsModel) {
	for family in FAMILIES {
		let title = family.title();
		let sec = section(doc, prefs, &title);
		for lens in family.lenses {
			let name = lens.name();
			let ctl = row(doc, prefs, sec, &name, &lens.commands());
			let label = aiden_i18n::tr!(
				"prefs.lenses.title_name",
				title = aiden_i18n::Arg::display(&(title)),
				name = aiden_i18n::Arg::display(&(name))
			);
			super::off_switch(doc, prefs, model, ctl, &label, lens.id.to_owned(), |s| {
				&mut s.lenses_disabled
			});
		}
	}
}
