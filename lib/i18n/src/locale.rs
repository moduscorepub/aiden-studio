use std::{
	borrow::{Borrow, Cow},
	fmt,
	str::FromStr,
};

/// A canonical BCP 47 language tag.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(Cow<'static, str>);

/// The input did not identify a valid locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("invalid locale tag")]
pub struct ParseLocaleError;

/// The reading direction of a locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Direction {
	/// Left to right.
	Ltr,
	/// Right to left.
	Rtl,
}

impl Direction {
	/// Returns whether the direction is right to left.
	pub const fn is_rtl(self) -> bool {
		matches!(self, Self::Rtl)
	}

	/// Returns the corresponding HTML `dir` value.
	pub const fn as_attr(self) -> &'static str {
		match self {
			Self::Ltr => "ltr",
			Self::Rtl => "rtl",
		}
	}
}

impl Locale {
	/// The right-to-left pseudo-locale.
	pub const AR_XB: Self = Self::borrowed("ar-XB");
	/// English, the ultimate fallback locale.
	pub const EN: Self = Self::borrowed("en");
	/// The accented, left-to-right pseudo-locale.
	pub const EN_XA: Self = Self::borrowed("en-XA");

	/// Stores a static tag whose spelling is already canonical.
	pub(crate) const fn borrowed(tag: &'static str) -> Self {
		Self(Cow::Borrowed(tag))
	}

	/// Parses a language tag, POSIX locale identifier, or pseudo-locale alias.
	pub fn parse(input: &str) -> Result<Self, ParseLocaleError> {
		let input = input.trim();
		let posix = input.split(['.', '@']).next().unwrap_or_default();
		let normalized = if posix.contains('_') {
			Cow::Owned(posix.replace('_', "-"))
		} else {
			Cow::Borrowed(posix)
		};
		let input = normalized.as_ref();
		for (codes, locale) in [
			(["c", "posix", "en"], Self::EN),
			(["qps-ploc", "en-XA", ""], Self::EN_XA),
			(["qps-plocm", "ar-XB", ""], Self::AR_XB),
		] {
			if !input.is_empty() && codes.iter().any(|code| input.eq_ignore_ascii_case(code)) {
				return Ok(locale);
			}
		}
		if let Some(tag) = grandfathered(input) {
			return Ok(Self::borrowed(tag));
		}
		let mut parts = input.split('-').peekable();
		let language = parts
			.next()
			.filter(|part| !part.is_empty())
			.ok_or(ParseLocaleError)?;
		let mut tag = String::with_capacity(input.len());
		if !language.eq_ignore_ascii_case("x") {
			if !(2..=8).contains(&language.len()) || !alpha(language) {
				return Err(ParseLocaleError);
			}
			tag.extend(language.chars().map(|c| c.to_ascii_lowercase()));
			if language.len() <= 3 {
				for _ in 0..3 {
					let Some(extlang) = parts.next_if(|part| part.len() == 3 && alpha(part)) else {
						break;
					};
					push_lower(&mut tag, extlang);
				}
			}
			if let Some(script) = parts.next_if(|part| is_script(part)) {
				tag.push('-');
				let mut chars = script.chars();
				if let Some(first) = chars.next() {
					tag.push(first.to_ascii_uppercase());
				}
				tag.extend(chars.map(|c| c.to_ascii_lowercase()));
			}
			if let Some(region) = parts.next_if(|part| is_region(part)) {
				tag.push('-');
				tag.extend(region.chars().map(|c| c.to_ascii_uppercase()));
			}
			let variants_start = tag.len();
			while let Some(variant) = parts.next_if(|part| is_variant(part)) {
				if tag[variants_start..]
					.split('-')
					.any(|part| part.eq_ignore_ascii_case(variant))
				{
					return Err(ParseLocaleError);
				}
				push_lower(&mut tag, variant);
			}
			let mut extensions = 0_u64;
			while let Some(singleton) =
				parts.next_if(|part| part.len() == 1 && alnum(part) && !part.eq_ignore_ascii_case("x"))
			{
				let byte = singleton.as_bytes()[0].to_ascii_lowercase();
				let index = if byte.is_ascii_digit() {
					byte - b'0'
				} else {
					byte - b'a' + 10
				};
				let bit = 1 << index;
				if extensions & bit != 0 {
					return Err(ParseLocaleError);
				}
				extensions |= bit;
				push_lower(&mut tag, singleton);
				let start = tag.len();
				while let Some(part) =
					parts.next_if(|part| (2..=8).contains(&part.len()) && alnum(part))
				{
					push_lower(&mut tag, part);
				}
				if start == tag.len() {
					return Err(ParseLocaleError);
				}
			}
		}
		if tag.is_empty()
			|| parts
				.next_if(|part| part.eq_ignore_ascii_case("x"))
				.is_some()
		{
			if tag.is_empty() {
				tag.push('x');
			} else {
				tag.push_str("-x");
			}
			let start = tag.len();
			while let Some(part) = parts.next_if(|part| (1..=8).contains(&part.len()) && alnum(part)) {
				push_lower(&mut tag, part);
			}
			if start == tag.len() {
				return Err(ParseLocaleError);
			}
		}
		if parts.next().is_some() {
			return Err(ParseLocaleError);
		}
		Ok(Self(Cow::Owned(tag)))
	}

