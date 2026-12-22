//! Where a pane is: its directory (dim parents, strong leaf) and the git part
//! after it (branch icon, branch, change counts, upstream distance).
//!
//! Shared by the pane headers ([`super::stage`]), the widget bar's Branch
//! widget ([`super::widgets`]) and the file tree's footer ([`super::files`]).
//! The summaries come from [`crate::gitinfo`]; outside a git checkout there is
//! no git part. Styles: `styles/place.css`.
//!
//! DOM: `span.tn-git[title] > [svg (branch), span.br[.det], span.n.bad
//! (conflicted), span.n.mod (modified), span.n.stg (staged), span.n.new
//! (untracked), span.ab.up (ahead), span.ab.dn (behind)]`, mounted once by
//! [`GitPart::mount`] and kept: each count's text is its number (the `!` `●`
//! `+` `?` `↑` `↓` marks are `::before` content), a count at 0 is `[hidden]`,
//! so a changed count rolls its digits (`-aiden-text-effect: numeric`).

use std::fmt::Write as _;

use aiden_effects::glyph::DocumentGlyphEffects as _;
use aiden_i18n::tr;
use aiden_ui::{
	Document, NodeId, RetainedComponent, Tag,
	css::{Keyword as K, Property as P},
	ui,
};
use aiden_studio_icons::Icon;

use crate::gitinfo::Summary;

pub(super) const PLACE: aiden_ui::Sheet = aiden_ui::sheet!("../../styles/place.css", effects);

/// Fills `host` with `path` (`~`-abbreviated) as dim parents and a strong
/// leaf: `~/work/` `aiden`.
pub fn path(ui: &mut Document, host: NodeId, path: &str) {
	let (dir, leaf) = if path.is_empty() {
		("", "")
	} else {
		match path.rfind('/') {
			Some(i) if i + 1 < path.len() => path.split_at(i + 1),
			_ => ("", path),
		}
	};
	ui!(patch ui, host =>
		<span>
			if !dir.is_empty() {
				<span class="dim">{dir}</span>
			}
			if !leaf.is_empty() {
				<span class="leaf">{leaf}</span>
			}
		</span>
	);
}

/// A place's retained branch and counts. Callers own layout classes such
/// as `sep`; the template owns the glyph, branch and numeric leaves.
#[derive(Clone, Copy, Default)]
pub struct GitPart {
	/// The host span, shared with the surrounding place label.
	pub root: NodeId,
}

impl GitPart {
	/// Prepares a hidden branch slot until the first checkout summary arrives.
	pub fn mount(ui: &mut Document, root: NodeId) -> Self {
		ui!(patch ui, root => <span class="tn-git" style="display:none"/>);
		Self { root }
	}

	/// Hiding outside a checkout retains the same count nodes for the next one.
	pub fn sync(&self, ui: &mut Document, summary: Option<&Summary>) {
		let Some(s) = summary else {
			ui.style(self.root).set(P::Display, K::None);
			ui.remove_attr(self.root, "title");
			return;
		};
		ui.style(self.root).clear(P::Display);
		ui!(patch ui, self.root =>
			<span class="tn-git" title={describe(s)}>
				<i:branch/>
				<span class="br" class:det={s.branch.is_none()}>{name(s)}</span>
				<Count class="n bad" props={s.conflicted} memo={s.conflicted}/>
				<Count class="n mod" props={s.modified} memo={s.modified}/>
				<Count class="n stg" props={s.staged} memo={s.staged}/>
				<Count class="n new" props={s.untracked} memo={s.untracked}/>
				<Count class="ab up" props={s.ahead} memo={s.ahead}/>
				<Count class="ab dn" props={s.behind} memo={s.behind}/>
			</span>
		);
	}
}

struct Count;

impl RetainedComponent for Count {
	type Action = std::convert::Infallible;
	type Props<'a> = u32;
	type State = ();

	fn mount(doc: &mut Document, parent: NodeId, n: u32) -> (NodeId, ()) {
		let node = doc.create(Tag::Span);
		doc.append(parent, node);
		count(doc, node, n);
		(node, ())
	}

	fn patch(doc: &mut Document, node: NodeId, _: &mut (), n: u32) {
		count(doc, node, n);
	}
}

