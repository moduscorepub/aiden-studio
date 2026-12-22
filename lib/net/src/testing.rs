//! Static implementations of the seams, for tests and a dev mesh.
//!
//! That runs without a membership store: [`StaticBook`] (fixed ways per node),
//! [`AllowAll`] and [`AllowSet`] (admission by a fixed set of nodes); nodes
//! on loopback that know each other ([`mesh`], feature `server`); a
//! routing-only relay on loopback ([`relay`]); and faults on the wire for
//! tests ([`shim`]).
//!
//! Behind the `testing` feature; a consumer enables it in its
//! `dev-dependencies`.
//!
//! # Example
//! ```ignore
//! let book = StaticBook::new([(a, vec![lan.clone(), tailnet.clone()])]);
//! book.reached(&a, &tailnet);
//! assert_eq!(book.ways(&a), [tailnet, lan]);
//! let allow = AllowSet::new([a]);
//! assert_eq!(allow.admit(&peer_b, b"omp-state/1"), Admit::Refuse);
//! ```

pub mod relay;
pub mod shim;

use std::collections::{HashMap, HashSet};
#[cfg(feature = "server")]
use std::{
	net::{Ipv4Addr, SocketAddr},
	sync::Arc,
};

use parking_lot::RwLock;

use crate::{Admission, Admit, NodeId, PeerBook, PeerInfo, Way};
#[cfg(feature = "server")]
use crate::{Net, NetConfig, NodeKey, infra::Infra};

