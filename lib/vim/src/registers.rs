//! Vim registers: unnamed (`""`), yank (`"0`), numbered (`"1`–`"9`),
//! named (`"a`–`"z`, uppercase appends), system clipboard (`"+` / `"*`),
//! and black hole (`"_`).

use aiden_hash::HashMap;

/// Shape of text stored in a register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RegisterKind {
	/// Plain characterwise text.
	#[default]
	Charwise,
	/// Whole line(s); pastes on a new line below/above.
	Linewise,
	/// Rectangular block of lines (`\n`-separated rows).
	Blockwise,
}

/// Stored register content.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RegisterEntry {
	/// Register payload.
	pub text: String,
	/// Selection shape when captured.
	pub kind: RegisterKind,
}

impl RegisterEntry {
	/// Creates a new register entry.
	#[must_use]
	pub fn new(text: impl Into<String>, kind: RegisterKind) -> Self {
		Self { text: text.into(), kind }
	}
}

/// Bank of Vim registers.
#[derive(Clone, Debug, Default)]
pub struct RegisterBank {
	/// Unnamed register (`""`).
	unnamed:  Option<RegisterEntry>,
	/// Latest yank (`"0`).
	yank:     Option<RegisterEntry>,
	/// Small/delete ring (`"1`–`"9`).
	numbered: [Option<RegisterEntry>; 9],
	/// Named registers (`"a`–`"z`).
	named:    HashMap<char, RegisterEntry>,
}

impl RegisterBank {
	/// Whether `c` is a valid register name after `"`.
	#[must_use]
	pub const fn is_valid_name(c: char) -> bool {
		matches!(c, '"' | '0'..='9' | 'a'..='z' | 'A'..='Z' | '+' | '*' | '_')
	}

	/// Stores `entry` in `reg` (or the unnamed register when `None`).
	///
	/// - `"_` (black hole) discards the write completely.
	/// - Uppercase `'A'..='Z'` appends to the corresponding lowercase register.
	/// - `"+` / `"*` writes to `clipboard_out` in addition to the unnamed
	///   register.
	/// - Yanks populate `"0`; linewise/multi-char deletes shift `"1`–`"9`.
	pub fn write(
		&mut self,
		reg: Option<char>,
		entry: RegisterEntry,
		is_yank: bool,
		clipboard_out: &mut Option<String>,
	) {
		if reg == Some('_') {
			return;
		}
		match reg {
			None | Some('"') => {
				if is_yank {
					self.yank = Some(entry.clone());
				} else if entry.kind == RegisterKind::Linewise || entry.text.contains('\n') {
					self.push_numbered(entry.clone());
				}
				self.unnamed = Some(entry);
			},
			Some('+' | '*') => {
				*clipboard_out = Some(entry.text.clone());
				if is_yank {
					self.yank = Some(entry.clone());
				}
				self.unnamed = Some(entry);
			},
			Some(c @ 'a'..='z') => {
				self.named.insert(c, entry.clone());
				self.unnamed = Some(entry);
			},
			Some(c @ 'A'..='Z') => {
				let lower = c.to_ascii_lowercase();
				let combined = if let Some(existing) = self.named.get_mut(&lower) {
					if existing.kind == RegisterKind::Linewise
						&& !existing.text.ends_with('\n')
						&& !entry.text.is_empty()
					{
						existing.text.push('\n');
					}
					existing.text.push_str(&entry.text);
					if entry.kind == RegisterKind::Linewise {
						existing.kind = RegisterKind::Linewise;
					}
					existing.clone()
				} else {
					self.named.insert(lower, entry.clone());
					entry
				};
				self.unnamed = Some(combined);
			},
			Some('0') => {
				self.yank = Some(entry.clone());
				self.unnamed = Some(entry);
			},
			Some(c @ '1'..='9') => {
				let idx = (c as usize) - ('1' as usize);
				self.numbered[idx] = Some(entry.clone());
				self.unnamed = Some(entry);
			},
			Some(_) => {},
		}
	}

	/// Reads register `reg` (or unnamed when `None`).
	///
	/// For `"+` and `"*`, uses `clipboard` when provided, falling back to the
	/// unnamed register if the host supplied no clipboard text.
	#[must_use]
	pub fn read(&self, reg: Option<char>, clipboard: Option<&str>) -> Option<RegisterEntry> {
		match reg {
			None | Some('"') => self.unnamed.clone(),
			Some('_') => None,
			Some('0') => self.yank.clone(),
			Some(c @ '1'..='9') => self.numbered[(c as usize) - ('1' as usize)].clone(),
			Some(c @ ('a'..='z' | 'A'..='Z')) => self.named.get(&c.to_ascii_lowercase()).cloned(),
			Some('+' | '*') => match clipboard {
				Some(text) => {
					let kind = if text.ends_with('\n')
						&& self
							.unnamed
							.as_ref()
							.is_some_and(|u| u.text == text && u.kind == RegisterKind::Linewise)
					{
						RegisterKind::Linewise
					} else {
						RegisterKind::Charwise
					};
					Some(RegisterEntry::new(text, kind))
				},
				None => self.unnamed.clone(),
			},
			Some(_) => None,
		}
	}

	/// Shifts `"1`–`"9` down by one and puts `entry` in `"1`.
	fn push_numbered(&mut self, entry: RegisterEntry) {
		for i in (1..self.numbered.len()).rev() {
			self.numbered[i] = self.numbered[i - 1].take();
		}
		self.numbered[0] = Some(entry);
	}
}
