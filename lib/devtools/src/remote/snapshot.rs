//! Panel snapshots for the desktop inspector's private pipe. Each domain has
//! its own revision: changing an animation does not copy the Console log or
//! a Performance recording. Queued updates keep the newest copy per domain.

use serde::{Deserialize, Serialize};
use aiden_ui::NodeId;

use crate::Model;

#[derive(Deserialize, Serialize)]
struct Core {
	version:  u64,
	title:    String,
	selected: Option<NodeId>,
	picking:  bool,
}

macro_rules! panels {
	($($(#[$attr:meta])* $panel:ident),+ $(,)?) => {
		#[derive(Default)]
		pub(super) struct Versions {
			core: Option<u64>,
			pub(super) locale: Option<u64>,
			$($(#[$attr])* $panel: u64,)+
		}

		#[derive(Default, Deserialize, Serialize)]
		pub(super) struct Snapshot {
			core: Option<Core>,
			locale: Option<String>,
			$($(#[$attr])* $panel: Option<crate::$panel::Model>,)+
		}

		impl Versions {
			pub(super) fn take(&mut self, model: &Model) -> Snapshot {
				let mut snapshot = Snapshot::default();
				if self.core != Some(model.version) {
					self.core = Some(model.version);
					snapshot.core = Some(Core { version: model.version, title: model.title.clone(), selected: model.selected, picking: model.picking });
				}
				let locale = aiden_i18n::revision();
				if self.locale != Some(locale) {
					self.locale = Some(locale);
					snapshot.locale = Some(aiden_i18n::active_locale().tag().to_owned());
				}
				$($(#[$attr])* if self.$panel != model.$panel.version {
					self.$panel = model.$panel.version;
					snapshot.$panel = Some(model.$panel.clone());
				})+
				snapshot
			}
		}

		impl Snapshot {
			pub(super) fn merge(&mut self, newer: Self) {
				if newer.core.is_some() { self.core = newer.core; }
				if newer.locale.is_some() { self.locale = newer.locale; }
				$($(#[$attr])* if newer.$panel.is_some() { self.$panel = newer.$panel; })+
			}

			pub(super) fn apply(self, model: &mut Model) {
				if let Some(core) = self.core {
					model.version = core.version;
					model.title = core.title;
					model.selected = core.selected;
					model.picking = core.picking;
				}
				if let Some(tag) = self.locale && let Ok(locale) = aiden_i18n::Locale::parse(&tag) {
					aiden_i18n::pin(locale);
				}
				$($(#[$attr])* if let Some(panel) = self.$panel { model.$panel = panel; })+
			}
		}
	};
}

panels!(
	elements,
	styles,
	console,
	#[cfg(feature = "sources")]
	sources,
	perf,
	memory,
	application,
	layers,
	a11y,
	audits,
	recorder,
	animations,
	rendering,
	device
);

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_slow_front_gets_the_latest_change_to_each_panel_including_clears() {
		let mut agent = Model::default();
		let mut versions = Versions { locale: Some(aiden_i18n::revision()), ..Versions::default() };
		agent.console.version = 1;
		agent.console.errors = 3;
		let mut waiting = versions.take(&agent);
		agent.title = "Renamed".into();
		agent.version += 1;
		agent.perf.version = 1;
		agent.perf.recording = Some(42);
		waiting.merge(versions.take(&agent));
		agent.console.version += 1;
		agent.console.errors = 0;
		waiting.merge(versions.take(&agent));

		let mut bytes = Vec::new();
		ciborium::into_writer(&waiting, &mut bytes).unwrap();
		let received: Snapshot = ciborium::from_reader(bytes.as_slice()).unwrap();
		let mut front = Model::default();
		front.console.errors = 1;
		received.apply(&mut front);
		assert_eq!(front.console.errors, 0, "a clear supersedes the older console snapshot");
		assert_eq!(front.perf.recording, Some(42), "unrelated changes survive coalescing");
		assert_eq!(front.title, "Renamed");
	}
}
