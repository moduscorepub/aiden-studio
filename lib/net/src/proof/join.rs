//! Joining: a device that is not (yet) a member proves its person on one
//! stream of a connection, with an SSH key the target authorizes or, over
//! the Tailscale interface, its Tailscale login.
//!
//! The exchange, each message a [`frame`] of postcard:
//!
//! 1. The joiner says [`Hello`]: the protocol version, the user it asks to join
//!    as, whether it offers its Tailscale identity, its public keys and the
//!    application's extension bytes (a ticket, say).
//! 2. The target answers [`Accepted`](ServerMsg::Accepted) at once for a
//!    Tailscale identity it takes ([`tailnet_identity`]), else a
//!    [`Challenge`](ServerMsg::Challenge) for the first offered key it
//!    authorizes, else [`Denied`](ServerMsg::Denied).
//! 3. The joiner signs the [`transcript`] (the connection's TLS exporter, the
//!    challenge's nonce, the user, the key) and sends the
//!    [`Proof`](ClientMsg::Proof); the target verifies it and answers
//!    `Accepted` or `Denied`.
//!
//! The signature is bound to the connection by its exporter: replayed on
//! another connection it does not verify ([`Reject::BadSignature`]). A
//! refusal sounds the same to the joiner whatever its cause (`denied`);
//! the target's [`Denial`] says why, for its log. Neither side bounds the
//! exchange in time: the embedding daemon runs it under its pre-auth
//! deadline ([`crate::gate`]).
//!
//! # Example
//! ```ignore
//! // The joiner, on a stream it opened:
//! let accepted = join::client(&conn, &mut send, &mut recv, &DOMAIN, &creds, Request {
//! 	user:      Some("can".into()),
//! 	tailscale: true,
//! 	ext:       ticket,
//! })
//! .await?;
//! // The target, on the stream it accepted:
//! let admitted = join::server(&conn, &mut send, &mut recv, &server).await?;
//! ```

use std::{
	io,
	net::{IpAddr, SocketAddr},
	sync::Arc,
};

use serde::{Deserialize, Serialize};
use aiden_i18n::tr;
use aiden_sshkey::{AuthorizedKey, PublicKey};
use tokio::io::{AsyncRead, AsyncWrite};

use super::{
	ProofDomain,
	ssh::{self, Credential, Reject, transcript},
};
use crate::{
	Conn, Interfaces, Network, frame,
	policy::Method,
	tailscale::{self, Whois},
	tls,
};

/// The version of the exchange this build speaks.
pub const VERSION: u32 = 1;
/// The largest message either side reads: a hello with
/// [`MAX_KEYS`] RSA keys and a ticket fits many times over.
pub const MAX_MESSAGE: usize = 64 << 10;
/// The most keys a hello may offer; the rest are not looked at.
pub const MAX_KEYS: usize = 16;

/// The joiner's first message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hello {
	/// The version of the exchange the joiner speaks ([`VERSION`]).
	pub version:   u32,
	/// The user to join as (`None`: the target's choice).
	pub user:      Option<String>,
	/// Whether the joiner offers its Tailscale identity.
	pub tailscale: bool,
	/// Its public keys, in OpenSSH format, most preferred first.
	pub keys:      Vec<String>,
	/// The embedding application's bytes (a join ticket, say).
	pub ext:       Vec<u8>,
}

/// What the joiner sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClientMsg {
	/// The first message.
	Hello(Hello),
	/// The proof for a [`ServerMsg::Challenge`]: an SSHSIG in PEM over the
	/// [`transcript`].
	Proof {
		/// The signature.
		signature: String,
	},
}

/// What the target sends.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerMsg {
	/// Prove key number `key` of the hello's (from 0) holds: sign the
	/// transcript with `nonce`.
	Challenge {
		/// The key's index in [`Hello::keys`].
		key:   u32,
		/// The target's fresh nonce.
		nonce: [u8; 32],
	},
	/// Joined.
	Accepted {
		/// Who the target took the joiner for: a key's principal
		/// ([`ssh::principal`]) or a Tailscale login or tag.
		principal: String,
		/// How it was proven.
		method:    Method,
		/// The embedding application's bytes (membership, a grant).
		ext:       Vec<u8>,
	},
	/// Not joined; `reason` is the same for every cause (`denied`) unless
	/// the joiner spoke another version.
	Denied {
		/// What the joiner may hear.
		reason: String,
	},
}

