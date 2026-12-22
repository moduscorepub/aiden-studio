use aiden_hash::HashMap;

use crate::{
	Locale,
	format::{Arg, format_message, format_plural_form, pseudo_localize},
	parse::{CatalogEntries, ParseCatalogError, parse_json_entries, parse_toml_entries},
	plural,
};

/// A mutable set of translation catalogs for a plugin or runtime-loaded domain.
#[derive(Clone, Debug)]
pub struct Bundle {
	default_locale: Locale,
	locales:        HashMap<Locale, HashMap<String, Message>>,
}

#[derive(Clone, Debug)]
enum Message {
	Text(String),
	Plural(HashMap<String, String>),
}

impl Bundle {
	/// Creates an empty bundle with the given default locale.
	pub fn new(default_locale: Locale) -> Self {
		Self { default_locale, locales: HashMap::default() }
	}

	/// Returns the bundle's default locale.
	pub const fn default_locale(&self) -> &Locale {
		&self.default_locale
	}

	/// Changes the locale that is tried before falling back to English.
	pub fn set_default_locale(&mut self, locale: Locale) {
		self.default_locale = locale;
	}

	/// Inserts or replaces a string message.
	pub fn insert(&mut self, locale: &Locale, key: String, value: String) {
		self.messages_mut(locale).insert(key, Message::Text(value));
	}

	/// Inserts or replaces a map of string messages.
	pub fn insert_map(&mut self, locale: &Locale, entries: HashMap<String, String>) {
		if !entries.is_empty() {
			self.messages_mut(locale).extend(
				entries
					.into_iter()
					.map(|(key, value)| (key, Message::Text(value))),
			);
		}
	}

	/// Inserts or replaces a message with a table of plural forms.
	pub fn insert_plural(&mut self, locale: &Locale, key: String, forms: HashMap<String, String>) {
		self
			.messages_mut(locale)
			.insert(key, Message::Plural(forms));
	}

	/// Parses and adds the messages and plural forms from a TOML translation
	/// catalog.
	pub fn insert_toml(&mut self, locale: &Locale, text: &str) -> Result<usize, ParseCatalogError> {
		Ok(self.insert_entries(locale, parse_toml_entries(text)?))
	}

	/// Parses and adds the messages and plural forms from a JSON translation
	/// catalog.
	pub fn insert_json(&mut self, locale: &Locale, text: &str) -> Result<usize, ParseCatalogError> {
		Ok(self.insert_entries(locale, parse_json_entries(text)?))
	}