	/// Returns the canonical tag.
	pub fn tag(&self) -> &str {
		&self.0
	}

	/// Returns the primary language subtag.
	pub fn language(&self) -> &str {
		self
			.tag()
			.split_once('-')
			.map_or_else(|| self.tag(), |(language, _)| language)
	}

	/// Returns the explicit script subtag, if given.
	pub fn script(&self) -> Option<&str> {
		self.core_parts().0
	}

	/// Returns the explicit region subtag, if given.
	pub fn region(&self) -> Option<&str> {
		self.core_parts().1
	}

	/// Returns the variant subtags in tag order.
	pub fn variants(&self) -> Vec<&str> {
		self
			.core_parts()
			.2
			.take_while(|part| is_variant(part))
			.collect()
	}

	fn core_parts(&self) -> (Option<&str>, Option<&str>, impl Iterator<Item = &str>) {
		let mut parts = self.tag().split('-').peekable();
		let language = parts.next().unwrap_or_default();
		if language.len() == 1 {
			while parts.next().is_some() {}
		} else if language.len() <= 3 {
			while parts
				.next_if(|part| part.len() == 3 && alpha(part))
				.is_some()
			{}
		}
		let script = parts.next_if(|part| is_script(part));
		let region = parts.next_if(|part| is_region(part));
		(script, region, parts)
	}

	/// Returns the reading direction, respecting an explicit script.
	pub fn direction(&self) -> Direction {
		let rtl = if let Some(script) = self.script() {
			matches!(
				script,
				"Adlm"
					| "Arab"
					| "Armi"
					| "Avst"
					| "Chrs"
					| "Elym"
					| "Hatr"
					| "Hebr"
					| "Hung"
					| "Khar"
					| "Lydi"
					| "Mand"
					| "Mani"
					| "Mend"
					| "Merc"
					| "Mero"
					| "Narb"
					| "Nbat"
					| "Nkoo"
					| "Orkh"
					| "Ougr"
					| "Palm"
					| "Phli"
					| "Phlp"
					| "Phnx"
					| "Prti"
					| "Rohg"
					| "Samr"
					| "Sarb"
					| "Sogd"
					| "Sogo"
					| "Syrc"
					| "Thaa"
					| "Yezi"
			)
		} else {
			matches!(
				self.language(),
				"ar"
					| "arc"
					| "ckb"
					| "dv"
					| "fa"
					| "he"
					| "iw"
					| "khw"
					| "ks"
					| "lrc"
					| "mzn"
					| "nqo"
					| "ps"
					| "rhg"
					| "sd"
					| "syr"
					| "ug"
					| "ur"
					| "yi"
			)
		};
		if rtl { Direction::Rtl } else { Direction::Ltr }
	}

	/// Returns whether text normally reads right to left.
	pub fn is_rtl(&self) -> bool {
		self.direction().is_rtl()
	}

	/// Returns whether this is one of the built-in pseudo-locales.
	pub fn is_pseudo(&self) -> bool {
		matches!(self.tag(), "en-XA" | "ar-XB")
	}

