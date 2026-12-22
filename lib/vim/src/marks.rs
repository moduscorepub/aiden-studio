//! Local buffer marks (`m<a-z>`, `'<a-z>`, backtick marks, `''`).

use aiden_hash::HashMap;
use aiden_textbuf::{Bias, ChangeSet, Rope};

/// Buffer-local Vim marks, automatically remapped across edits.
#[derive(Clone, Debug, Default)]
pub struct Marks {
	/// Named local marks `'a`–`'z` (byte offsets).
	local:     HashMap<char, usize>,
	/// Last jump position (`''` / double-backtick).
	last_jump: Option<usize>,
}

impl Marks {
	/// Sets local mark `name` (`a`–`z`) to byte `offset`.
	pub fn set(&mut self, name: char, offset: usize) -> bool {
		if name.is_ascii_lowercase() {
			self.local.insert(name, offset);
			true
		} else {
			false
		}
	}

	/// Records `offset` as the last-jump mark (`''` / double-backtick).
	pub const fn set_last_jump(&mut self, offset: usize) {
		self.last_jump = Some(offset);
	}

	/// Looks up mark `name` (`a`–`z`, `'` or `` ` ``), clamped to `rope`.
	#[must_use]
	pub fn get(&self, name: char, rope: &Rope) -> Option<usize> {
		let raw = match name {
			'\'' | '`' => self.last_jump?,
			c if c.is_ascii_lowercase() => *self.local.get(&c)?,
			_ => return None,
		};
		Some(rope.floor_char(raw.min(rope.len())))
	}

	/// Remaps every stored mark offset through `changes`.
	pub fn map_changes(&mut self, changes: &ChangeSet) {
		if changes.is_empty() {
			return;
		}
		for pos in self.local.values_mut() {
			let mut mapper = changes.mapper();
			*pos = mapper.map(*pos, Bias::Before);
		}
		if let Some(pos) = &mut self.last_jump {
			let mut mapper = changes.mapper();
			*pos = mapper.map(*pos, Bias::Before);
		}
	}
}
