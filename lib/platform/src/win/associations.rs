//! Per-user URL-scheme and file-type registration in
//! `HKCU\Software\Classes` (what electron-builder's NSIS installer and
//! Electron's `app.setAsDefaultProtocolClient` write), for
//! [`crate::associations`].
//!
//! A scheme becomes the key `<scheme>`: default value `URL:<name>`, an empty
//! `URL Protocol`, `DefaultIcon` the executable's first icon and
//! `shell\open\command` `"<exe>" --open-url "%1"`. Each extension of a file
//! type gets the `ProgID` `<app id>.<ext>` (default value and
//! `FriendlyTypeName` the type's name, `DefaultIcon` the type's icon or the
//! executable's, `shell\open\command` `"<exe>" --open-file "%1"`), listed
//! under `.<ext>\OpenWithProgids` and the executable's
//! `Applications\<exe name>` (`SupportedTypes`, `FriendlyAppName` and the
//! same open command). `.<ext>`'s `Content Type` is never written: a
//! per-user value outranks the system's in `HKEY_CLASSES_ROOT`, and `WebView2`
//! and other system components serve and sniff files by it (an app's media
//! type for `.css` or `.html` would break pages they render). When anything
//! changed the shell is told associations changed
//! (`SHChangeNotify(SHCNE_ASSOCCHANGED)`). The [`FileRole`](crate::FileRole)
//! makes no difference: Windows opens both with the `open` verb.
//!
//! [Folders](crate::Associations::folders) get the verb `<app id>` under
//! `Directory\shell` (a folder) and `Directory\Background\shell` (inside an
//! open one): default value the [`folder_action`], `Icon` the executable's
//! and `command` `"<exe>" --open-file "%V\."` (the `\.` keeps a drive root's
//! trailing backslash from escaping the closing quote; the open request
//! drops the `.`). Windows 11 lists such verbs under "Show more options".
//!
//! Every value is recorded before it is first written, under
//! `HKCU\Software\<app id>\Associations`: the value it replaced
//! (`Previous`) or that it was absent (`Absent`), what was written
//! (`Written`) and the keys registration created (`Created`), each named
//! `<key path>\<value name>` (value names never contain backslashes).
//! [`unregister`] puts back the previous values the app still owns (the
//! current value is still the written one; values someone changed since
//! stay), deletes the keys it created once empty, and drops the record;
//! [`register`] first does the same for whatever an earlier registration
//! recorded that it no longer writes (an older build's values).
//!
//! Browsers and the shell resolve a scheme through the user's hash-protected
//! default-app choice (`UrlAssociations\<scheme>\UserChoice`) before
//! `Software\Classes`; a scheme with such a choice for another handler
//! cannot be taken over from here, so [`register`] refuses it (the user
//! changes it in Settings), as it refuses the schemes browsers and Windows
//! own (`http`, `https`, `file`, `mailto`, …). File types become "Open
//! with" choices; making the app their default is the user's call.

use std::{
	ffi::OsString,
	path::{Component, Path, PathBuf, Prefix},
	ptr,
};

#[cfg(feature = "associations")]
use windows_sys::Win32::{
	Foundation::ERROR_NO_MORE_ITEMS,
	System::Registry::{
		HKEY, KEY_READ, REG_NONE, RegCloseKey, RegDeleteKeyW, RegEnumValueW, RegOpenKeyExW,
		RegQueryInfoKeyW,
	},
	UI::Shell::{
		ASSOCF_IS_PROTOCOL, ASSOCF_NOFIXUPS, ASSOCSTR_COMMAND, AssocQueryStringW, SHCNE_ASSOCCHANGED,
		SHCNF_FLUSH, SHCNF_IDLIST, SHChangeNotify,
	},
};
use windows_sys::Win32::{
	Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, WIN32_ERROR},
	System::Registry::{
		HKEY_CURRENT_USER, REG_EXPAND_SZ, REG_SZ, RRF_NOEXPAND, RRF_RT_ANY, RegDeleteKeyValueW,
		RegGetValueW, RegSetKeyValueW,
	},
};

use super::menu::wide;
use crate::HostError;
#[cfg(feature = "associations")]
use crate::{
	AppIdentity, Associations, OPEN_FILE_FLAG, OPEN_URL_FLAG, associations::folder_action,
};

/// Where per-user classes live (under `HKEY_CURRENT_USER`).
#[cfg(feature = "associations")]
const CLASSES: &str = r"Software\Classes";

/// Schemes browsers and Windows own; registering them is refused.
#[cfg(feature = "associations")]
const PROTECTED: &[&str] = &[
	"about",
	"blob",
	"data",
	"file",
	"ftp",
	"ftps",
	"http",
	"https",
	"javascript",
	"mailto",
	"ms-settings",
	"shell",
	"vbscript",
];

