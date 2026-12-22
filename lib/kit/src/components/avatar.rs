//! The coloring every initials mark shares ([`initials`],
//! [`avatar_background`]): people, repositories, provider marks.

use aiden_ui::{
	Document, NodeId, RetainedComponent, Sheet, Tag,
	color::{Hsl, Rgba, Srgb},
	css::{
		ColorStop, GradientInterpolation, Image, LinearDirection, LinearGradient, Property as P,
		Value,
	},
	sheet,
};

/// The [`Avatar`] component sheet (`:host`/`::part`).
pub const AVATAR_SHEET: Sheet = sheet!("kit-avatar.css", "../../styles/avatar.css");

use super::{DotState, StatusDot};

/// The element and semantic role of an avatar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarKind {
	/// A named presence mark.
	#[default]
	Presence,
	/// An account button.
	Account,
	/// A decorative workspace mark.
	Workspace,
	/// A named disc whose class is supplied by the caller.
	Disc,
}

/// Optional size class for a mark.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarSize {
	/// The surrounding stylesheet determines the size.
	#[default]
	Inherit,
	/// Extra small.
	Xs,
	/// Small.
	Sm,
	/// Medium.
	Md,
	/// Large.
	Lg,
}

/// Presence shown by a mark's ring or status dot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Presence {
	/// No presence indicator.
	#[default]
	None,
	/// Idle status.
	Idle,
	/// Live status.
	Live,
	/// Completed status.
	Done,
}

#[derive(Clone, Debug)]
enum Background {
	Css(String),
	Hue(u32),
}

/// An initials mark with caller-selected appearance and optional status.
#[derive(Clone, Debug, Default)]
pub struct Avatar {
	initials:   String,
	kind:       AvatarKind,
	background: Option<Background>,
	presence:   Presence,
	title:      Option<String>,
	label:      Option<String>,
	class:      Option<String>,
	size:       AvatarSize,
}

impl Avatar {
	/// Creates a mark displaying `initials`.
	pub fn new(initials: impl Into<String>) -> Self {
		Self::default().initials(initials)
	}

	/// Sets the displayed initials.
	#[must_use]
	pub fn initials(mut self, initials: impl Into<String>) -> Self {
		self.initials = initials.into();
		self
	}

	/// Sets the element and semantics.
	#[must_use]
	pub const fn kind(mut self, kind: AvatarKind) -> Self {
		self.kind = kind;
		self
	}

	/// Sets an explicit CSS background.
	#[must_use]
	pub fn background(mut self, background: impl Into<String>) -> Self {
		self.background = Some(Background::Css(background.into()));
		self
	}

	/// Uses the stable gradient for a person's or workspace's key.
	#[must_use]
	pub fn seed(mut self, key: &str) -> Self {
		self.background = Some(Background::Hue(avatar_hue(key)));
		self
	}

	/// Sets presence: presence marks use their live ring, other marks use a dot.
	#[must_use]
	pub const fn presence(mut self, presence: Presence) -> Self {
		self.presence = presence;
		self
	}

	/// Sets the tooltip and accessible name.
	#[must_use]
	pub fn title(mut self, title: impl Into<String>) -> Self {
		self.title = Some(title.into());
		self
	}

	/// Sets the accessible name independently of the tooltip.
	#[must_use]
	pub fn label(mut self, label: impl Into<String>) -> Self {
		self.label = Some(label.into());
		self
	}

	/// Adds whitespace-separated caller stylesheet classes.
	#[must_use]
	pub fn class(mut self, class: impl Into<String>) -> Self {
		self.class = Some(class.into());
		self
	}

	/// Sets a size class.
	#[must_use]
	pub const fn size(mut self, size: AvatarSize) -> Self {
		self.size = size;
		self
	}

	/// Mounts a mark and lets the caller attach its picture source to the root.
	pub fn mount_with_picture(
		self,
		doc: &mut Document,
		parent: NodeId,
		picture: impl FnOnce(&mut Document, NodeId),
	) -> NodeId {
		let root = doc.mount_component::<Self>(parent, self);
		picture(doc, root);
		root
	}

