//! Aiden's constants for the aiden-net primitives: the ALPNs its QUIC
//! connections speak, their TLS and transport settings, and the proof
//! domains its logins sign in. Changing any of them breaks every Aiden host
//! and client released before.
//!
//! # The bound login
//!
//! A login proves an SSH key by signing a transcript. In the challenged
//! login ([`ALPN`], [`DOMAIN`]) the host picks the key and sends a fresh
//! nonce, which costs a round trip before the client can sign. In the
//! bound login ([`ALPN_BOUND`], [`BOUND`]) the client signs at once, right
//! after the QUIC handshake, with the first key it offers, over
//! [`bound_transcript`]: [`BOUND`]'s tag, 32 bytes of the connection's TLS
//! exporter under [`BOUND`]'s own label (RFC 8446 §7.5), the user it asks
//! for (as its hello says, empty for the host's default) and the key. It
//! sends that proof and the daemon's hello inside its hello, and the host
//! answers with its decision: one relayed round trip less.
//!
//! The exporter takes the place of the nonce. TLS 1.3 derives it from the
//! connection's own handshake (both ends' randoms, the key exchange, the
//! host's certificate), so it differs on every connection and only the
//! two ends of this one know it: a proof captured, or one a rogue host
//! collects from a client that dialed it, signs a value no other
//! connection has, and fails anywhere else. The client checks the host's
//! key before it signs (the key is pinned), and the label and tag are the
//! bound login's own, so a bound proof never verifies as a challenged one
//! nor the other way round. The host applies the same rules either way:
//! the policy, `authorized_keys`, the user; when the first key is not the
//! one it would let in, it challenges the one it would, as in the
//! challenged login.
//!
//! The client offers both ALPNs, [`ALPN_BOUND`] first; a host picks the
//! first of its own it is offered, so a current host runs the bound login
//! with a current client, and the challenged one with a build before it
//! (which offers [`ALPN`] alone), and a current client runs the challenged
//! login with a host before it (which knows [`ALPN`] alone).

use std::{ffi::OsStr, time::Duration};

use aiden_net::{
	ProofDomain,
	tls::{ClientAuth, Congestion, DEFAULT_UDP_PAYLOAD, TlsOpts},
};

/// Set to `cubic`, Aiden's connections run Cubic rather than `BBRv3`
/// ([`congestion`]): for comparing the two, and a way back should noq's
/// `BBRv3` (marked experimental) misbehave on some path.
const CONGESTION_ENV: &str = "AIDEN_REMOTE_CONGESTION";

/// The ALPN protocol both sides speak: every Aiden knows it, and with it the
/// challenged login.
pub(super) const ALPN: &[u8] = b"aiden";

/// The ALPN protocol of the bound login: a host that picks it reads a
/// proof in the client's hello ([`BOUND`]).
pub(super) const ALPN_BOUND: &[u8] = b"aiden/2";

/// Aiden's proofs: the exporter label, SSHSIG namespace and transcript tag
/// every released Aiden signs and checks.
pub(super) const DOMAIN: ProofDomain = ProofDomain {
	exporter_label:   b"EXPORTER-aiden-auth",
	sshsig_namespace: "aiden-auth@aiden.rbc.com",
	transcript_tag:   b"aiden-auth-v1\0",
};

/// The bound login's proofs ([`bound_transcript`]): an exporter label and a
/// transcript tag of their own, so no proof made for one login verifies in
/// the other; the SSHSIG namespace is the same.
pub(super) const BOUND: ProofDomain = ProofDomain {
	exporter_label:   b"EXPORTER-aiden-auth-bound",
	sshsig_namespace: "aiden-auth@aiden.rbc.com",
	transcript_tag:   b"aiden-auth-bound-v1\0",
};