/// Subkeys of the registration record.
#[cfg(feature = "associations")]
const PREVIOUS: &str = "Previous";
/// Values that were absent before registration (empty `REG_NONE` markers).
#[cfg(feature = "associations")]
const ABSENT: &str = "Absent";
/// Values registration wrote.
#[cfg(feature = "associations")]
const WRITTEN: &str = "Written";
/// Keys registration created (empty `REG_NONE` markers named by path).
#[cfg(feature = "associations")]
const CREATED: &str = "Created";

/// A registry value's type and bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Raw {
	/// `REG_*` type.
	pub(super) kind:  u32,
	/// Data.
	pub(super) bytes: Vec<u8>,
}

impl Raw {
	/// A `REG_SZ` of `text` with its NUL.
	pub(super) fn sz(text: &str) -> Self {
		let bytes = text
			.encode_utf16()
			.chain([0])
			.flat_map(u16::to_le_bytes)
			.collect();
		Self { kind: REG_SZ, bytes }
	}

	/// An empty `REG_NONE` (`OpenWithProgids` entries, record markers).
	#[cfg(feature = "associations")]
	const fn none() -> Self {
		Self { kind: REG_NONE, bytes: Vec::new() }
	}

	/// Whether `self` and `other` hold the same data (strings compared
	/// without trailing NULs, which `RegGetValueW` may add).
	#[cfg(feature = "associations")]
	fn same(&self, other: &Self) -> bool {
		let text = |raw: &Self| {
			let mut bytes = raw.bytes.as_slice();
			while let [rest @ .., 0, 0] = bytes {
				bytes = rest;
			}
			bytes.to_vec()
		};
		self.kind == other.kind
			&& if matches!(self.kind, REG_SZ | REG_EXPAND_SZ) {
				text(self) == text(other)
			} else {
				self.bytes == other.bytes
			}
	}
}

/// A value registration sets.
#[cfg(feature = "associations")]
#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
	/// Key path under `HKEY_CURRENT_USER`.
	path:  String,
	/// Value name (empty for the key's default value).
	name:  String,
	/// The data.
	value: Raw,
}

#[cfg(feature = "associations")]
impl Entry {
	/// The value's name in the registration record: `<path>\<name>`.
	fn record_name(&self) -> String {
		format!(r"{}\{}", self.path, self.name)
	}
}

/// Everything a registration touches: keys (parents first) and values.
#[cfg(feature = "associations")]
#[derive(Debug, Default)]
struct Plan {
	/// Keys, parents before children.
	keys:    Vec<String>,
	/// Values.
	entries: Vec<Entry>,
}

#[cfg(feature = "associations")]
impl Plan {
	/// Adds `path` and its missing ancestors below [`CLASSES`].
	fn key(&mut self, path: &str) {
		let mut end = CLASSES.len();
		while end < path.len() {
			end = path[end + 1..]
				.find('\\')
				.map_or(path.len(), |at| end + 1 + at);
			let key = &path[..end];
			if !self
				.keys
				.iter()
				.any(|known| known.eq_ignore_ascii_case(key))
			{
				self.keys.push(key.to_owned());
			}
		}
	}

	/// Adds value `name` of `path` (and the key); a value already planned
	/// keeps its first data.
	fn value(&mut self, path: &str, name: &str, value: Raw) {
		self.key(path);
		let known = self.entries.iter().any(|entry| {
			entry.path.eq_ignore_ascii_case(path) && entry.name.eq_ignore_ascii_case(name)
		});
		if !known {
			self
				.entries
				.push(Entry { path: path.to_owned(), name: name.to_owned(), value });
		}
	}

	/// Whether the plan sets the value named `record_name` in the record.
	fn writes(&self, record_name: &str) -> bool {
		self
			.entries
			.iter()
			.any(|entry| entry.record_name().eq_ignore_ascii_case(record_name))
	}

	/// Whether the plan holds key `path`.
	fn holds(&self, path: &str) -> bool {
		self.keys.iter().any(|key| key.eq_ignore_ascii_case(path))
	}
}

/// The registration record of an app: `Software\<app id>\Associations` and
/// its subkeys (see the module docs).
#[cfg(feature = "associations")]
struct Record {
	root:     String,
	previous: String,
	absent:   String,
	written:  String,
	created:  String,
}

#[cfg(feature = "associations")]
impl Record {
	fn of(app: &AppIdentity) -> Self {
		let root = format!(r"Software\{}\Associations", app.id);
		let [previous, absent, written, created] =
			[PREVIOUS, ABSENT, WRITTEN, CREATED].map(|sub| format!(r"{root}\{sub}"));
		Self { root, previous, absent, written, created }
	}

	/// Puts back the value recorded as `name` (`<key path>\<value name>`)
	/// while it still holds what was written, and forgets it; whether the
	/// value changed.
	fn revert(&self, name: &str) -> Result<bool, HostError> {
		let ours = read(&self.written, name)?;
		let target = name.rsplit_once('\\');
		let changed = match (target, ours) {
			(Some((path, value)), Some(ours))
				if read(path, value)?.is_some_and(|current| current.same(&ours)) =>
			{
				match read(&self.previous, name)? {
					Some(before) => write(path, value, &before)?,
					None => delete_value(path, value)?,
				}
				true
			},
			_ => false,
		};
		for sub in [&self.previous, &self.absent, &self.written] {
			delete_value(sub, name)?;
		}
		Ok(changed)
	}

