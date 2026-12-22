//! Proof of who a person or a new device is, beyond the node keys TLS
//! already proves.
//!
//! An SSH key's signature over the connection's TLS
//! exporter ([`ssh`], keys from files or an agent, [`agent`], chosen by
//! `~/.ssh/config`, [`ssh_config`]).
//!
//! A device that is not (yet) a member proves its person with [`join`]
//! (feature `server`): an SSH key or its Tailscale login, over one stream.
//!
//! Every constant that makes such a proof one application's and not
//! another's is a [`ProofDomain`]: a signature made for one domain never
//! verifies in another.

pub mod agent;
#[cfg(feature = "server")]
pub mod join;
pub mod ssh;
pub mod ssh_config;

/// The constants an application fixes once for its proofs. Aiden's
/// reproduce its wire bytes exactly:
///
/// ```ignore
/// const DOMAIN: ProofDomain = ProofDomain {
/// 	exporter_label:   b"EXPORTER-aiden-auth",
/// 	sshsig_namespace: "aiden-auth@aiden.rbc.com",
/// 	transcript_tag:   b"aiden-auth-v1\0",
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofDomain {
	/// The TLS exporter label the proof binds to (RFC 5705/8446 §7.5), so
	/// a signature is good on one connection only.
	pub exporter_label:   &'static [u8],
	/// The SSHSIG namespace signatures are made in (`ssh-keygen -Y sign -n`).
	pub sshsig_namespace: &'static str,
	/// The bytes a signed transcript starts with, its version included.
	pub transcript_tag:   &'static [u8],
}
