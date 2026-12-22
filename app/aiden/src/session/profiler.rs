//! Profile blocks: panes showing a process's sampled call stacks as a flame
//! graph, opened from a task-manager block's row menu (Profile).
//!
//! The session keeps what a block is ([`ProfileBlock`]: the process, the
//! profile's file, how far recording got) and how it is shown (inverted,
//! idle samples shown), which every window shows the same and the published
//! structure restores. A block lives on its process's host: this machine's
//! processes record in the window that started it, another host's in that
//! host's session daemon, which every window follows ([`Take::Recording`]'s
//! `hosted`); either says here when it ends ([`Take`]). The loaded profile,
//! zoom, selection and search are each window's (`crate::view::profiler`).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::{Body, Pane, Session, file::Where, hosts};

/// What a profile block calls itself before it knows its process.
pub const TITLE: &str = "Profile";

/// How far a profile block's recording got.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Take {
	/// The window that started it (or, `hosted`, the host's daemon) samples
	/// the process: since `since` (Unix ms) for up to `secs` seconds.
	Recording {
		/// When sampling started (Unix ms).
		since:  u64,
		/// The longest it samples (s).
		secs:   u32,
		/// The host's daemon records it, and every window follows it there.
		#[serde(default, skip_serializing_if = "std::ops::Not::not")]
		hosted: bool,
	},
	/// The file holds the profile, sampled for `ms` (0: unknown).
	Recorded {
		/// How long it sampled (ms).
		ms: u64,
	},
	/// Recording failed: what happened and the details.
	Failed {
		/// One sentence.
		title:  String,
		/// The tool's message or what to do.
		detail: String,
	},
}

/// A profile block: a process's sampled call stacks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBlock {
	/// The profile's file (written once recording ends).
	pub path:      PathBuf,
	/// The process's name.
	pub process:   String,
	/// Its id.
	pub pid:       u32,
	/// How far recording got.
	pub take:      Take,
	/// Bottom up: the innermost functions at the top, their callers under
	/// them.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub inverted:  bool,
	/// Samples parked in a blocking wait show too.
	#[serde(default, skip_serializing_if = "std::ops::Not::not")]
	pub show_idle: bool,
}

impl ProfileBlock {
	/// Opens a recorded profile (rather than starting a recording).
	pub fn recorded(path: PathBuf) -> Self {
		let process = path
			.file_name()
			.and_then(|n| n.to_str())
			.and_then(|n| n.split(['.', '-']).next())
			.unwrap_or(TITLE)
			.to_owned();
		Self {
			path,
			process,
			pid: 0,
			take: Take::Recorded { ms: 0 },
			inverted: false,
			show_idle: false,
		}
	}

	/// A block about to record `process` (`pid`) into `path` for up to
	/// `secs`, starting at `since` (Unix ms); `hosted`: the host's daemon
	/// records it.
	pub const fn recording(
		path: PathBuf,
		process: String,
		pid: u32,
		since: u64,
		secs: u32,
		hosted: bool,
	) -> Self {
		Self {
			path,
			process,
			pid,
			take: Take::Recording { since, secs, hosted },
			inverted: false,
			show_idle: false,
		}
	}
}

impl Pane {
	/// A profile block in `cwd`.
	pub(super) fn profile_block(id: u64, cwd: PathBuf, block: ProfileBlock) -> Self {
		Self { body: Body::Profile(Box::new(block)), ..Self::new(id, cwd, None) }
	}

	/// A profile block's process, file and recording.
	pub fn profile(&self) -> Option<&ProfileBlock> {
		match &self.body {
			Body::Profile(block) => Some(block),
			_ => None,
		}
	}

	/// A profile block's process, file and recording, mutably.
	pub fn profile_mut(&mut self) -> Option<&mut ProfileBlock> {
		match &mut self.body {
			Body::Profile(block) => Some(block),
			_ => None,
		}
	}
}