	/// Returns this locale and its parents, ending with English.
	pub fn fallback_chain(&self) -> Vec<Self> {
		self
			.fallback_tags()
			.map(|tag| match tag {
				"en" => Self::EN,
				"zh" => Self::borrowed("zh"),
				"zh-Hans" => Self::borrowed("zh-Hans"),
				"zh-Hant" => Self::borrowed("zh-Hant"),
				_ => match self.0 {
					Cow::Borrowed(original) => Self::borrowed(&original[..tag.len()]),
					Cow::Owned(_) => Self(Cow::Owned(tag.to_owned())),
				},
			})
			.collect()
	}

	pub(crate) fn fallback_tags(&self) -> impl Iterator<Item = &str> {
		let mut next = Some(self.tag());
		std::iter::from_fn(move || {
			let tag = next?;
			next = match tag {
				"en" => None,
				"zh-CN" | "zh-SG" => Some("zh-Hans"),
				"zh-TW" | "zh-HK" | "zh-MO" => Some("zh-Hant"),
				_ => Some(
					tag.rsplit_once('-')
						.and_then(|(prefix, _)| {
							if prefix
								.rsplit('-')
								.next()
								.is_some_and(|part| part.len() == 1)
							{
								prefix
									.rsplit_once('-')
									.map(|(before_singleton, _)| before_singleton)
							} else {
								Some(prefix)
							}
						})
						.unwrap_or("en"),
				),
			};
			Some(tag)
		})
	}

	/// Returns the locale's native display name, falling back to a known parent.
	pub fn native_name(&self) -> Option<&'static str> {
		self.meta().map(|meta| meta.native_name)
	}

	/// Returns the locale's English display name, falling back to a known
	/// parent.
	pub fn english_name(&self) -> Option<&'static str> {
		self.meta().map(|meta| meta.english_name)
	}

	fn meta(&self) -> Option<&'static LocaleMeta> {
		let exact = |tag| known_locales().iter().find(|meta| meta.tag == tag);
		exact(self.tag()).or_else(|| {
			let tag = match (self.language(), self.script(), self.region()) {
				("zh", Some("Hans"), _) | ("zh", None, Some("CN" | "SG")) => "zh-Hans",
				("zh", Some("Hant"), _) | ("zh", None, Some("TW" | "HK" | "MO")) => "zh-Hant",
				("pt", None | Some("Latn"), Some("BR")) => "pt-BR",
				(language, ..) => language,
			};
			exact(tag)
		})
	}
}

impl Borrow<str> for Locale {
	fn borrow(&self) -> &str {
		self.tag()
	}
}

impl Default for Locale {
	fn default() -> Self {
		Self::EN
	}
}

impl fmt::Display for Locale {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.tag())
	}
}

impl FromStr for Locale {
	type Err = ParseLocaleError;

	fn from_str(input: &str) -> Result<Self, Self::Err> {
		Self::parse(input)
	}
}

/// Chooses the first available match from the preferred locales and their
/// parents. English is used only if no preference matches.
pub fn negotiate(preferred: &[Locale], available: &[Locale]) -> Locale {
	for locale in preferred {
		// Resolve bare language tags for languages shipped in multiple variants.
		let default = match (locale.language(), locale.region()) {
			("zh", _) => Some("zh-Hans"),
			("pt", None | Some("BR")) => Some("pt-BR"),
			("pt", _) => Some("pt-PT"),
			("no", _) => Some("nb"),
			("tl", _) => Some("fil"),
			_ => None,
		};
		for candidate in locale.fallback_tags().chain(default) {
			if (candidate != "en" || locale.language() == "en")
				&& let Some(found) = available
					.iter()
					.find(|available| available.tag() == candidate)
			{
				return found.clone();
			}
		}
	}
	Locale::EN
}

/// A language setting that follows the system or requests a specific locale.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum LanguagePref {
	/// Follow the operating system's ordered language preferences.
	#[default]
	Auto,
	/// Prefer the specified locale.
	Fixed(Locale),
}