/// What a bound proof signs for acting as `user` (empty: the host's
/// default) with `key` (OpenSSH) on the connection whose [`BOUND`]
/// exporter is `exporter`: the transcript of
/// [`aiden_net::proof::ssh::transcript`], the exporter standing in for
/// the host's nonce as well (it is as fresh, and known to this connection's
/// two ends alone).
pub(super) fn bound_transcript(exporter: &[u8; 32], user: &str, key: &str) -> Vec<u8> {
	aiden_net::proof::ssh::transcript(&BOUND, exporter, exporter, user, key)
}

/// How many tunnel streams (`super::tunnel`) a client may have open toward
/// the host at once: its pages' connections beyond them wait their turn.
pub(super) const TUNNELS: u32 = 256;

/// Aiden's QUIC settings with idle timeout `idle`: [`ALPN_BOUND`] then
/// [`ALPN`] (only [`ALPN`] without `bound`, as builds before the bound
/// login), 0-RTT both ways (the first flight carries only the client's
/// hello; nothing acts on it before the exporter-bound proof), and one
/// control stream per client toward the host plus one spare and
/// [`TUNNELS`] tunnel streams (the host opens the rest); the congestion
/// controller [`CONGESTION_ENV`] picks ([`congestion`]); legacy Ed25519
/// keys accepted until [`aiden_net::LEGACY_UNTIL`] (tests that exercise
/// them set their own).
pub(super) fn tls(idle: Duration, bound: bool) -> TlsOpts {
	TlsOpts {
		alpns: if bound {
			vec![ALPN_BOUND, ALPN]
		} else {
			vec![ALPN]
		},
		idle,
		bidi: 2 + TUNNELS,
		uni: 0,
		early_data: true,
		client_auth: ClientAuth::Off,
		max_udp_payload: DEFAULT_UDP_PAYLOAD,
		congestion: congestion(std::env::var_os(CONGESTION_ENV).as_deref()),
		legacy_until: aiden_net::LEGACY_UNTIL,
	}
}

/// The congestion controller for [`CONGESTION_ENV`]'s value `choice`:
/// `BBRv3`, which keeps the relay's and the mobile network's queues short so
/// keystrokes and control replies do not wait behind bulk, unless it says
/// `cubic` (any case).
fn congestion(choice: Option<&OsStr>) -> Congestion {
	match choice {
		Some(choice) if choice.eq_ignore_ascii_case("cubic") => Congestion::Cubic,
		_ => Congestion::Bbr3,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Remote connections run `BBRv3` unless the environment asks for Cubic;
	/// anything else it says keeps `BBRv3`.
	#[test]
	fn connections_run_bbr3_unless_cubic_is_asked_for() {
		assert_eq!(congestion(None), Congestion::Bbr3);
		assert_eq!(congestion(Some(OsStr::new("cubic"))), Congestion::Cubic);
		assert_eq!(congestion(Some(OsStr::new("CUBIC"))), Congestion::Cubic);
		assert_eq!(congestion(Some(OsStr::new("bbr"))), Congestion::Bbr3);
		assert_eq!(congestion(Some(OsStr::new(""))), Congestion::Bbr3);
	}

	/// What every released Aiden put on the wire (base `14aba97f3`:
	/// `tls::ALPN`, `tls::EXPORTER_LABEL`, `auth::NAMESPACE`, the
	/// transcript's tag).
	#[test]
	fn the_constants_are_the_released_ones() {
		assert_eq!(ALPN, b"aiden");
		assert_eq!(DOMAIN.exporter_label, b"EXPORTER-aiden-auth");
		assert_eq!(DOMAIN.sshsig_namespace, "aiden-auth@aiden.rbc.com");
		assert_eq!(DOMAIN.transcript_tag, b"aiden-auth-v1\0");
		let opts = tls(Duration::from_secs(30), false);
		assert_eq!(
			(opts.alpns, opts.bidi, opts.uni, opts.early_data),
			(vec![&b"aiden"[..]], 2 + TUNNELS, 0, true)
		);
	}
}
