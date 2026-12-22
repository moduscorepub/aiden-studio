//! Byte-for-byte compatibility with every Aiden released before the
//! extraction: what these produce went over the wire or into files
//! (`host_key`, `host_cert.der`) with the pre-move code (base commit
//! `14aba97f3`), so a change here breaks old clients or hosts.
//!
//! The expected bytes were derived from the pre-move sources and checked
//! independently (SHA-256, Ed25519 and base64 outside Rust). The hybrid
//! keys' are the relay's (`tests/fixtures/node-proofs.txt`, the relay's
//! `testdata/node-proofs.txt` derived with circl from the same seeds): two
//! implementations agree on them. The
//! key-file tests need feature `server` (`--all-features`).

#[cfg(feature = "server")]
use aiden_net::{KeyFiles, NodeKey};
use aiden_net::{NodeId, ProofDomain, frame, proof, tls};

/// Aiden's proof domain, as its released versions hard-coded it.
const AIDEN: ProofDomain = ProofDomain {
	exporter_label:   b"EXPORTER-aiden-auth",
	sshsig_namespace: "aiden-auth@aiden.rbc.com",
	transcript_tag:   b"aiden-auth-v1\0",
};

/// The DER of an Ed25519 PKCS#8 v1 key around `seed`, as Aiden writes
/// `host_key` (RFC 8410).
#[cfg(feature = "server")]
fn pkcs8(seed: [u8; 32]) -> Vec<u8> {
	let mut der = vec![
		0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
		0x20,
	];
	der.extend_from_slice(&seed);
	der
}

fn hex(bytes: &[u8]) -> String {
	aiden_encoding::hex::encode(bytes)
}

#[test]
fn the_login_transcript_is_aiden_v1() {
	let transcript = proof::ssh::transcript(&AIDEN, &[1; 32], &[2; 32], "u", "k");
	assert_eq!(
		hex(&transcript),
		"7465726e2d617574682d76310001010101010101010101010101010101010101010101010101010101010101\
		 01020202020202020202020202020202020202020202020202020202020202020275006b"
	);
}

#[test]
fn fingerprints_hash_the_subject_public_key_info() {
	assert_eq!(tls::fingerprint(&[3; 44]), "SHA256:qjcYu8x6sHNAcLm9khF5kBmd1bQEH5MAMNUwsnpio88");
	// The Ed25519 base point: `endpoint_fingerprint` before the move.
	let mut base = [0x66; 32];
	base[0] = 0x58;
	assert_eq!(
		NodeId::Ed25519(base).fingerprint(),
		"SHA256:SuJVzkKh0nUW4/ZG5nXvT/6nOheWfuH1SVwBworu1GA"
	);
}

/// The hybrid id of master seed `0x11…`, as the relay's vectors have it.
const HYBRID_11: &str = "0164ad9e31eb5519b743a81cb2cc30ad31bba18bf20306ca9af1cfad7d4713ff66";

#[test]
fn a_master_seed_derives_the_hybrid_id_the_relay_derives() {
	let id = NodeId::from_seed(&[0x11; 32]);
	assert_eq!(id.to_string(), HYBRID_11);
	assert_eq!(
		NodeId::legacy_from_seed(&[0x2a; 32]).to_string(),
		"197f6b23e16c8532c6abc838facd5ea789be0c76b2920334039bfa8b3d368d61"
	);
}

/// The host key files released Terns wrote, and the name their certificates
/// carry.
#[cfg(feature = "server")]
const AIDEN_HOST: KeyFiles = KeyFiles {
	key:       "host_key",
	key_v2:    "host_key_v2",
	cert:      "host_cert.der",
	cert_name: "aiden",
};

#[test]
#[cfg(feature = "server")]
fn a_aiden_host_key_file_loads_to_the_same_key_and_certificate_name() {
	let dir = tempfile::tempdir().expect("tmp");
	std::fs::write(dir.path().join("host_key"), pkcs8([7; 32])).expect("host_key");
	let key = NodeKey::load_or_create(dir.path(), AIDEN_HOST).expect("loads");
	let legacy = key.legacy_id().expect("the Ed25519 key is kept");
	assert_eq!(
		hex(legacy.as_bytes()),
		"ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c",
		"the Ed25519 public key of seed [7; 32]"
	);
	assert_eq!(key.legacy_fingerprint(), Some("SHA256:Mkvi3qi8REYbAjPlH6SJAu1rHMZx53Oa8lUeC/5o9U4"));
	assert_eq!(key.legacy_fingerprint(), Some(legacy.fingerprint().as_str()));
	assert_eq!(key.fingerprint(), key.id().fingerprint(), "the hybrid key beside it");
	// The certificate made for it names `aiden`: a dNSName ([2] IA5String).
	let cert = std::fs::read(dir.path().join("host_cert.der")).expect("host_cert.der");
	assert!(cert.array_windows().any(|w: &[u8; 6]| w == b"\x82\x04tern"), "SAN dNSName `aiden`");
}

/// A hybrid key file (`host_key_v2`): the PKCS#8 document of the master
/// seed `0x11…` loads to the relay's id for that seed.
#[test]
#[cfg(feature = "server")]
fn a_hybrid_key_file_loads_to_the_relays_id() {
	let dir = tempfile::tempdir().expect("tmp");
	let mut der = aiden_encoding::hex::decode(
		b"303e020100301506136997d0ef96e1cbda8fcba188a3f68e82deeb2904220420",
	)
	.expect("hex");
	der.extend_from_slice(&[0x11; 32]);
	std::fs::write(dir.path().join("host_key_v2"), der).expect("host_key_v2");
	let key = NodeKey::load_or_create(dir.path(), AIDEN_HOST).expect("loads");
	assert_eq!(key.id().to_string(), HYBRID_11);
	assert_eq!(key.legacy_id(), None, "no Ed25519 key is made");
	assert!(!dir.path().join("host_key").exists());
}

#[test]
fn frames_are_prefixed_with_a_little_endian_u32() {
	assert_eq!(frame::prefix(0).expect("0"), [0, 0, 0, 0]);
	assert_eq!(frame::prefix(1).expect("1"), [1, 0, 0, 0]);
	assert_eq!(frame::prefix(65_536).expect("65 536"), [0, 0, 1, 0]);
	assert_eq!(frame::prefix(u32::MAX as usize).expect("2³²−1"), [0xff; 4]);
	#[cfg(target_pointer_width = "64")]
	assert!(frame::prefix(u32::MAX as usize + 1).is_err(), "2³² does not fit");
}

#[tokio::test]
async fn frames_round_trip_and_an_oversized_length_is_refused() {
	let mut out = Vec::new();
	frame::write_frame(&mut out, b"abc").await.expect("write");
	assert_eq!(out, b"\x03\x00\x00\x00abc");
	let mut reader = &out[..];
	assert_eq!(frame::read_frame(&mut reader, 3).await.expect("read"), b"abc");
	// 2³²−1 announced: refused before anything is allocated.
	let mut reader = &[0xff, 0xff, 0xff, 0xff, 0][..];
	let error = frame::read_frame(&mut reader, 1 << 20)
		.await
		.expect_err("too long");
	assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}