impl LanguagePref {
	/// Parses a locale or returns [`Self::Auto`] for `auto` or invalid input.
	pub fn parse(input: &str) -> Self {
		if input.trim().eq_ignore_ascii_case("auto") {
			return Self::Auto;
		}
		Locale::parse(input).map_or(Self::Auto, Self::Fixed)
	}

	/// Returns `auto` or the canonical locale tag.
	pub fn as_str(&self) -> &str {
		match self {
			Self::Auto => "auto",
			Self::Fixed(locale) => locale.tag(),
		}
	}

	/// Resolves this setting against the available translations.
	pub fn resolve(&self, system: &[Locale], available: &[Locale]) -> Locale {
		match self {
			Self::Fixed(locale) if locale.is_pseudo() => locale.clone(),
			Self::Fixed(locale) => negotiate(std::slice::from_ref(locale), available),
			Self::Auto => negotiate(system, available),
		}
	}
}

impl fmt::Display for LanguagePref {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(self.as_str())
	}
}

#[cfg(feature = "serde")]
mod serde_impl {
	use std::borrow::Cow;

	use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

	use super::{LanguagePref, Locale};

	impl Serialize for Locale {
		fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
			serializer.serialize_str(self.tag())
		}
	}

	impl<'de> Deserialize<'de> for Locale {
		fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
			let tag = Cow::<str>::deserialize(deserializer)?;
			Self::parse(&tag).map_err(de::Error::custom)
		}
	}

	impl Serialize for LanguagePref {
		fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
			serializer.serialize_str(self.as_str())
		}
	}

	impl<'de> Deserialize<'de> for LanguagePref {
		fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
			let tag = Cow::<str>::deserialize(deserializer)?;
			Ok(Self::parse(&tag))
		}
	}
}

/// Display metadata for a known locale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocaleMeta {
	/// The canonical locale tag.
	pub tag:          &'static str,
	/// The locale name in its own language.
	pub native_name:  &'static str,
	/// The locale name in English.
	pub english_name: &'static str,
	/// Whether the locale normally reads right to left.
	pub rtl:          bool,
}

/// Returns the built-in locale display metadata, including pseudo-locales.
pub const fn known_locales() -> &'static [LocaleMeta] {
	macro_rules! meta {
		($tag:literal, $native:literal, $english:literal) => {
			meta!($tag, $native, $english, false)
		};
		($tag:literal, $native:literal, $english:literal, $rtl:literal) => {
			LocaleMeta {
				tag:          $tag,
				native_name:  $native,
				english_name: $english,
				rtl:          $rtl,
			}
		};
	}
	&[
		meta!("en", "English", "English"),
		meta!("en-CA", "English (Canada)", "English (Canada)"),
		meta!("en-GB", "English (UK)", "English (UK)"),
		meta!("en-US", "English (US)", "English (US)"),
		meta!("fr-CA", "Français (Canada)", "French (Canada)"),
		meta!("es", "Español", "Spanish"),
		meta!("fr", "Français", "French"),
		meta!("de", "Deutsch", "German"),
		meta!("ja", "日本語", "Japanese"),
		meta!("zh-Hans", "简体中文", "Simplified Chinese"),
		meta!("zh-Hant", "繁體中文", "Traditional Chinese"),
		meta!("ko", "한국어", "Korean"),
		meta!("pt-BR", "Português (Brasil)", "Portuguese (Brazil)"),
		meta!("pt-PT", "Português (Portugal)", "Portuguese (Portugal)"),
		meta!("pt", "Português", "Portuguese"),
		meta!("ru", "Русский", "Russian"),
		meta!("ar", "العربية", "Arabic", true),
		meta!("it", "Italiano", "Italian"),
		meta!("nl", "Nederlands", "Dutch"),
		meta!("pl", "Polski", "Polish"),
		meta!("tr", "Türkçe", "Turkish"),
		meta!("uk", "Українська", "Ukrainian"),
		meta!("vi", "Tiếng Việt", "Vietnamese"),
		meta!("hi", "हिन्दी", "Hindi"),
		meta!("he", "עברית", "Hebrew", true),
		meta!("sv", "Svenska", "Swedish"),
		meta!("da", "Dansk", "Danish"),
		meta!("nb", "Norsk bokmål", "Norwegian Bokmål"),
		meta!("fi", "Suomi", "Finnish"),
		meta!("cs", "Čeština", "Czech"),
		meta!("ro", "Română", "Romanian"),
		meta!("hu", "Magyar", "Hungarian"),
		meta!("th", "ไทย", "Thai"),
		meta!("id", "Bahasa Indonesia", "Indonesian"),
		meta!("bg", "Български", "Bulgarian"),
		meta!("bn", "বাংলা", "Bengali"),
		meta!("el", "Ελληνικά", "Greek"),
		meta!("et", "Eesti", "Estonian"),
		meta!("fa", "فارسی", "Persian", true),
		meta!("fil", "Filipino", "Filipino"),
		meta!("hr", "Hrvatski", "Croatian"),
		meta!("kk", "Қазақша", "Kazakh"),
		meta!("lt", "Lietuvių", "Lithuanian"),
		meta!("ms", "Bahasa Melayu", "Malay"),
		meta!("si", "සිංහල", "Sinhala"),
		meta!("sk", "Slovenčina", "Slovak"),
		meta!("sr", "Српски", "Serbian"),
		meta!("ur", "اردو", "Urdu", true),
		meta!("en-XA", "Accented English", "Accented English (pseudo)"),
		meta!("ar-XB", "العربية التجريبية", "Bidirectional (pseudo)", true),
	]
}

