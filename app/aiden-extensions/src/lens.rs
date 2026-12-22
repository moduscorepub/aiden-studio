//! Plugin command lenses as `aiden_term::Lenses`.
//!
//! The host's catalog decides which commands a plugin claims, so every
//! replica of a pane (the
//! daemon, each window, iOS, the web tab) opens the same lens on the same
//! bytes. Replicas without the plugin's Lua open a [`MirrorLens`] that keeps
//! the block and waits for the host's view, which arrives out of band
//! (`Screen::set_lens_view`). The host itself opens a `HostLens`, which
//! feeds the capture to the plugin's worker (desktop only).

use std::sync::{Arc, PoisonError, RwLock};

use aiden_lens::{Invocation, Lens, OutputLine, Registry, command::Command};

use crate::catalog::Catalog;
#[cfg(desktop)]
use crate::host::{In, LensRun, Msg, Router};

/// The lens claims every replica of one host shares; windows update theirs
/// in place when the host's catalog changes.
#[derive(Clone, Debug, Default)]
pub struct Rules(Arc<RwLock<Arc<Catalog>>>);

impl Rules {
	/// Rules claiming what `catalog` claims.
	#[must_use]
	pub fn new(catalog: Catalog) -> Self {
		Self(Arc::new(RwLock::new(Arc::new(catalog))))
	}

	/// Replace the catalog every holder of these rules sees.
	pub fn set(&self, catalog: Catalog) {
		*self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(catalog);
	}

	/// The current catalog.
	#[must_use]
	pub fn get(&self) -> Arc<Catalog> {
		Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
	}
}

/// `aiden_term::Lenses`: plugin claims first, then the built-in
/// [`Registry`].
#[derive(Debug)]
pub struct Lenses {
	/// The host's claims.
	rules:   Rules,
	/// The built-in lenses, asked when no plugin claims the command (the
	/// replica's, with its switches).
	builtin: Registry,
	/// The pane's link to the plugins' workers, on the host.
	#[cfg(desktop)]
	host:    Option<HostLink>,
}

impl Lenses {
	/// Lenses for a replica that doesn't run the plugins' Lua: claimed
	/// commands open a [`MirrorLens`], the rest go to `builtin`.
	#[must_use]
	pub fn mirror(rules: Rules, builtin: Registry) -> Arc<Self> {
		Arc::new(Self {
			rules,
			builtin,
			#[cfg(desktop)]
			host: None,
		})
	}

	/// Lenses for a pane of the host running the plugins: claimed commands
	/// open a [`HostLens`] feeding the plugin's worker through `link`, the
	/// rest go to `builtin`.
	#[cfg(desktop)]
	#[must_use]
	pub fn host(rules: Rules, link: HostLink, builtin: Registry) -> Arc<Self> {
		Arc::new(Self { rules, builtin, host: Some(link) })
	}
}

impl aiden_term::Lenses for Lenses {
	fn open(&self, run: &Invocation<'_>) -> Option<Box<dyn Lens>> {
		if let Some(cmd) = Command::parse(run)
			&& let Some(claim) = self.rules.get().claim(&cmd)
		{
			tracing::debug!(lens = claim, "plugin lens claimed");
			#[cfg(desktop)]
			if let Some(link) = &self.host {
				return Some(Box::new(HostLens::new(&claim, run, &cmd, link.clone())));
			}
			return Some(Box::new(MirrorLens::new(&claim)));
		}
		aiden_term::Lenses::open(&self.builtin, run)
	}
}

/// A host pane's link to the plugins' workers: lens captures go to the
/// worker serving the claiming plugin when the capture opens.
#[cfg(desktop)]
#[derive(Clone, Debug)]
pub struct HostLink {
	/// The pane.
	pane:   u64,
	/// The workers.
	router: Router,
}

#[cfg(desktop)]
impl HostLink {
	/// The link of pane `pane`.
	pub(crate) const fn new(pane: u64, router: Router) -> Self {
		Self { pane, router }
	}
}

/// The host's lens for a plugin-claimed command.
///
/// It feeds the capture to the plugin's worker (the one serving the plugin
/// when the block opened, even across a reload) and shows no view of its
/// own; the worker's view arrives out of band like a mirror's.
#[cfg(desktop)]
#[derive(Debug)]
pub struct HostLens {
	/// `plugin.<plugin>.<lens>`.
	id:       String,
	/// The claiming plugin.
	plugin:   String,
	/// The command.
	run:      LensRun,
	/// The pane's link.
	link:     HostLink,
	/// The worker and block the capture opened on.
	open:     Option<(flume::Sender<Msg>, u32)>,
	/// Whether the command finished.
	finished: bool,
}

