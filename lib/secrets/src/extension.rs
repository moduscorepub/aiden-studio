//! [`Accounts`]: the extension owning the `secrets` command word, which
//! lists the account names (never values) of the running driver's store.

#[cfg(native)]
use serde_json::Value as Json;
use aiden_window::Extension;
#[cfg(native)]
use aiden_window::{
	Driver,
	grammar::{Args, CommandSet, Form, Token},
};

/// The extension's command word.
#[cfg(native)]
const COMMANDS: CommandSet =
	CommandSet::new("secrets", &[Form::localized("secrets", "", "command.secrets", crate::i18n::t)]);

/// The `secrets` command word on every driver, as an extension the app
/// registers (`#[app(extensions = [..., aiden_secrets::Accounts])]`).
///
/// It returns the sorted account names of the store [`secrets`](crate::secrets)
/// hands out on the driver's thread (a headless session's in-memory one, a
/// development build's files), `null` for the system's.
#[derive(Debug, Default)]
pub struct Accounts;

impl<A: 'static> Extension<A> for Accounts {
	#[cfg(native)]
	fn commands(&self) -> Option<CommandSet> {
		Some(COMMANDS)
	}

	#[cfg(native)]
	fn command(
		&mut self,
		_driver: &mut dyn Driver,
		_line: &str,
		words: &[Token],
	) -> Result<Option<Json>, String> {
		let a =
			Args::new(words).ok_or_else(|| aiden_i18n::tr!("command.empty_line").into_owned())?;
		match a.head {
			"secrets" => {
				a.arity(0)?;
				Ok(Some(crate::secrets().json()))
			},
			head => Err(aiden_i18n::tr!("command.unknown", head = head)),
		}
	}
}