fn alpha(part: &str) -> bool {
	part.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn alnum(part: &str) -> bool {
	part.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn is_script(part: &str) -> bool {
	part.len() == 4 && alpha(part)
}

fn is_region(part: &str) -> bool {
	(part.len() == 2 && alpha(part))
		|| (part.len() == 3 && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_variant(part: &str) -> bool {
	((5..=8).contains(&part.len()) || (part.len() == 4 && part.as_bytes()[0].is_ascii_digit()))
		&& alnum(part)
}

fn push_lower(tag: &mut String, part: &str) {
	tag.push('-');
	tag.extend(part.chars().map(|c| c.to_ascii_lowercase()));
}

fn grandfathered(input: &str) -> Option<&'static str> {
	const TAGS: &[(&str, &str)] = &[
		("art-lojban", "jbo"),
		("cel-gaulish", "cel-gaulish"),
		("en-GB-oed", "en-GB-oxendict"),
		("i-ami", "ami"),
		("i-bnn", "bnn"),
		("i-default", "i-default"),
		("i-enochian", "i-enochian"),
		("i-hak", "hak"),
		("i-klingon", "tlh"),
		("i-lux", "lb"),
		("i-mingo", "i-mingo"),
		("i-navajo", "nv"),
		("i-pwn", "pwn"),
		("i-tao", "tao"),
		("i-tay", "tay"),
		("i-tsu", "tsu"),
		("no-bok", "nb"),
		("no-nyn", "nn"),
		("sgn-BE-FR", "sfb"),
		("sgn-BE-NL", "vgt"),
		("sgn-CH-DE", "sgg"),
		("zh-guoyu", "cmn"),
		("zh-hakka", "hak"),
		("zh-min", "zh-min"),
		("zh-min-nan", "nan"),
		("zh-xiang", "hsn"),
	];
	TAGS
		.iter()
		.find(|(from, _)| input.eq_ignore_ascii_case(from))
		.map(|&(_, to)| to)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn canonicalizes_bcp47_posix_and_pseudo_tags() {
		for (input, expected) in [
			("ZH_hANS_cn", "zh-Hans-CN"),
			("pt_BR", "pt-BR"),
			("es-419", "es-419"),
			("en_US.UTF-8", "en-US"),
			("de_DE.UTF-8@euro", "de-DE"),
			("C.UTF-8", "en"),
			("POSIX", "en"),
			("qps-ploc", "en-XA"),
			("qps-plocm", "ar-XB"),
			("sl-ROZAJ-biske", "sl-rozaj-biske"),
			("zh-cmn-HANS-CN-u-NU-hanidec-x-Abc", "zh-cmn-Hans-CN-u-nu-hanidec-x-abc"),
			("X-Aiden-UI", "x-aiden-ui"),
		] {
			assert_eq!(Locale::parse(input).unwrap().tag(), expected);
		}
		for input in ["", "-en", "en--US", "en-$", "en-u", "en-x", "en-u-foo-u-bar", "7a"] {
			assert_eq!(Locale::parse(input), Err(ParseLocaleError), "{input}");
		}
		let locale = Locale::parse("de-Latn-DE-1901-u-nu-latn").unwrap();
		assert_eq!(locale.language(), "de");
		assert_eq!(locale.script(), Some("Latn"));
		assert_eq!(locale.region(), Some("DE"));
		assert_eq!(locale.variants(), ["1901"]);
	}

	#[test]
	fn falls_back_through_chinese_scripts_and_tag_parents() {
		let chain = |tag| {
			Locale::parse(tag)
				.unwrap()
				.fallback_chain()
				.into_iter()
				.map(|locale| locale.to_string())
				.collect::<Vec<_>>()
		};
		assert_eq!(chain("zh-CN"), ["zh-CN", "zh-Hans", "zh", "en"]);
		assert_eq!(chain("zh-TW"), ["zh-TW", "zh-Hant", "zh", "en"]);
		assert_eq!(chain("en-Latn-US-oxendict"), [
			"en-Latn-US-oxendict",
			"en-Latn-US",
			"en-Latn",
			"en"
		]);
		assert_eq!(chain("en-US-u-ca"), ["en-US-u-ca", "en-US", "en"]);
	}

	#[test]
	fn negotiates_without_english_masking_later_preferences() {
		let locale = |tag| Locale::parse(tag).unwrap();
		let available = [Locale::EN, locale("fr"), locale("zh-Hant")];
		assert_eq!(negotiate(&[locale("de"), locale("fr-CA")], &available), locale("fr"));
		assert_eq!(negotiate(&[locale("zh-HK"), locale("fr")], &available), locale("zh-Hant"));
		assert_eq!(negotiate(&[locale("de")], &available), Locale::EN);
		let variants = ["pt-BR", "pt-PT", "zh-Hans", "nb", "fil"].map(locale);
		for (request, selected) in [
			("pt", "pt-BR"),
			("pt-PT", "pt-PT"),
			("pt-AO", "pt-PT"),
			("zh", "zh-Hans"),
			("no-NO", "nb"),
			("tl-PH", "fil"),
		] {
			assert_eq!(negotiate(&[locale(request)], &variants), locale(selected));
		}
		assert_eq!(LanguagePref::Auto.resolve(&[locale("fr-CA")], &available), locale("fr"));
		assert_eq!(LanguagePref::parse("qps-plocm").resolve(&[], &available), Locale::AR_XB);
	}

	#[test]
	fn identifies_direction_and_display_names() {
		assert!(Locale::AR_XB.is_rtl());
		assert!(Locale::parse("he-IL").unwrap().is_rtl());
		assert!(!Locale::parse("ar-Latn").unwrap().is_rtl());
		assert_eq!(Locale::parse("az-Arab").unwrap().direction().as_attr(), "rtl");
		assert_eq!(Locale::parse("zh-TW").unwrap().english_name(), Some("Traditional Chinese"));
		assert_eq!(Locale::parse("fr-CA").unwrap().native_name(), Some("Français (Canada)"));
		assert_eq!(Locale::parse("en-CA").unwrap().native_name(), Some("English (Canada)"));
		assert_eq!(Locale::parse("fr-BE").unwrap().native_name(), Some("Français"));
		assert_eq!(Locale::parse("zz").unwrap().english_name(), None);
	}

	#[cfg(feature = "serde")]
	#[test]
	fn serde_round_trips_canonical_tags_and_preferences() {
		for (pref, json) in
			[(LanguagePref::Auto, "\"auto\""), (LanguagePref::parse("pt_BR"), "\"pt-BR\"")]
		{
			assert_eq!(serde_json::to_string(&pref).unwrap(), json);
			assert_eq!(serde_json::from_str::<LanguagePref>(json).unwrap(), pref);
		}
		assert_eq!(serde_json::from_str::<Locale>("\"C.UTF-8\"").unwrap(), Locale::EN);
		assert_eq!(serde_json::to_string(&Locale::AR_XB).unwrap(), "\"ar-XB\"");
	}
}