	/// Deletes the created key recorded as `name` (`<key path>\`) once it
	/// is empty, and forgets it.
	fn drop_created(&self, name: &str) -> Result<(), HostError> {
		delete_key_if_empty(name.trim_end_matches('\\'))?;
		delete_value(&self.created, name)
	}

	/// The created keys' record names, children before their parents.
	fn created_keys(&self) -> Result<Vec<String>, HostError> {
		let mut names = value_names(&self.created)?;
		names.sort_by_key(|name| std::cmp::Reverse(name.len()));
		Ok(names)
	}
}

/// See [`crate::associations::register`].
#[cfg(feature = "associations")]
pub fn register(app: &AppIdentity, associations: &Associations) -> Result<(), HostError> {
	register_all(app, associations)
}

/// [`register`] without its logging.
#[cfg(feature = "associations")]
fn register_all(app: &AppIdentity, associations: &Associations) -> Result<(), HostError> {
	let plan = plan(app, associations, &executable()?)?;
	for scheme in &associations.schemes {
		refuse_user_choice(&scheme.scheme)?;
	}
	let record = Record::of(app);
	let mut changed = false;
	for name in value_names(&record.written)? {
		if !plan.writes(&name) {
			changed |= record.revert(&name)?;
		}
	}
	for name in record.created_keys()? {
		if !plan.holds(name.trim_end_matches('\\')) {
			record.drop_created(&name)?;
		}
	}
	for key in &plan.keys {
		let name = format!(r"{key}\");
		if !key_exists(key)? && read(&record.created, &name)?.is_none() {
			write(&record.created, &name, &Raw::none())?;
		}
	}
	for entry in &plan.entries {
		let current = read(&entry.path, &entry.name)?;
		let name = entry.record_name();
		let recorded = read(&record.written, &name)?;
		if recorded.is_none() {
			match &current {
				Some(previous) => write(&record.previous, &name, previous)?,
				None => write(&record.absent, &name, &Raw::none())?,
			}
		}
		if !recorded.is_some_and(|recorded| recorded.same(&entry.value)) {
			write(&record.written, &name, &entry.value)?;
		}
		if !current.is_some_and(|current| current.same(&entry.value)) {
			write(&entry.path, &entry.name, &entry.value)?;
			changed = true;
		}
	}
	tracing::debug!(
		changed,
		keys = plan.keys.len(),
		values = plan.entries.len(),
		"associations registered"
	);
	if changed {
		notify_changed();
	}
	Ok(())
}

/// See [`crate::associations::unregister`]: undoes everything the record
/// holds, whichever build registered it.
#[cfg(feature = "associations")]
pub fn unregister(app: &AppIdentity, associations: &Associations) -> Result<(), HostError> {
	unregister_all(app, associations)
}

/// [`unregister`] without its logging.
#[cfg(feature = "associations")]
fn unregister_all(app: &AppIdentity, _associations: &Associations) -> Result<(), HostError> {
	check_app_id(&app.id)?;
	let record = Record::of(app);
	for name in value_names(&record.written)? {
		record.revert(&name)?;
	}
	for name in record.created_keys()? {
		record.drop_created(&name)?;
	}
	let Record { root, previous, absent, written, created } = &record;
	for key in [previous, absent, written, created, root] {
		delete_key_if_empty(key)?;
	}
	delete_key_if_empty(root.rsplit_once('\\').map_or(&**root, |(parent, _)| parent))?;
	tracing::debug!("associations unregistered");
	notify_changed();
	Ok(())
}

/// See [`crate::associations::is_registered`]: the record holds values a
/// registration wrote.
#[cfg(feature = "associations")]
pub fn is_registered(app: &AppIdentity) -> bool {
	value_names(&Record::of(app).written).is_ok_and(|names| !names.is_empty())
}

/// See [`crate::associations::is_default_for_scheme`]: the command Windows
/// runs for `scheme` (`AssocQueryStringW`) is this executable's.
#[cfg(feature = "associations")]
pub fn is_default_for_scheme(_app: &AppIdentity, scheme: &str) -> bool {
	let exe = match executable() {
		Ok(exe) => exe,
		Err(e) => {
			tracing::debug!(error = %e, "cannot resolve the executable");
			return false;
		},
	};
	let Ok(ours) = command(&exe, OPEN_URL_FLAG, "%1") else {
		return false;
	};
	effective_command(scheme).is_some_and(|command| command.eq_ignore_ascii_case(&ours))
}

/// What registering `associations` for `app`, run from `exe`, writes.
/// Pure: fails for an invalid app id, scheme or extension and for
/// [`PROTECTED`] schemes.
#[cfg(feature = "associations")]
fn plan(app: &AppIdentity, associations: &Associations, exe: &Path) -> Result<Plan, HostError> {
	check_app_id(&app.id)?;
	let exe_icon = icon(exe)?;
	let mut plan = Plan::default();
	for scheme in &associations.schemes {
		check_scheme(&scheme.scheme)?;
		let root = format!(r"{CLASSES}\{}", scheme.scheme);
		plan.value(&root, "", Raw::sz(&format!("URL:{}", scheme.name)));
		plan.value(&root, "URL Protocol", Raw::sz(""));
		plan.value(&format!(r"{root}\DefaultIcon"), "", Raw::sz(&exe_icon));
		plan.value(
			&format!(r"{root}\shell\open\command"),
			"",
			Raw::sz(&command(exe, OPEN_URL_FLAG, "%1")?),
		);
	}
	if associations.folders {
		let open_folder = command(exe, OPEN_FILE_FLAG, r"%V\.")?;
		for place in [r"Directory\shell", r"Directory\Background\shell"] {
			let verb = format!(r"{CLASSES}\{place}\{}", app.id);
			plan.value(&verb, "", Raw::sz(&folder_action(app)));
			plan.value(&verb, "Icon", Raw::sz(&exe_icon));
			plan.value(&format!(r"{verb}\command"), "", Raw::sz(&open_folder));
		}
	}
	if associations.file_types.is_empty() {
		return Ok(plan);
	}
	let open_file = command(exe, OPEN_FILE_FLAG, "%1")?;
	let exe_name = exe
		.file_name()
		.and_then(|name| name.to_str())
		.ok_or_else(|| {
			HostError::Failed(aiden_i18n::tr!(
				"association_error.no_executable_name",
				path = exe.to_string_lossy()
			))
		})?;
	let application = format!(r"{CLASSES}\Applications\{exe_name}");
	plan.value(&application, "FriendlyAppName", Raw::sz(&app.name));
	plan.value(&format!(r"{application}\shell\open\command"), "", Raw::sz(&open_file));
	for file_type in &associations.file_types {
		let type_icon = file_type.icon.as_deref().map(icon).transpose()?;
		for extension in &file_type.extensions {
			let extension = extension_of(extension)?;
			let prog_id = prog_id(app, &extension);
			let class = format!(r"{CLASSES}\{prog_id}");
			plan.value(&class, "", Raw::sz(&file_type.name));
			plan.value(&class, "FriendlyTypeName", Raw::sz(&file_type.name));
			let icon = type_icon.as_deref().unwrap_or(&exe_icon);
			plan.value(&format!(r"{class}\DefaultIcon"), "", Raw::sz(icon));
			plan.value(&format!(r"{class}\shell\open\command"), "", Raw::sz(&open_file));
			plan.value(&format!(r"{CLASSES}\.{extension}\OpenWithProgids"), &prog_id, Raw::none());
			plan.value(
				&format!(r"{application}\SupportedTypes"),
				&format!(".{extension}"),
				Raw::sz(""),
			);
		}
	}
	Ok(plan)
}

/// The `ProgID` of `app`'s files with `extension` (lowercase, no dot):
/// `<app id>.<extension>`.
#[cfg(feature = "associations")]
fn prog_id(app: &AppIdentity, extension: &str) -> String {
	format!("{}.{extension}", app.id)
}

/// `extension` without a leading dot, lowercased; fails when empty or when
/// it holds a dot, separator, space or control character.
#[cfg(feature = "associations")]
fn extension_of(extension: &str) -> Result<String, HostError> {
	let extension = extension.strip_prefix('.').unwrap_or(extension);
	let valid = !extension.is_empty()
		&& extension
			.chars()
			.all(|ch| !ch.is_control() && !ch.is_whitespace() && !r#"./\:*?"<>|"#.contains(ch));
	if valid {
		Ok(extension.to_lowercase())
	} else {
		Err(HostError::Failed(aiden_i18n::tr!(
			"association_error.invalid_extension",
			extension = format!("{extension:?}")
		)))
	}
}

/// Fails unless `id` is a non-empty run of ASCII letters, digits, `.` and
/// `-` (it names `ProgID`s and registry keys).
#[cfg(feature = "associations")]
fn check_app_id(id: &str) -> Result<(), HostError> {
	if !id.is_empty()
		&& id
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
	{
		Ok(())
	} else {
		Err(HostError::Failed(aiden_i18n::tr!(
			"association_error.invalid_app_id",
			id = format!("{id:?}")
		)))
	}
}

/// Fails unless `scheme` is a lowercase URL scheme (a letter, then letters,
/// digits, `+`, `-`, `.`) other than the [`PROTECTED`] ones.
#[cfg(feature = "associations")]
fn check_scheme(scheme: &str) -> Result<(), HostError> {
	let mut bytes = scheme.bytes();
	let valid = bytes.next().is_some_and(|b| b.is_ascii_lowercase())
		&& bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+-.".contains(&b));
	if !valid {
		return Err(HostError::Failed(aiden_i18n::tr!(
			"association_error.invalid_scheme",
			scheme = format!("{scheme:?}")
		)));
	}
	if PROTECTED.contains(&scheme) {
		return Err(HostError::Failed(format!(
			"the {scheme} scheme belongs to the system and browsers; it cannot be registered"
		)));
	}
	Ok(())
}

/// Fails when the user chose another handler for `scheme` in Settings
/// (`UrlAssociations\<scheme>\UserChoice`, which outranks
/// `Software\Classes`). A choice of the scheme's own class key is ours.
#[cfg(feature = "associations")]
fn refuse_user_choice(scheme: &str) -> Result<(), HostError> {
	let path =
		format!(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{scheme}\UserChoice");
	if !key_exists(&path)? {
		return Ok(());
	}
	let prog_id = read(&path, "ProgId")?.map_or_default(|raw| text(&raw));
	if prog_id.eq_ignore_ascii_case(scheme) {
		return Ok(());
	}
	Err(HostError::Failed(format!(
		"Windows has a default-app choice for {scheme} ({prog_id}); change it in Settings → Apps → \
		 Default apps"
	)))
}

/// This executable, as a path the shell can launch.
pub(super) fn executable() -> Result<PathBuf, HostError> {
	let exe = std::env::current_exe().map_err(|error| HostError::Failed(error.to_string()))?;
	shell_path(&exe)
}

/// `path` without a verbatim (`\\?\`) prefix, which `ShellExecuteEx` (how
/// browsers hand a link to its handler) refuses.
pub(super) fn shell_path(path: &Path) -> Result<PathBuf, HostError> {
	let mut components = path.components();
	let Some(Component::Prefix(prefix)) = components.next() else {
		return Ok(path.to_path_buf());
	};
	let mut shell = match prefix.kind() {
		Prefix::Disk(_) | Prefix::UNC(..) => return Ok(path.to_path_buf()),
		Prefix::VerbatimDisk(letter) => {
			PathBuf::from(format!("{}:\\", char::from(letter.to_ascii_uppercase())))
		},
		Prefix::VerbatimUNC(server, share) => {
			let mut root = OsString::from(r"\\");
			for part in [server, "\\".as_ref(), share, "\\".as_ref()] {
				root.push(part);
			}
			PathBuf::from(root)
		},
		Prefix::Verbatim(_) | Prefix::DeviceNS(_) => {
			return Err(HostError::Failed(format!(
				"the shell cannot launch an executable at {}",
				path.display()
			)));
		},
	};
	shell.extend(components.filter(|component| !matches!(component, Component::RootDir)));
	Ok(shell)
}

/// The shell command opening `target` (a placeholder the shell fills in:
/// `%1`, `%V`) with `exe` through `flag`: `"<exe>" <flag> "<target>"`.
#[cfg(feature = "associations")]
fn command(exe: &Path, flag: &str, target: &str) -> Result<String, HostError> {
	let exe = exe
		.to_str()
		.filter(|exe| !exe.contains('\0'))
		.ok_or_else(|| {
			HostError::Failed(aiden_i18n::tr!(
				"association_error.unusable_executable_path",
				path = exe.to_string_lossy()
			))
		})?;
	Ok(format!("{} {flag} {}", quote(exe), quote(target)))
}

/// A `DefaultIcon` value: the first icon of `path` (`"<path>",0`).
#[cfg(feature = "associations")]
fn icon(path: &Path) -> Result<String, HostError> {
	let text = path
		.to_str()
		.filter(|text| !text.contains(['\0', '"']))
		.ok_or_else(|| {
			HostError::Failed(aiden_i18n::tr!(
				"association_error.unusable_icon_path",
				path = path.to_string_lossy()
			))
		})?;
	Ok(format!("\"{text}\",0"))
}

/// `argument` quoted for `CommandLineToArgvW` (and the CRT): in double
/// quotes, with backslashes doubled before a quote (escaped as `\"`) and
/// before the closing quote.
pub(super) fn quote(argument: &str) -> String {
	let mut quoted = String::with_capacity(argument.len() + 2);
	quoted.push('"');
	let mut backslashes = 0;
	for ch in argument.chars() {
		match ch {
			'\\' => backslashes += 1,
			'"' => {
				quoted.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
				quoted.push('"');
				backslashes = 0;
			},
			_ => {
				quoted.extend(std::iter::repeat_n('\\', backslashes));
				quoted.push(ch);
				backslashes = 0;
			},
		}
	}
	quoted.extend(std::iter::repeat_n('\\', backslashes * 2));
	quoted.push('"');
	quoted
}

/// The text of a string value (lossy, without trailing NULs); empty for
/// other types.
pub(super) fn text(raw: &Raw) -> String {
	if !matches!(raw.kind, REG_SZ | REG_EXPAND_SZ) {
		return String::new();
	}
	// A trailing odd byte is not a code unit: dropped, not replaced.
	String::from_utf16le_lossy(raw.bytes.as_chunks::<2>().0.as_flattened())
		.trim_end_matches('\0')
		.to_owned()
}

/// A registry status as a result.
fn status(status: WIN32_ERROR, what: &str) -> Result<(), HostError> {
	if status == 0 {
		Ok(())
	} else {
		let error = std::io::Error::from_raw_os_error(status as i32);
		Err(HostError::Failed(format!(r"HKCU\{what}: {error}")))
	}
}

/// Whether `HKCU\<path>` exists.
#[cfg(feature = "associations")]
fn key_exists(path: &str) -> Result<bool, HostError> {
	let wide_path = wide(path);
	let mut key: HKEY = ptr::null_mut();
	// SAFETY: `wide_path` is NUL-terminated; `key` receives an open handle on
	// success, closed below.
	let result =
		unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide_path.as_ptr(), 0, KEY_READ, &mut key) };
	if result == ERROR_FILE_NOT_FOUND {
		return Ok(false);
	}
	status(result, path)?;
	// SAFETY: `key` was opened above.
	unsafe { RegCloseKey(key) };
	Ok(true)
}

/// Value `name` of `HKCU\<path>` (`None` when it or the key is absent),
/// strings unexpanded.
pub(super) fn read(path: &str, name: &str) -> Result<Option<Raw>, HostError> {
	let (wide_path, wide_name) = (wide(path), wide(name));
	let mut bytes: Vec<u8> = Vec::new();
	loop {
		let mut kind = 0;
		let mut size = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
		let data = if bytes.is_empty() {
			ptr::null_mut()
		} else {
			bytes.as_mut_ptr().cast()
		};
		// SAFETY: both strings are NUL-terminated; `data` is null (size query)
		// or `bytes`, whose length `size` holds.
		let result = unsafe {
			RegGetValueW(
				HKEY_CURRENT_USER,
				wide_path.as_ptr(),
				wide_name.as_ptr(),
				RRF_RT_ANY | RRF_NOEXPAND,
				&mut kind,
				data,
				&mut size,
			)
		};
		match result {
			ERROR_FILE_NOT_FOUND => return Ok(None),
			// Sized (or grew since): retry with room for it.
			ERROR_MORE_DATA => bytes.resize(size as usize, 0),
			0 if data.is_null() && size > 0 => bytes.resize(size as usize, 0),
			0 => {
				bytes.truncate(size as usize);
				return Ok(Some(Raw { kind, bytes }));
			},
			error => return status(error, path).map(|()| None),
		}
	}
}

/// Sets value `name` of `HKCU\<path>` to `value`, creating the key.
pub(super) fn write(path: &str, name: &str, value: &Raw) -> Result<(), HostError> {
	let (wide_path, wide_name) = (wide(path), wide(name));
	let size = u32::try_from(value.bytes.len())
		.map_err(|_| HostError::Failed(format!(r"HKCU\{path}: value too large")))?;
	// No data is a null pointer: an empty `Vec`'s dangling one is refused
	// (`ERROR_NOACCESS`) by implementations that reject low addresses.
	let data = if value.bytes.is_empty() {
		ptr::null()
	} else {
		value.bytes.as_ptr().cast()
	};
	// SAFETY: both strings are NUL-terminated; `data` is null or the `size`
	// bytes of `value`.
	let result = unsafe {
		RegSetKeyValueW(
			HKEY_CURRENT_USER,
			wide_path.as_ptr(),
			wide_name.as_ptr(),
			value.kind,
			data,
			size,
		)
	};
	status(result, path)
}

/// The value names of `HKCU\<path>` (none when the key is absent).
#[cfg(feature = "associations")]
fn value_names(path: &str) -> Result<Vec<String>, HostError> {
	let wide_path = wide(path);
	let mut key: HKEY = ptr::null_mut();
	// SAFETY: `wide_path` is NUL-terminated; `key` receives an open handle on
	// success, closed below.
	let result =
		unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide_path.as_ptr(), 0, KEY_READ, &mut key) };
	if result == ERROR_FILE_NOT_FOUND {
		return Ok(Vec::new());
	}
	status(result, path)?;
	let mut longest = 0;
	// SAFETY: `key` is open; every other out-parameter is optional (null).
	let mut result = unsafe {
		RegQueryInfoKeyW(
			key,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null(),
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			&mut longest,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
		)
	};
	let mut buffer = vec![0_u16; longest as usize + 1];
	let mut names = Vec::new();
	while result == 0 {
		let mut length = u32::try_from(buffer.len()).unwrap_or(u32::MAX);
		let index = u32::try_from(names.len()).unwrap_or(u32::MAX);
		// SAFETY: `key` is open; `buffer` holds `length` UTF-16 units, which
		// bounds the name written; the other out-parameters are optional.
		result = unsafe {
			RegEnumValueW(
				key,
				index,
				buffer.as_mut_ptr(),
				&mut length,
				ptr::null(),
				ptr::null_mut(),
				ptr::null_mut(),
				ptr::null_mut(),
			)
		};
		if result == 0 {
			names.push(String::from_utf16_lossy(&buffer[..length as usize]));
		}
	}
	// SAFETY: `key` was opened above.
	unsafe { RegCloseKey(key) };
	if result != ERROR_NO_MORE_ITEMS {
		status(result, path)?;
	}
	Ok(names)
}

