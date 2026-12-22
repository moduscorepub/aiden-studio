//! Shared presentation of git ref labels.

use aiden_git::model::{RefKind, RefLabel};
use aiden_studio_icons::Icon;

/// Ref identity needed to choose an icon.
pub(super) struct Identity {
	/// Ref kind.
	pub kind:     RefKind,
	/// Whether the branch is local.
	pub local:    bool,
	/// Whether it is checked out.
	pub head:     bool,
	/// Whether a [`RefKind::Worktree`] is an ovnfs checkout.
	pub checkout: bool,
}

/// Icon for a ref kind, accounting for the checked-out branch.
pub(super) const fn icon(identity: Identity) -> Icon {
	match identity.kind {
		RefKind::Branch if identity.local && identity.head => Icon::Check,
		RefKind::Branch if identity.local => Icon::Branch,
		RefKind::Branch => Icon::Globe,
		RefKind::Tag => Icon::Tag,
		RefKind::Worktree if identity.checkout => CHECKOUT,
		RefKind::Worktree => Icon::Layers,
		RefKind::Head => Icon::Commit,
	}
}

/// The icon of an ovnfs checkout: a copy laid over the folder.
pub(super) const CHECKOUT: Icon = Icon::Cards;

/// Context-specific spelling and classes for a ref label.
#[derive(Clone, Copy)]
pub(super) enum Style {
	/// Peek card styling and full names.
	Peek,
	/// Inspector styling and names.
	Inspector,
}

/// Computes `(base_class, kind_class, text, icon)` for a ref label.
pub(super) fn describe(
	label: &RefLabel,
	style: Style,
) -> (&'static str, &'static str, String, Icon) {
	match style {
		Style::Peek => {
			let class = match label.kind {
				RefKind::Branch if label.local => "br",
				RefKind::Branch => "rm",
				RefKind::Tag => "tg",
				RefKind::Worktree => "wt",
				RefKind::Head => "hd",
			};
			let text = match (label.kind, label.local, label.remotes.as_slice()) {
				(RefKind::Branch, false, [remote, ..]) => format!("{remote}/{}", label.name),
				(RefKind::Branch, true, remotes) if !remotes.is_empty() => {
					format!("{} · {}", label.name, remotes.join(", "))
				},
				(RefKind::Head, ..) => String::from("HEAD"),
				_ => label.name.clone(),
			};
			let icon = icon(Identity {
				kind:     label.kind,
				local:    label.local,
				head:     label.head,
				checkout: label.checkout,
			});
			("kpk-ref", class, text, icon)
		},
		Style::Inspector => {
			let class = match label.kind {
				RefKind::Branch if label.head => "head",
				RefKind::Branch if label.local => "branch",
				RefKind::Branch => "remote",
				RefKind::Tag => "tag",
				RefKind::Worktree => "worktree",
				RefKind::Head => "head",
			};
			let text = match (label.kind, label.local, label.remotes.as_slice()) {
				(RefKind::Branch, true, [_, ..]) => {
					format!("{} · {}", label.name, label.remotes.join(", "))
				},
				_ => label.name.clone(),
			};
			// The inspector marks any head branch, including a remote, with a
			// check.
			let icon = icon(Identity {
				kind:     label.kind,
				local:    label.local || label.head,
				head:     label.head,
				checkout: label.checkout,
			});
			("ki-ref", class, text, icon)
		},
	}
}