#[cfg(desktop)]
impl HostLens {
	/// The lens for claim `claim` (`<plugin>.<lens>`) of `cmd`.
	fn new(claim: &str, run: &Invocation<'_>, cmd: &Command<'_>, link: HostLink) -> Self {
		let (plugin, lens) = claim.split_once('.').unwrap_or((claim, ""));
		Self {
			id: format!("plugin.{claim}"),
			plugin: plugin.to_owned(),
			run: LensRun::new(lens, run, cmd),
			link,
			open: None,
			finished: false,
		}
	}

	/// Sends `input` to the worker the capture opened on.
	fn send(&self, input: impl FnOnce(u64, u32) -> In) {
		if let Some((tx, block)) = &self.open {
			let _ = tx.send(Msg::In(input(self.link.pane, *block)));
		}
	}
}

#[cfg(desktop)]
impl Lens for HostLens {
	fn id(&self) -> &str {
		&self.id
	}

	fn keeps(&self) -> bool {
		true
	}

	fn opened(&mut self, block: aiden_term::SurfaceId) {
		if !self.finished {
			self.send(|pane, block| In::LensDrop { pane, block });
		}
		let block = block.get();
		self.finished = false;
		self.open = self.link.router.sender(&self.plugin).map(|tx| (tx, block));
		self
			.link
			.router
			.lens_opened(self.link.pane, block, &self.plugin);
		let run = self.run.clone();
		self.send(|pane, block| In::LensOpen { pane, block, run });
	}

	fn line(&mut self, line: &OutputLine) {
		self.send(|pane, block| In::LensLine { pane, block, line: line.clone() });
	}

	fn finish(&mut self, status: i32) {
		self.send(|pane, block| In::LensFinish { pane, block, status });
		self.finished = true;
	}

	fn view(&mut self) -> Option<serde_json::Value> {
		None
	}
}

#[cfg(desktop)]
impl Drop for HostLens {
	fn drop(&mut self) {
		if !self.finished {
			self.send(|pane, block| In::LensDrop { pane, block });
		}
	}
}

/// A replica's lens for a host-claimed command.
///
/// It has no view of its own (`view() == None`), `keeps() == true`, and id
/// `plugin.<plugin>.<lens>` (so the block role is
/// `lens.plugin.<plugin>.<lens>`). The host's view arrives out of band.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MirrorLens {
	/// `plugin.<plugin>.<lens>`.
	id: String,
}

impl MirrorLens {
	/// The mirror of lens `claim` (`<plugin>.<lens>`).
	#[must_use]
	pub fn new(claim: &str) -> Self {
		Self { id: format!("plugin.{claim}") }
	}
}

impl Lens for MirrorLens {
	fn id(&self) -> &str {
		&self.id
	}

	fn keeps(&self) -> bool {
		true
	}

	fn line(&mut self, _line: &OutputLine) {}

	fn finish(&mut self, _status: i32) {}

	fn view(&mut self) -> Option<serde_json::Value> {
		None
	}
}

#[cfg(test)]
mod tests {
	use aiden_term::Lenses as _;

	use super::*;
	use crate::catalog::{Entry, LensRule, Status};

	fn catalog(status: Status) -> Catalog {
		Catalog {
			plugins: vec![Entry {
				id: "hello".into(),
				lenses: vec![LensRule {
					id:       "greet".into(),
					patterns: vec!["aiden-hello *".into()],
				}],
				host: true,
				status,
				..Entry::default()
			}],
			..Catalog::default()
		}
	}

	fn open(lenses: &Lenses, line: &str) -> Option<Box<dyn Lens>> {
		lenses.open(&Invocation { line, typed: line, cwd: None })
	}

	#[test]
	fn claims_then_builtin() {
		let rules = Rules::new(catalog(Status::Ready));
		let lenses = Lenses::mirror(rules.clone(), Registry::default());
		let mut lens = open(&lenses, "aiden-hello a b").expect("claimed");
		assert_eq!(lens.id(), "plugin.hello.greet");
		assert!(lens.keeps());
		lens.finish(0);
		assert_eq!(lens.view(), None);
		assert!(open(&lenses, "aiden-hello a | cat").is_none());
		assert!(open(&lenses, "git log").is_some_and(|l| !l.id().starts_with("plugin.")));

		rules.set(catalog(Status::Disabled));
		assert!(open(&lenses, "aiden-hello a b").is_none());
	}
}