/// Deletes value `name` of `HKCU\<path>` (no-op when absent).
pub(super) fn delete_value(path: &str, name: &str) -> Result<(), HostError> {
	let (wide_path, wide_name) = (wide(path), wide(name));
	// SAFETY: both strings are NUL-terminated.
	let result =
		unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide_path.as_ptr(), wide_name.as_ptr()) };
	if result == ERROR_FILE_NOT_FOUND {
		return Ok(());
	}
	status(result, path)
}

/// Deletes `HKCU\<path>` when it has neither subkeys nor values (no-op
/// when absent or in use).
#[cfg(feature = "associations")]
fn delete_key_if_empty(path: &str) -> Result<(), HostError> {
	let wide_path = wide(path);
	let mut key: HKEY = ptr::null_mut();
	// SAFETY: `wide_path` is NUL-terminated; `key` receives an open handle on
	// success, closed below.
	let result =
		unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide_path.as_ptr(), 0, KEY_READ, &mut key) };
	if result == ERROR_FILE_NOT_FOUND {
		return Ok(());
	}
	status(result, path)?;
	let (mut subkeys, mut values) = (0, 0);
	// SAFETY: `key` is open; every other out-parameter is optional (null).
	let result = unsafe {
		RegQueryInfoKeyW(
			key,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null(),
			&mut subkeys,
			ptr::null_mut(),
			ptr::null_mut(),
			&mut values,
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
			ptr::null_mut(),
		)
	};
	// SAFETY: `key` was opened above.
	unsafe { RegCloseKey(key) };
	status(result, path)?;
	if subkeys != 0 || values != 0 {
		return Ok(());
	}
	// SAFETY: `wide_path` is NUL-terminated.
	let result = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, wide_path.as_ptr()) };
	if result == ERROR_FILE_NOT_FOUND {
		return Ok(());
	}
	status(result, path)
}