/// `n` nodes on loopback that know each other.
///
/// Each binds
/// `127.0.0.1:0` without a relay ([`Infra::none`]), declares `alpns`
/// (nothing is claimed: a test listens where it serves), admits every node
/// ([`AllowAll`]), and finds every other node in its [`StaticBook`] at its
/// direct way (`udp:127.0.0.1:<port>`). Tests that need other seams or
/// settings bind their nodes with [`NetConfig`] themselves.
///
/// # Panics
/// When a key cannot be made or a node cannot bind.
#[cfg(feature = "server")]
pub fn mesh(n: usize, alpns: &[&'static [u8]]) -> Vec<Net> {
	let books: Vec<Arc<StaticBook>> = (0..n).map(|_| Arc::default()).collect();
	let mut nets = Vec::with_capacity(n);
	for book in &books {
		let key = NodeKey::generate_ephemeral().expect("an ephemeral node key");
		let mut cfg =
			NetConfig::new(key, alpns.to_vec(), Arc::<StaticBook>::clone(book), Arc::new(AllowAll));
		cfg.infra = Infra::none();
		cfg.direct = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
		nets.push(Net::bind(cfg).expect("a node binds on loopback"));
	}
	let ways: Vec<(NodeId, Way)> = nets
		.iter()
		.map(|net| (net.id(), Way::from(net.local_addr().expect("a bound address"))))
		.collect();
	for (book, net) in books.iter().zip(&nets) {
		for (node, way) in &ways {
			if *node != net.id() {
				book.insert(*node, vec![way.clone()]);
			}
		}
	}
	nets
}

/// A [`PeerBook`] with a fixed list of ways per node. A way that reaches a
/// node moves to the front of its list, as a real book's memo would (a
/// way it did not list is added at the front).
#[derive(Debug, Default)]
pub struct StaticBook {
	/// Each node's ways, most preferred first.
	ways: RwLock<HashMap<NodeId, Vec<Way>>>,
}

impl StaticBook {
	/// A book of `entries`: each node with its ways, most preferred first.
	pub fn new(entries: impl IntoIterator<Item = (NodeId, Vec<Way>)>) -> Self {
		Self { ways: RwLock::new(entries.into_iter().collect()) }
	}

	/// Sets `node`'s ways, replacing those it had: for nodes bound after
	/// the book was made (their ports known only then).
	pub fn insert(&self, node: NodeId, ways: Vec<Way>) {
		self.ways.write().insert(node, ways);
	}
}

impl PeerBook for StaticBook {
	fn ways(&self, node: &NodeId) -> Vec<Way> {
		self.ways.read().get(node).cloned().unwrap_or_default()
	}

	fn reached(&self, node: &NodeId, way: &Way) {
		let mut book = self.ways.write();
		let ways = book.entry(*node).or_default();
		match ways.iter().position(|known| known == way) {
			Some(at) => ways[..=at].rotate_right(1),
			None => ways.insert(0, way.clone()),
		}
	}
}

/// An [`Admission`] that accepts every proven node on every protocol.
#[derive(Clone, Copy, Debug, Default)]
pub struct AllowAll;

impl Admission for AllowAll {
	fn admit(&self, _peer: &PeerInfo, _alpn: &[u8]) -> Admit {
		Admit::Accept
	}
}

/// An [`Admission`] that accepts the nodes in its set, on every protocol,
/// and refuses every other node; a peer whose alias is in the set is that
/// node, upgraded ([`PeerInfo::alias`]).
#[derive(Debug, Default)]
pub struct AllowSet {
	/// The nodes accepted.
	nodes: RwLock<HashSet<NodeId>>,
}

impl AllowSet {
	/// A set accepting `nodes`.
	pub fn new(nodes: impl IntoIterator<Item = NodeId>) -> Self {
		Self { nodes: RwLock::new(nodes.into_iter().collect()) }
	}

	/// Accepts `node` from now on; `false` when it already was.
	pub fn insert(&self, node: NodeId) -> bool {
		self.nodes.write().insert(node)
	}

	/// Refuses `node` from now on (connections it has stay up); `false`
	/// when it was not accepted.
	pub fn remove(&self, node: &NodeId) -> bool {
		self.nodes.write().remove(node)
	}
}

impl Admission for AllowSet {
	fn admit(&self, peer: &PeerInfo, _alpn: &[u8]) -> Admit {
		let nodes = self.nodes.read();
		if nodes.contains(&peer.node) || peer.alias.is_some_and(|alias| nodes.contains(&alias)) {
			Admit::Accept
		} else {
			Admit::Refuse
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::PathKind;

	fn way(text: &str) -> Way {
		text.parse().expect("way")
	}

	fn peer(node: NodeId) -> PeerInfo {
		PeerInfo {
			node,
			alias: None,
			way: way("udp:10.0.0.1:1"),
			path: PathKind::Direct,
			addr: None,
			network: None,
		}
	}

	#[test]
	fn the_way_that_reached_a_node_moves_first_and_the_rest_keep_their_order() {
		let (a, b) = (NodeId::Hybrid([1; 32]), NodeId::Hybrid([2; 32]));
		let [w1, w2, w3, w4] = ["udp:a:1", "udp:b:1", "udp:c:1", "udp:d:1"].map(way);
		let book = StaticBook::new([(a, vec![w1.clone(), w2.clone(), w3.clone()])]);
		book.reached(&a, &w3);
		assert_eq!(book.ways(&a), [w3.clone(), w1.clone(), w2.clone()]);
		book.reached(&a, &w3);
		assert_eq!(book.ways(&a), [w3.clone(), w1.clone(), w2.clone()], "already first");
		book.reached(&a, &w4);
		assert_eq!(book.ways(&a), [w4.clone(), w3, w1, w2], "an unlisted way joins first");
		assert!(book.ways(&b).is_empty(), "an unknown node has no ways");
		book.reached(&b, &w4);
		assert_eq!(book.ways(&b), [w4]);
		book.insert(b, vec![]);
		assert!(book.ways(&b).is_empty(), "insert replaces");
	}

	#[test]
	fn an_allow_set_refuses_nodes_outside_it_on_every_protocol() {
		let (a, b) = (NodeId::Hybrid([1; 32]), NodeId::Hybrid([2; 32]));
		let allow = AllowSet::new([a]);
		let alpns: [&[u8]; 3] = [b"omp-state/1", b"omp-mesh/1", b""];
		for alpn in alpns {
			assert_eq!(allow.admit(&peer(a), alpn), Admit::Accept);
			assert_eq!(allow.admit(&peer(b), alpn), Admit::Refuse);
		}
		assert!(allow.insert(b));
		assert!(!allow.insert(b), "already accepted");
		assert_eq!(allow.admit(&peer(b), b"x"), Admit::Accept);
		assert!(allow.remove(&a));
		assert!(!allow.remove(&a), "no longer accepted");
		assert_eq!(allow.admit(&peer(a), b"x"), Admit::Refuse);
		assert_eq!(AllowAll.admit(&peer(a), b"x"), Admit::Accept);
	}
}