/// What a joiner asks for ([`client`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
	/// The user to join as (`None`: the target's choice).
	pub user:      Option<String>,
	/// Whether to offer the Tailscale identity (taken only over the
	/// target's Tailscale interface).
	pub tailscale: bool,
	/// The embedding application's bytes (a join ticket, say).
	pub ext:       Vec<u8>,
}

/// A successful join, as the joiner hears it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accepted {
	/// Who the target took the joiner for.
	pub principal: String,
	/// How it was proven.
	pub method:    Method,
	/// The target's extension bytes.
	pub ext:       Vec<u8>,
}

/// Why a join failed, as the joiner sees it.
#[derive(Debug, thiserror::Error)]
pub enum JoinError {
	/// The stream failed or ended.
	#[error("{}", tr!("join.stream"))]
	Stream(#[source] io::Error),
	/// The target sent something that is no message of this exchange.
	#[error("{}", tr!("join.malformed"))]
	Malformed(#[source] postcard::Error),
	/// The target answered out of turn (a challenge after a proof, a key
	/// the hello did not offer).
	#[error("{}", tr!("join.unexpected"))]
	Unexpected,
	/// The target refused.
	#[error("{}", tr!("join.denied", reason = .reason))]
	Denied {
		/// What it said.
		reason: String,
	},
	/// The connection has no TLS exporter to sign over.
	#[error("{}", tr!("join.exporter"))]
	Exporter(#[source] io::Error),
	/// The key the target chose could not sign (an agent refused).
	#[error("{}", tr!("join.sign"))]
	Sign(#[source] io::Error),
}

/// What a target decides with: the embedding daemon's members, tickets and
/// grants.
pub trait JoinPolicy: Send + Sync {
	/// The `authorized_keys` entries whose keys may join as `user` (`None`:
	/// the target's choice), with the options that say what a security key's
	/// signature must attest.
	fn authorized_keys(&self, user: Option<&str>) -> Vec<AuthorizedKey>;
	/// Whether Tailscale identities may join at all.
	fn tailscale(&self) -> bool;
	/// Whether `principal`, proven by `method`, joins as `user`, with what
	/// `ext` asked: `Ok` with the answer's extension bytes, `Err` with why
	/// not (for the target's log; the joiner hears `denied`).
	///
	/// # Errors
	/// The reason the principal may not join.
	fn admit(
		&self,
		method: Method,
		principal: &str,
		user: Option<&str>,
		ext: &[u8],
	) -> Result<Vec<u8>, String>;
}

/// Who a tailnet peer is: [`tailscale::whois`], or a test's stand-in.
pub type WhoisFn = dyn Fn(SocketAddr) -> Result<Whois, tailscale::Error> + Send + Sync;

/// What a target serves joins with.
#[derive(Clone)]
pub struct JoinServer {
	/// The proof domain signatures are made in.
	pub domain:     ProofDomain,
	/// The decisions.
	pub policy:     Arc<dyn JoinPolicy>,
	/// Who a tailnet peer is (blocking, up to [`tailscale::TIMEOUT`]; run
	/// off the async threads).
	pub whois:      Arc<WhoisFn>,
	/// This host's interfaces, which say whether a connection arrived over
	/// Tailscale.
	pub interfaces: Interfaces,
}

impl JoinServer {
	/// Serving with `policy` in `domain`, asking tailscaled who peers are,
	/// with the interfaces listed now.
	pub fn new(domain: ProofDomain, policy: impl JoinPolicy + 'static) -> Self {
		let policy = Arc::new(policy);
		Self { domain, policy, whois: Arc::new(tailscale::whois), interfaces: Interfaces::current() }
	}
}

/// A successful join, as the target records it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Admitted {
	/// Who joined.
	pub principal: String,
	/// How it was proven.
	pub method:    Method,
	/// The user it joined as, as the hello asked.
	pub user:      Option<String>,
	/// The hello's extension bytes.
	pub asked:     Vec<u8>,
	/// The answer's extension bytes ([`JoinPolicy::admit`]'s).
	pub ext:       Vec<u8>,
}

/// Why a target refused a join, for its log (the joiner heard `denied`).
#[derive(Debug, thiserror::Error)]
pub enum Denial {
	/// The stream failed or ended.
	#[error("the join stream failed")]
	Stream(#[source] io::Error),
	/// The joiner sent something that is no message of this exchange.
	#[error("the joiner sent a malformed message")]
	Malformed(#[source] postcard::Error),
	/// The joiner sent a message out of turn.
	#[error("the joiner sent a message out of turn")]
	Unexpected,
	/// The joiner speaks another version of the exchange.
	#[error("the joiner speaks join version {0}, this target {VERSION}")]
	Version(u32),
	/// No offered key is authorized (and no Tailscale identity was taken).
	#[error("no offered key may join")]
	NoKey,
	/// The proof did not verify.
	#[error("the proof was rejected: {0}")]
	Proof(Reject),
	/// The policy refused the proven principal.
	#[error("{principal} may not join: {reason}")]
	Refused {
		/// Who was proven.
		principal: String,
		/// The policy's reason.
		reason:    String,
	},
	/// No nonce could be drawn.
	#[error("no randomness for a nonce")]
	Nonce(#[source] getrandom::Error),
	/// The connection has no TLS exporter.
	#[error("no TLS exporter on the connection")]
	Exporter(#[source] io::Error),
}

/// Why a Tailscale identity was not taken ([`tailnet_identity`]); the join
/// goes on with keys.
#[derive(Debug, thiserror::Error)]
pub enum NotTailnet {
	/// The policy takes no Tailscale identities.
	#[error("the policy takes no Tailscale identities")]
	Off,
	/// The connection is not a direct one with known addresses (it came
	/// through the relay).
	#[error("not a direct connection")]
	NotDirect,
	/// The connection did not arrive on this host's Tailscale interface.
	#[error("not over this host's Tailscale interface")]
	NotCarried,
	/// The peer's address is not a tailnet one.
	#[error("{0} is no tailnet address")]
	NotTailnetPeer(IpAddr),
	/// tailscaled could not say who the peer is.
	#[error("tailscale whois")]
	Whois(#[source] tailscale::Error),
	/// The lookup could not run on the blocking pool, or panicked.
	#[error("the whois lookup did not finish")]
	Lookup(#[source] std::io::Error),
}

/// Joins over `conn` on the stream (`send`, `recv`) it opened, offering
/// `creds` (most preferred first) and `request`.
///
/// # Errors
/// [`JoinError::Denied`] when the target refused; the others when the
/// exchange broke.
pub async fn client(
	conn: &Conn,
	send: &mut (impl AsyncWrite + Unpin),
	recv: &mut (impl AsyncRead + Unpin),
	domain: &ProofDomain,
	creds: &[Credential],
	request: Request,
) -> Result<Accepted, JoinError> {
	let Request { user, tailscale, ext } = request;
	let keys = creds
		.iter()
		.take(MAX_KEYS)
		.map(Credential::openssh)
		.collect();
	let hello = Hello { version: VERSION, user: user.clone(), tailscale, keys, ext };
	write(send, &ClientMsg::Hello(hello))
		.await
		.map_err(JoinError::Stream)?;
	let (key, nonce) = match read_server(recv).await? {
		ServerMsg::Challenge { key, nonce } => (key, nonce),
		answer => return answered(answer),
	};
	let cred = usize::try_from(key)
		.ok()
		.and_then(|key| creds.get(key))
		.ok_or(JoinError::Unexpected)?;
	let exporter = tls::exporter(conn, domain).map_err(JoinError::Exporter)?;
	let message =
		transcript(domain, &exporter, &nonce, user.as_deref().unwrap_or(""), &cred.openssh());
	let signature = cred.sign(domain, &message).map_err(JoinError::Sign)?;
	write(send, &ClientMsg::Proof { signature })
		.await
		.map_err(JoinError::Stream)?;
	match read_server(recv).await? {
		ServerMsg::Challenge { .. } => Err(JoinError::Unexpected),
		answer => answered(answer),
	}
}

/// The joiner's outcome from the target's last answer (not a challenge).
fn answered(answer: ServerMsg) -> Result<Accepted, JoinError> {
	match answer {
		ServerMsg::Accepted { principal, method, ext } => Ok(Accepted { principal, method, ext }),
		ServerMsg::Denied { reason } => Err(JoinError::Denied { reason }),
		ServerMsg::Challenge { .. } => Err(JoinError::Unexpected),
	}
}

/// Serves a join over `conn` on the stream (`send`, `recv`) the joiner
/// opened: a Tailscale identity when `server` takes it, else a proof by an
/// authorized key. The joiner hears `Accepted` or `denied`.
///
/// # Errors
/// The [`Denial`]: why the joiner was refused (it heard `denied`), or why
/// the exchange broke.
pub async fn server(
	conn: &Conn,
	send: &mut (impl AsyncWrite + Unpin),
	recv: &mut (impl AsyncRead + Unpin),
	server: &JoinServer,
) -> Result<Admitted, Denial> {
	let outcome = admit(conn, send, recv, server).await;
	let answer = match &outcome {
		Ok(admitted) => ServerMsg::Accepted {
			principal: admitted.principal.clone(),
			method:    admitted.method,
			ext:       admitted.ext.clone(),
		},
		Err(Denial::Stream(_)) => return outcome,
		Err(Denial::Version(_)) => ServerMsg::Denied { reason: format!("join version {VERSION}") },
		Err(_) => ServerMsg::Denied { reason: String::from("denied") },
	};
	write(send, &answer).await.map_err(Denial::Stream)?;
	outcome
}

/// [`server`]'s decision, before its answer is sent.
async fn admit(
	conn: &Conn,
	send: &mut (impl AsyncWrite + Unpin),
	recv: &mut (impl AsyncRead + Unpin),
	server: &JoinServer,
) -> Result<Admitted, Denial> {
	let ClientMsg::Hello(hello) = read_client(recv).await? else {
		return Err(Denial::Unexpected);
	};
	if hello.version != VERSION {
		return Err(Denial::Version(hello.version));
	}
	let Hello { user, tailscale, keys, ext: asked, .. } = hello;
	let policy = &*server.policy;
	if tailscale {
		match tailnet_of(conn, server).await {
			Ok(principal) => {
				let ext = policy
					.admit(Method::Tailscale, &principal, user.as_deref(), &asked)
					.map_err(|reason| Denial::Refused { principal: principal.clone(), reason })?;
				return Ok(Admitted { principal, method: Method::Tailscale, user, asked, ext });
			},
			Err(why) => tracing::debug!(why = %why, "no Tailscale identity taken; keys next"),
		}
	}
	let authorized = policy.authorized_keys(user.as_deref());
	let offered = keys
		.iter()
		.take(MAX_KEYS)
		.enumerate()
		.filter_map(|(at, key)| Some((at, PublicKey::from_openssh(key).ok()?)))
		.find(|(_, key)| authorized.iter().any(|ok| ok.key.blob() == key.blob()));
	let Some((at, key)) = offered else {
		return Err(Denial::NoKey);
	};
	let mut nonce = [0; 32];
	getrandom::fill(&mut nonce).map_err(Denial::Nonce)?;
	let index = u32::try_from(at).map_err(|_| Denial::Unexpected)?;
	write(send, &ServerMsg::Challenge { key: index, nonce })
		.await
		.map_err(Denial::Stream)?;
	let ClientMsg::Proof { signature } = read_client(recv).await? else {
		return Err(Denial::Unexpected);
	};
	let exporter = tls::exporter(conn, &server.domain).map_err(Denial::Exporter)?;
	let message =
		transcript(&server.domain, &exporter, &nonce, user.as_deref().unwrap_or(""), &keys[at]);
	ssh::verify(&server.domain, &key, &authorized, &signature, &message).map_err(Denial::Proof)?;
	let principal = ssh::principal(&key);
	let ext = policy
		.admit(Method::SshKey, &principal, user.as_deref(), &asked)
		.map_err(|reason| Denial::Refused { principal: principal.clone(), reason })?;
	Ok(Admitted { principal, method: Method::SshKey, user, asked, ext })
}

/// The Tailscale identity of `conn`'s peer, when `server` takes one
/// ([`tailnet_identity`], `whois` off the async threads).
async fn tailnet_of(conn: &Conn, server: &JoinServer) -> Result<String, NotTailnet> {
	// The handshake's path: a connection opens no others.
	let local = conn
		.quic()
		.path(noq::PathId::ZERO)
		.and_then(|path| path.local_ip().ok().flatten());
	let (Some(remote), local) = (conn.remote_addr(), local) else {
		return Err(NotTailnet::NotDirect);
	};
	let (on, interfaces, whois) =
		(server.policy.tailscale(), server.interfaces.clone(), Arc::clone(&server.whois));
	aiden_os::unblock(aiden_thread::Qos::User, move || {
		tailnet_identity(on, &interfaces, local, remote, &*whois)
	})
	.await
	.map_err(NotTailnet::Lookup)?
}

/// The Tailscale login (or first tag) of the peer at `remote`, when one
/// counts.
///
/// It counts when the policy takes Tailscale identities (`on`) and the
/// connection reached this host's `local` address over its Tailscale
/// interface from a tailnet address: only then does tailscaled's answer
/// (`whois`) speak for the peer. `whois` is asked only then.
///
/// # Errors
/// The first condition that fails, or `whois`'s failure.
pub fn tailnet_identity(
	on: bool,
	interfaces: &Interfaces,
	local: Option<IpAddr>,
	remote: SocketAddr,
	whois: &WhoisFn,
) -> Result<String, NotTailnet> {
	if !on {
		return Err(NotTailnet::Off);
	}
	let local = local.ok_or(NotTailnet::NotDirect)?;
	if interfaces.carrying(local) != Some(Network::Tailscale) {
		return Err(NotTailnet::NotCarried);
	}
	if !tailscale::is_tailnet(remote.ip()) {
		return Err(NotTailnet::NotTailnetPeer(remote.ip()));
	}
	whois(remote)
		.map(|who| who.principal)
		.map_err(NotTailnet::Whois)
}

/// Writes `message` as one frame.
async fn write(w: &mut (impl AsyncWrite + Unpin), message: &impl Serialize) -> io::Result<()> {
	let bytes = postcard::to_allocvec(message).map_err(io::Error::other)?;
	frame::write_frame(w, &bytes).await
}

/// Reads the target's next message.
async fn read_server(r: &mut (impl AsyncRead + Unpin)) -> Result<ServerMsg, JoinError> {
	let bytes = frame::read_frame(r, MAX_MESSAGE)
		.await
		.map_err(JoinError::Stream)?;
	postcard::from_bytes(&bytes).map_err(JoinError::Malformed)
}

/// Reads the joiner's next message.
async fn read_client(r: &mut (impl AsyncRead + Unpin)) -> Result<ClientMsg, Denial> {
	let bytes = frame::read_frame(r, MAX_MESSAGE)
		.await
		.map_err(Denial::Stream)?;
	postcard::from_bytes(&bytes).map_err(Denial::Malformed)
}

#[cfg(test)]
mod tests {
	use std::{
		sync::atomic::{AtomicU32, Ordering},
		time::Duration,
	};

	use parking_lot::Mutex;
	use aiden_sshkey::PrivateKey;

	use super::*;
	use crate::{NodeKey, tls::TlsOpts};

	/// A domain of the tests' own.
	const DOMAIN: ProofDomain = ProofDomain {
		exporter_label:   b"EXPORTER-join-test",
		sshsig_namespace: "join-test@aiden.rbc.com",
		transcript_tag:   b"join-test-v1\0",
	};
	/// The tests' protocol.
	const ALPN: &[u8] = b"join/1";
	/// A hang guard.
	const WAIT: Duration = Duration::from_secs(20);

	/// Lets in the keys it lists (and Tailscale identities when told),
	/// answering with the asked bytes after `welcome `.
	struct Allow {
		keys:      Vec<PublicKey>,
		tailscale: bool,
	}

	impl JoinPolicy for Allow {
		fn authorized_keys(&self, _user: Option<&str>) -> Vec<AuthorizedKey> {
			let entry = |key: &PublicKey| AuthorizedKey { options: Vec::new(), key: key.clone() };
			self.keys.iter().map(entry).collect()
		}

		fn tailscale(&self) -> bool {
			self.tailscale
		}

		fn admit(
			&self,
			_method: Method,
			_principal: &str,
			_user: Option<&str>,
			ext: &[u8],
		) -> Result<Vec<u8>, String> {
			Ok([b"welcome ".as_slice(), ext].concat())
		}
	}

	/// A target authorizing `keys`.
	fn target(keys: Vec<PublicKey>) -> JoinServer {
		let mut server = JoinServer::new(DOMAIN, Allow { keys, tailscale: true });
		server.interfaces = Interfaces::default();
		server
	}

	fn opts() -> TlsOpts {
		TlsOpts {
			alpns:           vec![ALPN],
			idle:            WAIT,
			bidi:            4,
			uni:             0,
			early_data:      false,
			client_auth:     tls::ClientAuth::Off,
			max_udp_payload: tls::DEFAULT_UDP_PAYLOAD,
			congestion:      tls::Congestion::Cubic,
			legacy_until:    u64::MAX,
		}
	}

	/// A direct connection on loopback: the dialer's end and the target's.
	async fn direct_pair() -> (Conn, Conn, noq::Endpoint, noq::Endpoint) {
		let key = NodeKey::generate_ephemeral().expect("a key");
		let config = tls::server_config(&key, &opts()).expect("a server config");
		let serving = noq::Endpoint::server(config, SocketAddr::from(([127, 0, 0, 1], 0)))
			.expect("a server endpoint");
		let dialing =
			noq::Endpoint::client(SocketAddr::from(([127, 0, 0, 1], 0))).expect("a client endpoint");
		let client = tls::client_config(
			vec![key.fingerprint().to_owned()],
			Arc::new(Mutex::new(None)),
			&opts(),
		)
		.expect("a client config");
		let addr = serving.local_addr().expect("bound");
		let (dialed, accepted) = tokio::join!(
			async {
				dialing
					.connect_with(client, addr, "aiden-node")
					.expect("connect")
					.await
			},
			async { serving.accept().await.expect("an incoming").await },
		);
		let (dialed, accepted) = (dialed.expect("dialed"), accepted.expect("accepted"));
		(Conn::from(dialed), Conn::from(accepted), dialing, serving)
	}

	/// Joins over (`joiner`, `target`) with `creds`, the target serving
	/// with `server`: both sides' outcomes.
	async fn join(
		joiner: &Conn,
		target: &Conn,
		server: &JoinServer,
		creds: &[Credential],
	) -> (Result<Accepted, JoinError>, Result<Admitted, Denial>) {
		let (mut send, mut recv) = joiner.open_bi().await.expect("a stream");
		let request = Request {
			user:      Some(String::from("can")),
			tailscale: false,
			ext:       b"t".to_vec(),
		};
		let joining = client(joiner, &mut send, &mut recv, &DOMAIN, creds, request);
		let serving = async {
			let (mut send, mut recv) = target.accept_bi().await.expect("the joiner's stream");
			super::server(target, &mut send, &mut recv, server).await
		};
		tokio::time::timeout(WAIT, async { tokio::join!(joining, serving) })
			.await
			.expect("the join ends")
	}

	fn key(comment: &str) -> PrivateKey {
		PrivateKey::ed25519(comment).expect("a key")
	}

	#[tokio::test]
	async fn a_device_with_an_authorized_key_joins_over_udp() {
		let (joiner, target, _dialing, _serving) = direct_pair().await;
		let (stranger, device) = (key("stranger"), key("laptop"));
		let server = target_with(&[&device]);
		let creds = [Credential::from_key(stranger), Credential::from_key(device.clone())];
		let (accepted, admitted) = join(&joiner, &target, &server, &creds).await;
		let accepted = accepted.expect("joined");
		let admitted = admitted.expect("admitted");
		assert_eq!(accepted.method, Method::SshKey);
		assert_eq!(accepted.principal, ssh::principal(device.public()));
		assert_eq!(accepted.ext, b"welcome t", "the policy's answer reaches the joiner");
		assert_eq!(admitted.principal, accepted.principal);
		assert_eq!((admitted.user.as_deref(), admitted.asked.as_slice()), (Some("can"), &b"t"[..]));
	}

	#[tokio::test]
	async fn a_device_without_an_authorized_key_hears_only_denied() {
		let (joiner, target, _dialing, _serving) = direct_pair().await;
		let server = target_with(&[&key("someone else")]);
		let creds = [Credential::from_key(key("laptop"))];
		let (accepted, admitted) = join(&joiner, &target, &server, &creds).await;
		assert!(
			matches!(accepted, Err(JoinError::Denied { ref reason }) if reason == "denied"),
			"{accepted:?}"
		);
		assert!(matches!(admitted, Err(Denial::NoKey)), "{admitted:?}");
	}

	/// The plan's replay check: a proof made on one connection, sent on
	/// another, does not verify there (its exporter differs).
	#[tokio::test]
	async fn a_proof_replayed_on_another_connection_fails_with_bad_signature() {
		let device = key("laptop");
		let server = target_with(&[&device]);
		let cred = Credential::from_key(device.clone());
		let hello = || Hello {
			version:   VERSION,
			user:      Some(String::from("can")),
			tailscale: false,
			keys:      vec![cred.openssh()],
			ext:       Vec::new(),
		};
		// The first connection: a proof as the client makes it.
		let (joiner, target, _d1, _s1) = direct_pair().await;
		let (mut send, mut recv) = joiner.open_bi().await.expect("a stream");
		let first = async {
			let (mut send, mut recv) = target.accept_bi().await.expect("a stream");
			super::server(&target, &mut send, &mut recv, &server).await
		};
		let proving = async {
			write(&mut send, &ClientMsg::Hello(hello()))
				.await
				.expect("hello");
			let Ok(ServerMsg::Challenge { nonce, .. }) = read_server(&mut recv).await else {
				panic!("a challenge");
			};
			let exporter = tls::exporter(&joiner, &DOMAIN).expect("an exporter");
			let message = transcript(&DOMAIN, &exporter, &nonce, "can", &cred.openssh());
			let signature = cred.sign(&DOMAIN, &message).expect("a signature");
			write(&mut send, &ClientMsg::Proof { signature: signature.clone() })
				.await
				.expect("proof");
			assert!(matches!(read_server(&mut recv).await, Ok(ServerMsg::Accepted { .. })));
			signature
		};
		let (admitted, signature) = tokio::join!(first, proving);
		admitted.expect("the honest proof joins");
		// The second connection: the same proof replayed.
		let (joiner, target, _d2, _s2) = direct_pair().await;
		let (mut send, mut recv) = joiner.open_bi().await.expect("a stream");
		let second = async {
			let (mut send, mut recv) = target.accept_bi().await.expect("a stream");
			super::server(&target, &mut send, &mut recv, &server).await
		};
		let replaying = async {
			write(&mut send, &ClientMsg::Hello(hello()))
				.await
				.expect("hello");
			let Ok(ServerMsg::Challenge { .. }) = read_server(&mut recv).await else {
				panic!("a challenge");
			};
			write(&mut send, &ClientMsg::Proof { signature })
				.await
				.expect("proof");
			read_server(&mut recv).await
		};
		let (denial, heard) = tokio::join!(second, replaying);
		assert!(matches!(denial, Err(Denial::Proof(Reject::BadSignature))), "{denial:?}");
		assert!(matches!(heard, Ok(ServerMsg::Denied { .. })), "{heard:?}");
		println!("MEASURE join.replay_rejected=1");
	}

	/// The plan's relayed case: two nodes that only the relay on loopback
	/// connects (no internet), the device's key proven end to end.
	#[cfg(feature = "testing")]
	#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
	async fn a_device_with_an_authorized_key_joins_through_the_relay() {
		use crate::{
			Net, NetConfig, PathKind, ProtocolOpts,
			infra::{Infra, ProxyMode},
			relay::RelayTarget,
			testing::{AllowAll, StaticBook, relay::LoopbackRelay},
		};

		let relay = LoopbackRelay::start().await.expect("the relay starts");
		let mut nodes = Vec::new();
		for _ in 0..2 {
			let key = NodeKey::generate_ephemeral().expect("a key");
			let book = Arc::new(StaticBook::default());
			let mut config = NetConfig::new(key, vec![ALPN], book, Arc::new(AllowAll));
			config.direct = Some(SocketAddr::from(([127, 0, 0, 1], 0)));
			config.infra = Infra { relay: Some(RelayTarget::new(relay.url())), proxy: ProxyMode::Off };
			nodes.push(Net::bind(config).expect("a node binds"));
		}
		let (dialing, serving) = (&nodes[0], &nodes[1]);
		let mut listener = serving
			.listen(ALPN, ProtocolOpts::default())
			.expect("listen");
		tokio::time::timeout(WAIT, async {
			while relay.links() < 2 {
				tokio::time::sleep(Duration::from_millis(10)).await;
			}
		})
		.await
		.expect("both nodes link to the relay");
		let (dialed, accepted) = tokio::join!(
			tokio::time::timeout(WAIT, dialing.connect(serving.id(), ALPN)),
			listener.accept(),
		);
		let dialed = dialed
			.expect("the connect ends")
			.expect("connected through the relay");
		assert_eq!(dialed.path(), PathKind::Relayed);
		let joiner = dialed.conn().clone();
		let target = accepted.expect("accepted").conn().clone();
		let device = key("phone");
		let server = target_with(&[&device]);
		let (accepted, admitted) =
			join(&joiner, &target, &server, &[Credential::from_key(device.clone())]).await;
		assert_eq!(
			accepted.expect("joined through the relay").principal,
			ssh::principal(device.public())
		);
		admitted.expect("admitted through the relay");
		for node in &nodes {
			node.shutdown().await;
		}
	}

	/// A target authorizing `keys`' public halves.
	fn target_with(keys: &[&PrivateKey]) -> JoinServer {
		target(keys.iter().map(|key| key.public().clone()).collect())
	}

	/// The plan's Tailscale rule, with a fake `whois`: an identity is taken
	/// only when the policy turns Tailscale on and the connection arrived
	/// on this host's Tailscale interface from a tailnet address; `whois` is
	/// not asked otherwise.
	#[test]
	fn a_tailscale_identity_counts_only_over_the_tailscale_interface_with_the_policy_on() {
		let interfaces = Interfaces::of(&[
			(String::from("tailscale0"), "100.101.102.103".parse().expect("ip")),
			(String::from("en0"), "192.168.1.20".parse().expect("ip")),
		]);
		// `WhoisFn` is `'static`: the count is shared, not borrowed.
		let asked = Arc::new(AtomicU32::new(0));
		let counted = Arc::clone(&asked);
		let whois = move |_peer: SocketAddr| -> Result<Whois, tailscale::Error> {
			counted.fetch_add(1, Ordering::Relaxed);
			Ok(Whois { principal: String::from("alice@github"), node: String::from("laptop") })
		};
		let tailnet_local = Some("100.101.102.103".parse().expect("ip"));
		let lan_local = Some("192.168.1.20".parse().expect("ip"));
		let tailnet_peer: SocketAddr = "100.64.0.9:41641".parse().expect("addr");
		let lan_peer: SocketAddr = "192.168.1.30:41641".parse().expect("addr");
		let identity = |on, local, remote| tailnet_identity(on, &interfaces, local, remote, &whois);

		assert_eq!(identity(true, tailnet_local, tailnet_peer).expect("taken"), "alice@github");
		assert_eq!(asked.load(Ordering::Relaxed), 1);
		assert!(matches!(identity(false, tailnet_local, tailnet_peer), Err(NotTailnet::Off)));
		assert!(matches!(identity(true, lan_local, tailnet_peer), Err(NotTailnet::NotCarried)));
		assert!(matches!(identity(true, None, tailnet_peer), Err(NotTailnet::NotDirect)));
		assert!(matches!(
			identity(true, tailnet_local, lan_peer),
			Err(NotTailnet::NotTailnetPeer(_))
		));
		assert_eq!(
			asked.load(Ordering::Relaxed),
			1,
			"whois is asked only for an eligible connection"
		);
		let failing = |_peer: SocketAddr| -> Result<Whois, tailscale::Error> {
			Err(tailscale::Error::NotInstalled)
		};
		assert!(matches!(
			tailnet_identity(true, &interfaces, tailnet_local, tailnet_peer, &failing),
			Err(NotTailnet::Whois(_))
		));
	}

	/// Over loopback (no Tailscale interface) an offered Tailscale identity
	/// is not taken and the join goes on with keys.
	#[tokio::test]
	async fn an_offered_tailscale_identity_off_the_tailnet_falls_back_to_keys() {
		let (joiner, target, _dialing, _serving) = direct_pair().await;
		let device = key("laptop");
		let mut server = target_with(&[&device]);
		server.whois = Arc::new(|_peer: SocketAddr| -> Result<Whois, tailscale::Error> {
			panic!("whois is not asked off the tailnet")
		});
		let (mut send, mut recv) = joiner.open_bi().await.expect("a stream");
		let request = Request { user: None, tailscale: true, ext: Vec::new() };
		let creds = [Credential::from_key(device)];
		let joining = client(&joiner, &mut send, &mut recv, &DOMAIN, &creds, request);
		let serving = async {
			let (mut send, mut recv) = target.accept_bi().await.expect("a stream");
			super::server(&target, &mut send, &mut recv, &server).await
		};
		let (accepted, admitted) = tokio::join!(joining, serving);
		assert_eq!(accepted.expect("joined").method, Method::SshKey);
		assert_eq!(admitted.expect("admitted").method, Method::SshKey);
	}
}