/// Shows `n` in a count `node`, or hides it at 0. A count that appears
/// shows its number at once; one already shown rolls to it.
fn count(ui: &mut Document, node: NodeId, n: u32) {
	let appears = ui.attr(node, "hidden").is_some();
	ui.set_attr(node, "hidden", n == 0);
	if n == 0 {
		return;
	}
	ui.set_text(node, n.format_into(&mut std::fmt::NumBuffer::new()));
	if appears {
		ui.clear_glyph_effects(node);
	}
}

/// The branch, else the detached commit (7 characters), else `HEAD`.
fn name(s: &Summary) -> String {
	s.branch.clone().unwrap_or_else(|| {
		s.commit
			.as_deref()
			.map_or_else(|| String::from("HEAD"), |c| c.chars().take(7).collect())
	})
}

/// The tooltip: `main · 1 modified, 2 staged · 1 ahead of origin/main`.
fn describe(s: &Summary) -> String {
	let mut text = if let Some(branch) = &s.branch {
		branch.clone()
	} else {
		tr!("stage.place.detached_at", name_s = aiden_i18n::Arg::display(&(name(s))))
	};
	let counts: Vec<String> = [
		(s.conflicted, "stage.place.conflicted_count"),
		(s.modified, "stage.place.modified_count"),
		(s.staged, "stage.place.staged_count"),
		(s.untracked, "stage.place.untracked_count"),
	]
	.into_iter()
	.filter(|(n, _)| *n > 0)
	.map(|(count, key)| tr!(key, count = count))
	.collect();
	if counts.is_empty() {
		text.push_str(&tr!("stage.place.clean"));
	} else {
		let _ = write!(text, " · {}", counts.join(", "));
	}
	if let Some(upstream) = &s.upstream {
		let _ = match (s.ahead, s.behind) {
			(0, 0) => write!(text, "{}", tr!("stage.place.up_to_date", upstream = upstream)),
			(a, 0) => write!(text, "{}", tr!("stage.place.ahead", a = a, upstream = upstream)),
			(0, b) => write!(text, "{}", tr!("stage.place.behind", b = b, upstream = upstream)),
			(a, b) => {
				write!(text, "{}", tr!("stage.place.diverged", a = a, b = b, upstream = upstream))
			},
		};
	}
	text
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{session::Session, settings::Settings, view::Aiden};

	/// The visible counts of `host`'s git part, as their kind and text.
	fn shown(ui: &Document, host: NodeId) -> Vec<(&'static str, String)> {
		ui.children(host)
			.iter()
			.filter(|&&n| ui.attr(n, "hidden").is_none())
			.filter_map(|&n| {
				["bad", "mod", "stg", "new", "up", "dn"]
					.into_iter()
					.find(|kind| ui.has_class(n, kind))
					.map(|kind| (kind, ui.text_content(n)))
			})
			.collect()
	}

	#[test]
	fn the_git_part_keeps_its_nodes_and_updates_their_text() {
		let mut app = Aiden::new(Session::new(Settings::default(), std::env::temp_dir(), true));
		let ui = &mut app.ui;
		let root = ui.root();
		let host = ui.create(Tag::Span);
		ui.append(root, host);
		ui.add_classes(host, "tn-git sep");
		ui.attach_component_sheets(host, "tn-git", &[PLACE]);
		let part = GitPart::mount(ui, host);
		let mut s = Summary {
			branch: Some(String::from("main")),
			upstream: Some(String::from("origin/main")),
			staged: 2,
			untracked: 1,
			ahead: 1,
			..Summary::default()
		};
		part.sync(ui, Some(&s));
		// Styled, `.sep` generates a `::before` child ahead of the parts.
		ui.update(0.0);
		let before = ui.children(host).to_vec();
		assert_eq!(shown(ui, host), [
			("stg", String::from("2")),
			("new", String::from("1")),
			("up", String::from("1")),
		]);
		s.staged = 3;
		s.untracked = 0;
		s.modified = 4;
		part.sync(ui, Some(&s));
		assert_eq!(ui.children(host), before.as_slice());
		assert_eq!(shown(ui, host), [
			("mod", String::from("4")),
			("stg", String::from("3")),
			("up", String::from("1")),
		]);
		assert_eq!(
			ui.attr(host, "title").and_then(|t| t.text()).as_deref(),
			Some("main · 4 modified, 3 staged · 1 ahead of origin/main")
		);
		part.sync(ui, None);
		assert_eq!(ui.children(host), before.as_slice());
		assert!(ui.attr(host, "title").is_none());
	}
}
