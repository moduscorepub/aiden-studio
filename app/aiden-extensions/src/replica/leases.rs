use std::{
	cell::RefCell,
	collections::{HashMap, HashSet},
	rc::Rc,
};

use aiden_ui::{Document, ImageKey, NodeId, Tag};

use super::Tree;

/// Most images one instance holds grants to.
const MAX_IMAGES: usize = 64;

/// The images granted to one instance by token, shared with its canvases,
/// which look a token up every time they paint: a revoked grant draws nothing
/// from then on.
pub(super) type ImageGrants = Rc<RefCell<HashMap<String, ImageKey>>>;

/// The host explicitly grants newly built native subtrees, and images it
/// registered in the document, to one pane instance. Tokens name grants
/// inside that instance only; they are not document IDs, and a script never
/// sees the handle behind one.
#[derive(Default)]
pub struct NativeLeases {
	nodes:  HashMap<String, NodeId>,
	images: HashMap<String, ImageKey>,
}
impl NativeLeases {
	/// Approve image `key` (which the host keeps owning) for the instance's
	/// canvases under `token`.
	pub fn grant_image(&mut self, token: String, key: ImageKey) -> Result<(), String> {
		image_grant(&mut self.images, token, key)
	}

	/// Add a grant. The caller retains the node on rejection or until mount
	/// takes ownership.
	pub fn grant(&mut self, token: String, node: NodeId) -> Result<(), String> {
		if token.is_empty() || token.len() > 128 || self.nodes.len() >= 256 {
			return Err("invalid native lease".into());
		}
		if self.nodes.contains_key(&token) || self.nodes.values().any(|&n| n == node) {
			return Err("duplicate native lease".into());
		}
		self.nodes.insert(token, node);
		Ok(())
	}

	pub(super) fn validate(&self, doc: &Document, parent: NodeId) -> Result<(), String> {
		let nodes: HashSet<_> = self.nodes.values().copied().collect();
		if doc.inclusive_ancestors(parent).any(|p| nodes.contains(&p)) {
			return Err("cannot lease mount ancestor".into());
		}
		for &node in &nodes {
			if !doc.contains(node)
				|| doc
					.inclusive_ancestors(node)
					.skip(1)
					.any(|a| nodes.contains(&a))
			{
				return Err("missing or overlapping native lease".into());
			}
		}
		Ok(())
	}
}
/// Add an image grant under its bounds.
fn image_grant(
	images: &mut HashMap<String, ImageKey>,
	token: String,
	key: ImageKey,
) -> Result<(), String> {
	if token.is_empty()
		|| token.len() > 128
		|| token.chars().any(char::is_control)
		|| images.len() >= MAX_IMAGES
	{
		return Err("invalid image grant".into());
	}
	if images.contains_key(&token) {
		return Err("duplicate image grant".into());
	}
	images.insert(token, key);
	Ok(())
}

#[derive(Default)]
pub(super) struct Grants {
	/// A local instance keeps its grants across VM restarts. Replay trees
	/// render directly into their host and need no separate script scope.
	host:              Option<NodeId>,
	home:              Option<NodeId>,
	nodes:             HashMap<String, NodeId>,
	pub(super) images: ImageGrants,
}

#[cfg(native)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Surface {
	Script,
	Fault,
}
impl Tree {
	/// Mount with a host's grants, taking ownership of its validated, disjoint
	/// native subtrees. Capabilities are the script's; a replay tree has none.
	pub fn mount_with(
		doc: &mut Document,
		parent: NodeId,
		host: super::cap::Host,
	) -> Result<Self, String> {
		let super::cap::Host { leases, icons, feel, .. } = host;
		leases.validate(doc, parent)?;
		let mut tree = Self::mount(doc, parent);
		tree.kit = super::primitives::Shared::new(icons, feel);
		*tree.grants.images.borrow_mut() = leases.images;
		if !leases.nodes.is_empty() {
			let home = tree.home(doc);
			for &node in leases.nodes.values() {
				doc.append(home, node);
			}
			tree.grants.nodes = leases.nodes;
		}
		Ok(tree)
	}

	pub(super) fn grant_host(&self) -> NodeId {
		self.grants.host.unwrap_or(self.root)
	}

	fn home(&mut self, doc: &mut Document) -> NodeId {
		let host = self.grant_host();
		*self.grants.home.get_or_insert_with(|| {
			let home = doc.create(Tag::Div);
			doc.set_attr(home, "hidden", true);
			doc.append(host, home);
			home
		})
	}