	/// Creates a decorative face slot in an existing avatar document.
	pub fn face(doc: &mut Document, parent: NodeId, class: &str) -> NodeId {
		let face = doc.create(Tag::Span);
		doc.add_class(face, class);
		doc.set_attr(face, "aria-hidden", "true");
		doc.append(parent, face);
		face
	}
}

/// Opaque retained state of a mounted [`Avatar`]: its initials text node
/// and the status dot, once shown. Public so [`RetainedComponent::State`]
/// is nameable; its fields stay private.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AvatarState {
	/// The initials text node.
	text: NodeId,
	/// The status dot, when one is shown.
	dot:  Option<NodeId>,
	/// The installed initials gradient, to reuse it across patches.
	hue:  Option<u32>,
}

/// The [`DotState`] an avatar of `kind`/`presence` shows, if any.
fn avatar_dot(kind: AvatarKind, presence: Presence) -> Option<DotState> {
	match (kind, presence) {
		(_, Presence::None) | (AvatarKind::Presence, Presence::Live) => None,
		(_, Presence::Idle) => Some(DotState::Idle),
		(_, Presence::Live) => Some(DotState::Live),
		(_, Presence::Done) => Some(DotState::Done),
	}
}

impl Avatar {
	/// Writes `props` into `root` (the one body mount and patch share),
	/// keeping the initials text and the status dot's identity.
	fn sync(doc: &mut Document, root: NodeId, state: &mut AvatarState, props: &Avatar) {
		doc.toggle_class(
			root,
			"live",
			props.kind == AvatarKind::Presence && props.presence == Presence::Live,
		);
		for (on, class) in [
			(props.size == AvatarSize::Xs, "s-xs"),
			(props.size == AvatarSize::Sm, "s-sm"),
			(props.size == AvatarSize::Md, "s-md"),
			(props.size == AvatarSize::Lg, "s-lg"),
		] {
			doc.toggle_class(root, class, on);
		}
		if let Some(class) = &props.class {
			for name in class.split_whitespace() {
				doc.add_class(root, name);
			}
		}
		match props.kind {
			AvatarKind::Account => {
				doc.set_attr(
					root,
					"aria-label",
					props
						.label
						.clone()
						.unwrap_or_else(|| aiden_i18n::tr!("avatar.account").into_owned()),
				);
			},
			AvatarKind::Workspace => {
				doc.set_attr(root, "aria-hidden", "true");
				doc.remove_attr(root, "role");
				doc.remove_attr(root, "aria-label");
			},
			AvatarKind::Presence => {
				doc.set_attr(root, "role", "img");
				doc.set_attr(
					root,
					"aria-label",
					props
						.label
						.clone()
						.or_else(|| props.title.clone())
						.unwrap_or_else(|| props.initials.clone()),
				);
			},
			AvatarKind::Disc => match &props.label {
				Some(label) => {
					doc.set_attr(root, "role", "img");
					doc.set_attr(root, "aria-label", label.clone());
				},
				None => {
					doc.remove_attr(root, "role");
					doc.remove_attr(root, "aria-label");
				},
			},
		}
		match &props.background {
			Some(Background::Css(css)) => {
				doc.style(root).text(P::Background, css);
				state.hue = None;
			},
			Some(Background::Hue(hue)) if state.hue != Some(*hue) => {
				let mut style = doc.style(root);
				if state.hue.is_none() {
					// Drop any size, position, etc. from a caller's previous
					// shorthand.
					style.clear(P::Background);
				}
				style.set(P::BackgroundImage, gradient(*hue));
				state.hue = Some(*hue);
			},
			_ => {},
		}
		match &props.title {
			Some(title) => doc.set_attr(root, "title", title.clone()),
			None => doc.remove_attr(root, "title"),
		}
		doc.set_text(state.text, &props.initials);
		match (avatar_dot(props.kind, props.presence), state.dot) {
			(Some(dot), Some(node)) if doc.contains(node) => {
				doc.patch_component::<StatusDot>(node, StatusDot::new(dot));
			},
			(Some(dot), _) => {
				if let Some(node) = state.dot.take() {
					doc.remove(node);
				}
				state.dot = Some(doc.mount_component::<StatusDot>(root, StatusDot::new(dot)));
			},
			(None, Some(node)) => {
				doc.remove(node);
				state.dot = None;
			},
			(None, None) => {},
		}
	}
}