/// Tells the shell file and URL associations changed.
#[cfg(feature = "associations")]
fn notify_changed() {
	// SAFETY: `SHCNE_ASSOCCHANGED` takes no items (both null).
	unsafe {
		SHChangeNotify(
			SHCNE_ASSOCCHANGED as i32,
			SHCNF_IDLIST | SHCNF_FLUSH,
			ptr::null(),
			ptr::null(),
		);
	};
}

/// The command Windows runs for `scheme` links, if any.
#[cfg(feature = "associations")]
fn effective_command(scheme: &str) -> Option<String> {
	let scheme = wide(scheme);
	let mut output = vec![0_u16; 32_768];
	let mut length = u32::try_from(output.len()).unwrap_or(u32::MAX);
	// SAFETY: `scheme` is NUL-terminated; `output` holds `length` UTF-16
	// units, which bounds the write.
	let result = unsafe {
		AssocQueryStringW(
			ASSOCF_IS_PROTOCOL | ASSOCF_NOFIXUPS,
			ASSOCSTR_COMMAND,
			scheme.as_ptr(),
			ptr::null(),
			output.as_mut_ptr(),
			&mut length,
		)
	};
	if result < 0 {
		tracing::debug!(code = result, "no command registered for the scheme");
		return None;
	}
	let end = output
		.iter()
		.position(|&unit| unit == 0)
		.unwrap_or(output.len());
	Some(String::from_utf16_lossy(&output[..end]))
}