	/// The node is exclusively owned by this instance after success.
	pub fn grant(&mut self, doc: &mut Document, token: String, node: NodeId) -> Result<(), String> {
		let host = self.grant_host();
		if !doc.contains(node)
			|| token.is_empty()
			|| token.len() > 128
			|| self.grants.nodes.len() >= 256
			|| self.grants.nodes.contains_key(&token)
			|| doc.inclusive_ancestors(host).any(|a| a == node)
			|| doc.inclusive_ancestors(node).any(|a| a == host)
		{
			return Err("invalid or duplicate native grant".into());
		}
		let home = self.home(doc);
		doc.append(home, node);
		self.grants.nodes.insert(token, node);
		Ok(())
	}

	/// Approve image `key`, which the host keeps owning, for this instance's
	/// canvases under `token`.
	pub fn grant_image(
		&mut self,
		doc: &mut Document,
		token: String,
		key: ImageKey,
	) -> Result<(), String> {
		image_grant(&mut self.grants.images.borrow_mut(), token, key)?;
		self.repaint_canvases(doc);
		Ok(())
	}

	/// Withdraw an image grant: every canvas of the instance drawing it
	/// repaints without it. The image itself stays the host's.
	pub fn revoke_image(&mut self, doc: &mut Document, token: &str) {
		if self.grants.images.borrow_mut().remove(token).is_some() {
			self.repaint_canvases(doc);
		}
	}

	/// Revoke the grant wherever the instance displayed it and release the
	/// native resources.
	pub fn revoke(&mut self, doc: &mut Document, token: &str) {
		if let Some(n) = self.grants.nodes.remove(token)
			&& doc.contains(n)
		{
			doc.remove(n);
		}
	}

	pub(super) fn lease(
		&mut self,
		doc: &mut Document,
		key: &str,
		token: &str,
	) -> Result<(), String> {
		let host = self.node(key).ok_or("unknown native embed slot")?;
		let node = *self
			.grants
			.nodes
			.get(token)
			.ok_or("native view not granted to instance")?;
		if doc.parent(node) == Some(host) {
			return Ok(());
		}
		if doc.parent(node) != self.grants.home {
			return Err("native view already mounted in another slot".into());
		}
		if doc
			.children(host)
			.iter()
			.any(|child| !self.grants.nodes.values().any(|node| child == node))
		{
			return Err("native embed requires an empty slot".into());
		}
		if let Some(old) = doc.children(host).first().copied() {
			doc.append(self.grants.home.unwrap(), old);
		}
		doc.append(host, node);
		Ok(())
	}

	/// Retiring the script returns every native leaf to the home. Only the
	/// host owns the image keys, so disabling drops the grants, not the images.
	#[cfg(native)]
	pub(super) fn disable(&mut self, doc: &mut Document) {
		self.surface(doc, None);
		self.grants.images.borrow_mut().clear();
		self.grants.nodes.clear();
		if let Some(home) = self.grants.home.take() {
			doc.remove(home);
		}
	}

	/// Keep attached provider subtrees live while replacing/removing authored
	/// slots.
	pub(super) fn remove_authored(&self, doc: &mut Document, node: NodeId) {
		self.rehome_leases(doc, node);
		doc.remove(node);
	}

	/// Move granted leaves inside `node` back to their hidden home.
	pub(super) fn rehome_leases(&self, doc: &mut Document, node: NodeId) {
		if let Some(home) = self.grants.home {
			for &lease in self.grants.nodes.values() {
				if doc.contains(lease) && doc.inclusive_ancestors(lease).any(|a| a == node) {
					doc.append(home, lease);
				}
			}
		}
	}

	/// A retiring list also owns rows outside the mounted subtree. Recover
	/// their native leaves before releasing the rows.
	pub(super) fn release_list(&self, doc: &mut Document, list: &mut super::rows::Live) {
		if !self.grants.nodes.is_empty() {
			for &row in list.nodes.values() {
				self.rehome_leases(doc, row);
			}
		}
		list.release(doc);
	}

	/// Keep the grant home beside the current VM or fault card, never inside
	/// either. The boxless scope owns the script's nodes, popups and timers.
	#[cfg(native)]
	pub(super) fn surface(&mut self, doc: &mut Document, surface: Option<Surface>) {
		let host = *self.grants.host.get_or_insert(self.root);
		if self.root != host {
			if let Some(home) = self.grants.home {
				for &lease in self.grants.nodes.values() {
					if doc.parent(lease) != Some(home) {
						doc.append(home, lease);
					}
				}
			}
			self.release_rows(doc);
			self.nodes.clear();
			self.kit.reset();
			self.budget = Default::default();
		}
		doc.reconcile_children(
			host,
			surface.map(|key| (host, key, ())),
			|doc, parent, key, ()| {
				let root = doc.create(Tag::Div);
				doc.set_style(root, "display:contents");
				doc.append(parent, root);
				if *key == Surface::Script {
					doc.receive_action::<aiden_kit::popup::PopupAction>(
						root,
						super::modal::on_popup_action,
					);
				}
				self.root = root;
				self.moves = Rc::new(super::events::Moves::new(root));
				root
			},
			|_, _, _, ()| {},
		);
		if surface.is_none() {
			self.root = host;
		}
	}
}