impl RetainedComponent for Avatar {
	type Action = std::convert::Infallible;
	type Props<'a> = Avatar;
	type State = AvatarState;

	const SHEET: Option<(&'static str, &'static Sheet)> = Some(("avatar", &AVATAR_SHEET));

	fn mount(doc: &mut Document, parent: NodeId, props: Avatar) -> (NodeId, AvatarState) {
		let (tag, class) = match props.kind {
			AvatarKind::Presence => (Tag::Span, "pav"),
			AvatarKind::Account => (Tag::Button, "me"),
			AvatarKind::Workspace => (Tag::Span, "ws-av"),
			AvatarKind::Disc => (Tag::Span, ""),
		};
		let root = doc.create(tag);
		if !class.is_empty() {
			doc.add_class(root, class);
		}
		let text = doc.append_text(root, "");
		doc.append(parent, root);
		let mut state = AvatarState { text, dot: None, hue: None };
		Self::sync(doc, root, &mut state, &props);
		(root, state)
	}

	fn patch(doc: &mut Document, root: NodeId, state: &mut AvatarState, props: Avatar) {
		Self::sync(doc, root, state, &props);
	}
}

/// Up to two uppercase initials of a name (`Grace Hopper` → `GH`,
/// `example-rs` → `ER`, `x` → `X`, empty → `?`).
pub fn initials(name: &str) -> String {
	let words: Vec<&str> = name
		.split(|c: char| c.is_whitespace() || matches!(c, '-' | '_' | '.' | '/'))
		.filter(|w| !w.is_empty())
		.collect();
	let first = |w: &str| {
		w.chars()
			.next()
			.map(|c| c.to_uppercase().collect::<String>())
	};
	match words.as_slice() {
		[] => String::from("?"),
		[one] => one.chars().take(2).collect::<String>().to_uppercase(),
		[a, .., b] => first(a).unwrap_or_default() + &first(b).unwrap_or_default(),
	}
}

/// A stable hue (`0..360`) for `key` (FNV-1a).
pub fn avatar_hue(key: &str) -> u32 {
	aiden_hash::fnv1a_32(key.as_bytes()) % 360
}

/// The `background-image` for `key` (a person's email, a repository's name).
///
/// Two close hues, like the page's `.pav` people; the same key always gets
/// the same colors, so a repository looks alike in the dock, the topbar and
/// the welcome list.
pub fn avatar_background(key: &str) -> Value {
	gradient(avatar_hue(key))
}

fn gradient(hue: u32) -> Value {
	let stop = |h: u32, s: f32, l: f32| ColorStop {
		color:    Rgba::from_srgb(Srgb::from(Hsl([h.into(), s.into(), l.into()])), 1.0),
		position: None,
	};
	let image = Image::Linear(LinearGradient {
		direction:     LinearDirection::Angle(135.0),
		stops:         [stop(hue, 0.70, 0.62), stop((hue + 28) % 360, 0.68, 0.48)].into(),
		interpolation: GradientInterpolation::Srgb,
		repeating:     false,
	});
	Value::Images([image].into())
}

#[cfg(test)]
mod tests {
	use super::initials;

	#[test]
	fn initials_take_first_and_last_words() {
		assert_eq!(initials("Grace Brewster Hopper"), "GH");
		assert_eq!(initials("example-rs"), "ER");
		assert_eq!(initials("ada"), "AD");
		assert_eq!(initials(""), "?");
	}
}