#[cfg(test)]
mod tests {
	use super::*;
	#[cfg(feature = "associations")]
	use crate::{FileRole, FileType, UrlScheme};

	#[cfg(feature = "associations")]
	fn app() -> AppIdentity {
		AppIdentity {
			id:     "ca.rbc.aidenstudio.example".to_owned(),
			name:   "Example".to_owned(),
			icon:   None,
			bundle: crate::BundleConfig::DEFAULT,
		}
	}

	#[test]
	fn arguments_quote_for_command_line_to_argv() {
		assert_eq!(
			quote(r"C:\Program Files\Example\example.exe"),
			r#""C:\Program Files\Example\example.exe""#
		);
		assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
		assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
		assert_eq!(quote(r"C:\dir\"), r#""C:\dir\\""#);
		assert_eq!(quote(""), r#""""#);
	}

	#[cfg(feature = "associations")]
	#[test]
	fn open_commands_pass_the_link_or_file_after_its_flag() {
		let exe = Path::new(r"C:\Program Files\Example\example.exe");
		assert_eq!(
			command(exe, OPEN_URL_FLAG, "%1").unwrap(),
			r#""C:\Program Files\Example\example.exe" --open-url "%1""#
		);
		assert_eq!(
			command(exe, OPEN_FILE_FLAG, "%1").unwrap(),
			r#""C:\Program Files\Example\example.exe" --open-file "%1""#
		);
	}

	#[test]
	fn verbatim_paths_become_launchable() {
		assert_eq!(
			shell_path(Path::new(r"\\?\C:\Apps\example.exe")).unwrap(),
			PathBuf::from(r"C:\Apps\example.exe")
		);
		assert_eq!(
			shell_path(Path::new(r"\\?\UNC\server\share\example.exe")).unwrap(),
			PathBuf::from(r"\\server\share\example.exe")
		);
	}

	#[cfg(feature = "associations")]
	#[test]
	fn prog_ids_are_the_app_id_and_the_bare_lowercase_extension() {
		let extension = extension_of(".MD").unwrap();
		assert_eq!(prog_id(&app(), &extension), "ca.rbc.aidenstudio.example.md");
		assert!(extension_of("").is_err());
		assert!(extension_of("tar.gz").is_err());
		assert!(extension_of(r"a\b").is_err());
	}

	#[cfg(feature = "associations")]
	#[test]
	fn protected_and_malformed_schemes_are_refused() {
		for scheme in ["http", "https", "file", "mailto", "javascript"] {
			let associations = Associations {
				schemes:    vec![UrlScheme { scheme: scheme.to_owned(), name: "x".to_owned() }],
				file_types: Vec::new(),
				folders:    false,
			};
			assert!(plan(&app(), &associations, Path::new(r"C:\k.exe")).is_err(), "{scheme}");
		}
		for scheme in ["Example", "1example", "kra ken", ""] {
			assert!(check_scheme(scheme).is_err(), "{scheme:?}");
		}
		assert!(check_scheme("web+example").is_ok());
	}

	#[cfg(feature = "associations")]
	#[test]
	fn plan_writes_the_scheme_and_file_type_keys() {
		let associations = Associations {
			schemes:    vec![UrlScheme {
				scheme: "example".to_owned(),
				name:   "Example link".to_owned(),
			}],
			file_types: vec![FileType {
				name:       "Markdown".to_owned(),
				extensions: vec!["md".to_owned(), "MD".to_owned()],
				mime_types: vec!["text/markdown".to_owned()],
				role:       FileRole::Editor,
				uti:        None,
				icon:       None,
			}],
			folders:    true,
		};
		let plan = plan(&app(), &associations, Path::new(r"C:\K\example.exe")).unwrap();
		let value = |path: &str, name: &str| {
			plan
				.entries
				.iter()
				.find(|entry| entry.path == path && entry.name == name)
				.map(|entry| entry.value.clone())
		};
		assert_eq!(value(r"Software\Classes\example", ""), Some(Raw::sz("URL:Example link")));
		assert_eq!(value(r"Software\Classes\example", "URL Protocol"), Some(Raw::sz("")));
		assert_eq!(
			value(r"Software\Classes\example\shell\open\command", ""),
			Some(Raw::sz(r#""C:\K\example.exe" --open-url "%1""#))
		);
		assert_eq!(
			value(r"Software\Classes\.md\OpenWithProgids", "ca.rbc.aidenstudio.example.md"),
			Some(Raw::none())
		);
		// The system's media type stays authoritative: nothing else is set on
		// the extension's own key.
		assert!(
			plan
				.entries
				.iter()
				.all(|entry| entry.path != r"Software\Classes\.md")
		);
		assert_eq!(
			value(r"Software\Classes\ca.rbc.aidenstudio.example.md\DefaultIcon", ""),
			Some(Raw::sz(r#""C:\K\example.exe",0"#))
		);
		assert_eq!(
			value(r"Software\Classes\Applications\example.exe\SupportedTypes", ".md"),
			Some(Raw::sz(""))
		);
		// The upper-case duplicate extension adds nothing.
		assert_eq!(
			plan
				.entries
				.iter()
				.filter(|entry| entry.name == ".md")
				.count(),
			1
		);
		// Folders and the inside of an open folder; a drive root's `C:\`
		// arrives as `C:\\.`, not as `C:"`.
		for place in [r"Directory\shell", r"Directory\Background\shell"] {
			let verb = format!(r"Software\Classes\{place}\ca.rbc.aidenstudio.example");
			assert_eq!(value(&verb, ""), Some(Raw::sz("Open in Example")));
			assert_eq!(
				value(&format!(r"{verb}\command"), ""),
				Some(Raw::sz(r#""C:\K\example.exe" --open-file "%V\.""#))
			);
		}
		let keys = |prefix: &str| plan.keys.iter().position(|key| key == prefix).unwrap();
		assert!(keys(r"Software\Classes\example") < keys(r"Software\Classes\example\shell"));
		assert!(
			keys(r"Software\Classes\example\shell") < keys(r"Software\Classes\example\shell\open")
		);
	}
}