#[cfg(test)]
mod tests {
	use std::{cell::Cell, rc::Rc};

	use super::*;
	use crate::replica::UiOp;
	#[test]
	fn native_grant_survives_slot_moves_but_not_instance_removal() {
		let mut doc = Document::new();
		let body = doc.body();
		let field = doc.create(Tag::Input);
		doc.set_input_value(field, "leased");
		doc.append(body, field);
		let dropped = Rc::new(Cell::new(0));
		let watch = dropped.clone();
		doc.on_unmount(field, move || watch.set(watch.get() + 1));
		let mut grants = NativeLeases::default();
		grants.grant("opaque".into(), field).unwrap();
		let host = crate::replica::cap::Host { leases: grants, ..Default::default() };
		let mut tree = Tree::mount_with(&mut doc, body, host).unwrap();
		let mut other = Tree::mount(&mut doc, body);
		let build = UiOp::El("slot".into(), String::new(), "section".into());
		let embed = UiOp::Embed("slot".into(), "native".into(), "opaque".into());
		other.patch(&mut doc, std::slice::from_ref(&build)).unwrap();
		assert!(other.patch(&mut doc, std::slice::from_ref(&embed)).is_err());
		tree
			.patch(&mut doc, &[build.clone(), embed.clone()])
			.unwrap();
		assert_eq!(doc.parent(field), tree.node("slot"));
		tree
			.patch(&mut doc, &[UiOp::Remove("slot".into()), build, embed])
			.unwrap();
		assert_eq!(doc.input_value(field), "leased");
		assert_eq!(dropped.get(), 0);
		tree.unmount(&mut doc);
		assert_eq!(dropped.get(), 1);
		assert!(!doc.contains(field));
	}

	#[test]
	fn image_grants_reach_only_their_instance_until_revoked() {
		use crate::replica::draw::{Draw, DrawList};
		let mut doc = Document::new();
		let body = doc.body();
		let owner = doc.create(Tag::Div);
		doc.append(body, owner);
		let key = doc.add_image_for(owner, aiden_ui::gfx::ImageData {
			width:  1,
			height: 1,
			format: aiden_ui::gfx::ImageFormat::Rgba8Premul,
			bytes:  vec![0, 0, 0, 255],
		});
		let mut leases = NativeLeases::default();
		leases.grant_image("logo".into(), key).unwrap();
		assert!(leases.grant_image("logo".into(), key).is_err(), "one handle per token");
		let host = crate::replica::cap::Host { leases, ..Default::default() };
		let mut tree = Tree::mount_with(&mut doc, owner, host).unwrap();
		let mut other = Tree::mount(&mut doc, owner);
		let canvas = |side: i32| {
			UiOp::Canvas("c".into(), DrawList {
				items: vec![Draw::Image {
					rect:   [0, 0, side, side],
					radius: 0,
					image:  "logo".into(),
					hit:    String::new(),
				}],
			})
		};
		let el = UiOp::El("c".into(), String::new(), "div".into());
		tree.patch(&mut doc, &[el.clone(), canvas(100)]).unwrap();
		assert!(
			other.patch(&mut doc, &[el, canvas(100)]).is_err(),
			"another instance holds no such grant"
		);
		other.grant_image(&mut doc, "logo".into(), key).unwrap();
		tree.revoke_image(&mut doc, "logo");
		assert!(
			tree.patch(&mut doc, &[canvas(100)]).is_err(),
			"even an unchanged list needs a live grant"
		);
		assert!(tree.patch(&mut doc, &[canvas(200)]).is_err(), "a revoked token no longer draws");
		other.patch(&mut doc, &[canvas(100)]).unwrap();
		other.unmount(&mut doc);
		tree.grant_image(&mut doc, "logo".into(), key).unwrap();
		tree.patch(&mut doc, &[canvas(200)]).unwrap();
		assert!(tree.grant_image(&mut doc, "a\nb".into(), key).is_err());
		tree.unmount(&mut doc);
		assert!(doc.release_image_for(owner, key), "only the shared host owns the image");
	}
}