impl Session {
	/// Opens `block` on `host` (where its file is) beside the focused pane
	/// there; it takes focus. Returns its id.
	pub fn new_profile(&mut self, host: hosts::HostId, block: ProfileBlock) -> u64 {
		tracing::debug!(kind = "profile", pid = block.pid, "profile block requested");
		if self.current_host() != host {
			self.switch_host(host);
		}
		let cwd = self.start_dir();
		let focus = self.focus_id();
		let id = self.id();
		self.push_pane(Pane::profile_block(id, cwd, block));
		self.open_beside(focus, id);
		id
	}

	/// Opens a profile on its attached host at the requested placement.
	pub fn place_profile(
		&mut self,
		host: hosts::HostId,
		block: ProfileBlock,
		how: Where,
	) -> Option<u64> {
		self.host(host)?;
		if self.current_host() != host {
			self.switch_host(host);
		}
		let cwd = block
			.path
			.parent()
			.filter(|p| !p.as_os_str().is_empty())
			.map_or_else(|| self.start_dir(), std::path::Path::to_path_buf);
		let focus = self.focus_id();
		let id = self.id_on(host);
		self.push_pane(Pane::profile_block(id, cwd, block));
		self.put(focus, id, how);
		Some(id)
	}

	/// Changes block `id` with `change` and publishes it when that changed
	/// anything.
	fn edit_profile(&mut self, id: u64, change: impl FnOnce(&mut ProfileBlock)) {
		let Some(block) = self.pane_mut(id).and_then(Pane::profile_mut) else {
			return;
		};
		let was = block.clone();
		change(block);
		if *block != was {
			self.touch();
		}
	}

	/// Says how far block `id`'s recording got.
	pub fn set_profile_take(&mut self, id: u64, take: Take) {
		self.edit_profile(id, |block| block.take = take);
	}

	/// Says where block `id`'s file is (the host named it).
	pub fn set_profile_path(&mut self, id: u64, path: PathBuf) {
		self.edit_profile(id, |block| block.path = path);
	}

	/// Records block `id` again into `path`.
	pub fn rerecord_profile(&mut self, id: u64, path: PathBuf, take: Take) {
		self.edit_profile(id, |block| {
			block.path = path;
			block.take = take;
		});
	}

	/// Shows block `id` bottom up (`inverted`) or top down.
	pub fn set_profile_inverted(&mut self, id: u64, inverted: bool) {
		self.edit_profile(id, |block| block.inverted = inverted);
	}

	/// Shows or hides block `id`'s idle samples.
	pub fn set_profile_show_idle(&mut self, id: u64, show: bool) {
		self.edit_profile(id, |block| block.show_idle = show);
	}
}

#[cfg(test)]
mod tests {
	use std::path::PathBuf;

	use super::{ProfileBlock, Session, hosts};
	use crate::settings::Settings;

	#[test]
	fn a_profile_block_opens_on_its_hosts_space() {
		let mut s = Session::new(Settings::default(), PathBuf::from("/tmp"), true);
		let mut remote = hosts::Host::local(1, aiden_lens::Registry::default());
		remote.id = 1;
		remote.kind = hosts::HostKind::Remote(String::from("test"));
		s.hosts.push(remote);
		s.new_space_on(1, Some(String::from("remote")));
		s.switch_host(hosts::LOCAL);
		let on = |s: &Session, id: u64| {
			s.tabs
				.iter()
				.find(|t| t.blocks().into_iter().any(|b| b == id))
				.map(|t| hosts::host_of(t.space))
		};
		for host in [1, hosts::LOCAL] {
			let block = ProfileBlock::recording(PathBuf::new(), String::from("yes"), 7, 1, 20, true);
			let id = s.new_profile(host, block);
			assert_eq!(s.current_host(), host);
			assert_eq!(hosts::host_of(id), host);
			assert_eq!(s.focus_id(), Some(id));
			assert_eq!(on(&s, id), Some(host), "in a tab of the host's space");
		}
	}
}