	/// Loads `<locale>.toml` and `<locale>.json` catalogs from a directory.
	/// Returns the number of entries read; invalid locale filenames are skipped.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn load_dir(&mut self, dir: &std::path::Path) -> std::io::Result<usize> {
		let mut catalogs = Vec::new();
		for entry in disk::entries(dir)? {
			if !entry.file_type()?.is_file() {
				continue;
			}
			let path = entry.path();
			let parse = match path.extension().and_then(std::ffi::OsStr::to_str) {
				Some("toml") => parse_toml_entries,
				Some("json") => parse_json_entries,
				_ => continue,
			};
			let Some(locale) = disk::locale(&path, path.file_stem()) else {
				continue;
			};
			let text = std::fs::read_to_string(&path)?;
			let entries = parse(&text).map_err(|error| disk::invalid_data(&path, error))?;
			catalogs.push((locale, entries));
		}
		Ok(catalogs
			.into_iter()
			.map(|(locale, entries)| self.insert_entries(&locale, entries))
			.sum())
	}

	/// Looks up a string or a plural table's `other` template using locale
	/// fallback.
	pub fn lookup(&self, locale: &Locale, key: &str) -> Option<&str> {
		self.find(locale, key, |message| match message {
			Message::Text(value) => Some(value.as_str()),
			Message::Plural(forms) => forms.get("other").map(String::as_str),
		})
	}

	/// Formats a message. A plural table uses the named `count` argument.
	pub fn translate(&self, locale: &Locale, key: &str, args: &[(&str, Arg<'_>)]) -> Option<String> {
		let count = args
			.iter()
			.find(|(name, _)| *name == "count")
			.map(|(_, value)| value);
		self.find(locale, key, |message| {
			let pattern = match message {
				Message::Text(value) => value,
				Message::Plural(forms) => plural_form(forms, locale, count)?,
			};
			let pseudo;
			let pattern = if locale.is_pseudo() {
				pseudo = pseudo_localize(pattern, locale.is_rtl());
				&pseudo
			} else {
				pattern
			};
			Some(match message {
				Message::Text(_) => format_message(locale, pattern, args),
				Message::Plural(_) => format_plural_form(locale, pattern, args, count),
			})
		})
	}

	/// Returns whether the bundle contains a string or plural entry after
	/// fallback.
	pub fn has(&self, locale: &Locale, key: &str) -> bool {
		self.find(locale, key, Some).is_some()
	}

	/// Lists the locales loaded into the bundle, in tag order.
	pub fn locales(&self) -> Vec<Locale> {
		let mut locales: Vec<_> = self.locales.keys().cloned().collect();
		locales.sort_unstable();
		locales
	}

	fn insert_entries(&mut self, locale: &Locale, entries: CatalogEntries) -> usize {
		let count = entries.messages.len() + entries.plurals.len();
		if count != 0 {
			let messages = self.messages_mut(locale);
			messages.extend(
				entries
					.messages
					.into_iter()
					.map(|(key, value)| (key, Message::Text(value))),
			);
			messages.extend(
				entries
					.plurals
					.into_iter()
					.map(|(key, forms)| (key, Message::Plural(forms))),
			);
		}
		count
	}

	fn messages_mut(&mut self, locale: &Locale) -> &mut HashMap<String, Message> {
		self.locales.entry(locale.clone()).or_default()
	}

	fn find<'a, T>(
		&'a self,
		locale: &Locale,
		key: &str,
		mut pick: impl FnMut(&'a Message) -> Option<T>,
	) -> Option<T> {
		let english = locale.language() == "en";
		locale
			.fallback_tags()
			.filter(|tag| *tag != "en" || english)
			.chain(
				self
					.default_locale
					.fallback_tags()
					.filter(|tag| *tag != "en"),
			)
			.chain(std::iter::once("en"))
			.find_map(|tag| pick(self.locales.get(tag)?.get(key)?))
	}
}

fn plural_form<'a>(
	forms: &'a HashMap<String, String>,
	locale: &Locale,
	count: Option<&Arg<'_>>,
) -> Option<&'a String> {
	if let Some(count) = count {
		if let Some((_, form)) = forms
			.iter()
			.find(|(selector, _)| count.matches_exact(selector))
		{
			return Some(form);
		}
		if let Some(operands) = count.operands()
			&& let Some(form) = forms.get(plural::cardinal(locale, operands).as_str())
		{
			return Some(form);
		}
	}
	forms.get("other")
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod disk {
	use std::{
		ffi::OsStr,
		fs::{self, DirEntry},
		io,
		path::Path,
	};

	use crate::Locale;

	pub fn entries(dir: &Path) -> io::Result<Vec<DirEntry>> {
		let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
		entries.sort_unstable_by_key(DirEntry::file_name);
		Ok(entries)
	}

	pub fn locale(path: &Path, name: Option<&OsStr>) -> Option<Locale> {
		let locale = name
			.and_then(OsStr::to_str)
			.and_then(|name| Locale::parse(name).ok());
		if locale.is_none() {
			tracing::warn!(path = %path.display(), "ignoring invalid locale name");
		}
		locale
	}

	pub fn invalid_data(path: &Path, error: impl std::fmt::Display) -> io::Error {
		io::Error::new(io::ErrorKind::InvalidData, format!("{}: {error}", path.display()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn selects_plural_tables_and_fallbacks() {
		let de = Locale::parse("de").unwrap();
		let zh = Locale::parse("zh-Hant").unwrap();
		let mut bundle = Bundle::new(de.clone());
		bundle
			.insert_toml(
				&de,
				"word = 'Wort'\n[friends]\n'=0' = 'niemand'\none = 'ein Freund'\nother = '# Freunde'",
			)
			.unwrap();
		bundle.insert(&Locale::EN, "word".into(), "word".into());
		bundle.insert(&Locale::EN, "only_en".into(), "English".into());
		bundle.insert(&zh, "word".into(), "字".into());
		assert_eq!(bundle.lookup(&Locale::parse("zh-TW").unwrap(), "word"), Some("字"));
		assert_eq!(bundle.lookup(&Locale::parse("fr").unwrap(), "word"), Some("Wort"));
		assert_eq!(bundle.lookup(&Locale::parse("de-DE").unwrap(), "only_en"), Some("English"));
		assert_eq!(bundle.lookup(&de, "friends"), Some("# Freunde"));
		for (count, expected) in [(0, "niemand"), (1, "ein Freund"), (1234, "1.234 Freunde")] {
			assert_eq!(
				bundle
					.translate(&de, "friends", &[("count", count.into())])
					.as_deref(),
				Some(expected)
			);
		}
		bundle.insert(&Locale::EN, "person".into(), "Hello {name}".into());
		let pseudo = bundle
			.translate(&Locale::AR_XB, "person", &[("name", "Ada".into())])
			.unwrap();
		assert!(pseudo.starts_with('\u{2067}'));
		assert!(pseudo.contains("Ħëľľô Ada"));
	}

	#[cfg(not(target_arch = "wasm32"))]
	#[test]
	fn loads_both_catalog_formats_and_ignores_invalid_names() {
		let dir = tempfile::tempdir().unwrap();
		std::fs::write(dir.path().join("en.toml"), "title = 'Title'").unwrap();
		std::fs::write(
			dir.path().join("fr.json"),
			r##"{"title":"Titre","count":{"one":"un","other":"# éléments"}}"##,
		)
		.unwrap();
		std::fs::write(dir.path().join("!invalid.toml"), "will not be parsed").unwrap();
		let mut bundle = Bundle::new(Locale::EN);
		assert_eq!(bundle.load_dir(dir.path()).unwrap(), 3);
		let fr = Locale::parse("fr-CA").unwrap();
		assert_eq!(bundle.lookup(&fr, "title"), Some("Titre"));
		assert_eq!(
			bundle
				.translate(&fr, "count", &[("count", 21.into())])
				.as_deref(),
			Some("21 éléments")
		);
		assert_eq!(bundle.locales(), [Locale::EN, Locale::parse("fr").unwrap()]);
	}
}
