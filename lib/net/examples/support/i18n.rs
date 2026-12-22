use aiden_i18n::{Locale, set_locale};
pub use aiden_net::i18n::{t, tf};

/// Selects the CLI locale from the environment.
pub fn use_system_locale() {
	if let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"]
		.into_iter()
		.filter_map(|name| std::env::var(name).ok())
		.find_map(|tag| Locale::parse(&tag).ok())
	{
		set_locale(locale);
	}
}
