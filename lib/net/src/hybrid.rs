//! Hybrid node keys (v2): a node's identity as an Ed448 key and an ML-DSA-44
//! key that both sign, plus an X448 key for sealing to it, all derived from
//! one 32-byte master seed.
//!
//! A hybrid signature is valid only when both halves verify, so the key
//! holds while either algorithm does. Its `SubjectPublicKeyInfo` (one
//! private algorithm, the three public keys concatenated) is what the
//! node's certificate carries; its SHA-256 is the node's id
//! ([`NodeId::Hybrid`]) and fingerprint.
//!
//! A node upgraded from an Ed25519 key vouches for its hybrid key with that
//! key until the legacy cutoff ([`crate::LEGACY_UNTIL`]): an *alias*, an
//! extension of its hybrid certificate carrying the Ed25519 public key and
//! its signature of the hybrid id, so a peer that knew the old id learns
//! the new one from the handshake.

use ed448_goldilocks::{
	Signature as Ed448Signature, SigningKey as Ed448Key, VerifyingKey as Ed448Public,
};
use ml_dsa::{
	EncodedVerifyingKey, MlDsa44, Signature as MlDsaSignature, SigningKey as MlDsaKey,
	VerifyingKey as MlDsaPublic,
};
use rustls::SignatureScheme;
use sha2::{Digest as _, Sha256};
use shake::{ExtendableOutput as _, Shake256, Update as _, XofReader as _};

use crate::NodeId;

/// The TLS 1.3 signature scheme of a hybrid handshake signature (TLS
/// private use range): the [`HybridKey::sign`] of what TLS signs.
pub const SCHEME: SignatureScheme = SignatureScheme::Unknown(0xfe48);
/// The context both halves of a hybrid signature sign in.
const CONTEXT: &[u8] = b"aiden-node-v2";
/// The DER of a hybrid key's `SubjectPublicKeyInfo` up to its key: the
/// algorithm (OID 2.25.15706015608844328098153814057505240489, no
/// parameters) and the BIT STRING's header.
const SPKI_PREFIX: [u8; 32] = [
	0x30, 0x82, 0x05, 0xad, 0x30, 0x15, 0x06, 0x13, 0x69, 0x97, 0xd0, 0xef, 0x96, 0xe1, 0xcb, 0xda,
	0x8f, 0xcb, 0xa1, 0x88, 0xa3, 0xf6, 0x8e, 0x82, 0xde, 0xeb, 0x29, 0x03, 0x82, 0x05, 0x92, 0x00,
];
/// The DER of a hybrid key's PKCS#8 (v1) document up to its master seed.
#[cfg(feature = "server")]
const PKCS8_PREFIX: [u8; 32] = [
	0x30, 0x3e, 0x02, 0x01, 0x00, 0x30, 0x15, 0x06, 0x13, 0x69, 0x97, 0xd0, 0xef, 0x96, 0xe1, 0xcb,
	0xda, 0x8f, 0xcb, 0xa1, 0x88, 0xa3, 0xf6, 0x8e, 0x82, 0xde, 0xeb, 0x29, 0x04, 0x22, 0x04, 0x20,
];
/// An Ed448 public key's length.
const ED448_LEN: usize = 57;
/// An ML-DSA-44 public key's length.
const MLDSA_LEN: usize = 1312;
/// An X448 key's length.
pub const X448_LEN: usize = 56;
/// The public key bundle's length: Ed448, ML-DSA-44, X448.
const KEY_LEN: usize = ED448_LEN + MLDSA_LEN + X448_LEN;
/// A hybrid `SubjectPublicKeyInfo`'s length.
const SPKI_LEN: usize = SPKI_PREFIX.len() + KEY_LEN;
/// An Ed448 signature's length.
const ED448_SIG_LEN: usize = 114;
/// A hybrid signature's length: Ed448, then ML-DSA-44.
pub const SIG_LEN: usize = ED448_SIG_LEN + 2420;
/// The DER of the alias extension's OID
/// (2.25.252771684356750289082776862574544875475).
const ALIAS_OID: [u8; 22] = [
	0x06, 0x14, 0x69, 0x82, 0xfc, 0xaa, 0x87, 0x8e, 0xf8, 0xe4, 0xaa, 0x91, 0xdf, 0x98, 0xb7, 0xf3,
	0xfe, 0xa8, 0x8d, 0xcb, 0xdf, 0x53,
];
/// What an alias's Ed25519 signature signs, before the hybrid id.
const ALIAS_MESSAGE: &[u8] = b"aiden-node alias v1\0";
/// An alias: the Ed25519 public key and its signature.
pub const ALIAS_LEN: usize = 32 + 64;
/// The DER of the id-Ed448 `AlgorithmIdentifier` (1.3.101.113): the
/// certificate's own signature algorithm.
#[cfg(feature = "server")]
const ED448_ALGORITHM: [u8; 7] = [0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x71];
/// The DER of a certificate's validity: from 1975-01-01 to 4096-01-01, as
/// rcgen makes them (nobody checks it).
#[cfg(feature = "server")]
const VALIDITY: [u8; 34] = [
	0x30, 0x20, 0x17, 0x0d, b'7', b'5', b'0', b'1', b'0', b'1', b'0', b'0', b'0', b'0', b'0', b'0',
	b'Z', 0x18, 0x0f, b'4', b'0', b'9', b'6', b'0', b'1', b'0', b'1', b'0', b'0', b'0', b'0', b'0',
	b'0', b'Z',
];

/// `N` bytes of SHAKE256 over `domain` then `seed`: one part of a key.
fn derive<const N: usize>(domain: &[u8], seed: &[u8; 32]) -> [u8; N] {
	let mut out = [0; N];
	Shake256::default()
		.chain(domain)
		.chain(seed)
		.finalize_xof()
		.read(&mut out);
	out
}

/// A node's hybrid key: what it signs with and the public keys it shows.
pub struct HybridKey {
	/// The master seed every part derives from.
	#[cfg(feature = "server")]
	seed:   [u8; 32],
	/// The Ed448 half.
	ed448:  Ed448Key,
	/// The ML-DSA-44 half.
	mldsa:  MlDsaKey<MlDsa44>,
	/// The X448 secret (RFC 7748), which punch offers are sealed to.
	x448:   [u8; X448_LEN],
	/// The `SubjectPublicKeyInfo`.
	spki:   Box<[u8; SPKI_LEN]>,
	/// SHA-256 of [`HybridKey::spki`]: the node's id.
	digest: [u8; 32],
}

impl HybridKey {
	/// The key of the master seed `seed`.
	pub fn from_seed(seed: &[u8; 32]) -> Self {
		let ed448 = Ed448Key::try_from(&derive::<ED448_LEN>(b"aiden-node-key-v2 ed448", seed)[..])
			.expect("57 bytes are an Ed448 secret key");
		let xi = derive::<32>(b"aiden-node-key-v2 ml-dsa-44", seed);
		let mldsa = MlDsaKey::<MlDsa44>::from_seed(&xi.into());
		let x448_secret = derive(b"aiden-node-key-v2 x448", seed);
		let x448 = x448_public(x448_secret);
		let mut spki = Box::new([0; SPKI_LEN]);
		let (prefix, key) = spki.split_at_mut(SPKI_PREFIX.len());
		prefix.copy_from_slice(&SPKI_PREFIX);
		let (ed448_pub, rest) = key.split_at_mut(ED448_LEN);
		let (mldsa_pub, x448_pub) = rest.split_at_mut(MLDSA_LEN);
		ed448_pub.copy_from_slice(&ed448.verifying_key().to_bytes());
		mldsa_pub.copy_from_slice(&mldsa.expanded_key().verifying_key().encode());
		x448_pub.copy_from_slice(&x448);
		let digest = Sha256::digest(&spki[..]).into();
		Self {
			#[cfg(feature = "server")]
			seed: *seed,
			ed448,
			mldsa,
			x448: x448_secret,
			spki,
			digest,
		}
	}

	/// A key from fresh OS randomness.
	pub fn generate() -> Result<Self, getrandom::Error> {
		let mut seed = [0; 32];
		getrandom::fill(&mut seed)?;
		Ok(Self::from_seed(&seed))
	}

	/// The X448 secret: what a punch offer sealed to this node opens with
	/// (`punch::seal` v2).
	pub const fn x448_secret(&self) -> &[u8; X448_LEN] {
		&self.x448
	}

	/// The X448 public key, the last part of the `SubjectPublicKeyInfo`.
	pub fn x448_public(&self) -> &[u8; X448_LEN] {
		self
			.spki
			.last_chunk()
			.expect("the key bundle ends with the X448 key")
	}

	/// The `SubjectPublicKeyInfo` DER: what the certificate carries and the
	/// id hashes.
	pub fn spki(&self) -> &[u8; SPKI_LEN] {
		&self.spki
	}

	/// The node it is.
	pub const fn id(&self) -> NodeId {
		NodeId::Hybrid(self.digest)
	}

	/// The hybrid signature of `message`: Ed448 then ML-DSA-44 (both pure,
	/// deterministic, in the node context), [`SIG_LEN`] bytes.
	pub fn sign(&self, message: &[u8]) -> Vec<u8> {
		let mut out = Vec::with_capacity(SIG_LEN);
		let ed448 = self
			.ed448
			.sign_ctx(CONTEXT, message)
			.expect("the context is shorter than 256 bytes");
		out.extend_from_slice(&ed448.to_bytes());
		let mldsa = self
			.mldsa
			.expanded_key()
			.sign_deterministic(message, CONTEXT)
			.expect("the context is shorter than 256 bytes");
		out.extend_from_slice(&mldsa.encode());
		out
	}
}

#[cfg(feature = "server")]
impl HybridKey {
	/// The key a PKCS#8 document (its key file) holds: exactly the hybrid
	/// algorithm's prefix and a 32-byte master seed.
	pub fn from_pkcs8(der: &[u8]) -> Option<Self> {
		let seed = der.strip_prefix(&PKCS8_PREFIX[..])?.as_array()?;
		Some(Self::from_seed(seed))
	}

	/// The PKCS#8 document of the key (its key file).
	pub fn pkcs8(&self) -> [u8; 64] {
		let mut out = [0; 64];
		out[..32].copy_from_slice(&PKCS8_PREFIX);
		out[32..].copy_from_slice(&self.seed);
		out
	}

	/// A self-signed certificate for the key, named `name` (subject,
	/// issuer and DNS name), with the `alias` extension when given
	/// ([`alias`]). Its own signature is Ed448's, without a context: nobody
	/// checks it, so it is kept small.
	pub fn certificate(&self, name: &str, alias: Option<&[u8; ALIAS_LEN]>) -> Vec<u8> {
		use yasna::{DERWriter, Tag, models::ObjectIdentifier};

		/// A name of one common name.
		fn write_name(writer: DERWriter<'_>, name: &str) {
			writer.write_sequence(|w| {
				w.next().write_set(|w| {
					w.next().write_sequence(|w| {
						w.next()
							.write_oid(&ObjectIdentifier::from_slice(&[2, 5, 4, 3]));
						w.next().write_utf8_string(name);
					});
				});
			});
		}

		let san = yasna::construct_der(|w| {
			w.write_sequence(|w| {
				w.next()
					.write_tagged_implicit(Tag::context(2), |w| w.write_ia5_string(name));
			});
		});
		let tbs = yasna::construct_der(|w| {
			w.write_sequence(|w| {
				w.next().write_tagged(Tag::context(0), |w| w.write_u8(2));
				w.next().write_bigint_bytes(&self.digest[..16], true);
				w.next().write_der(&ED448_ALGORITHM);
				write_name(w.next(), name);
				w.next().write_der(&VALIDITY);
				write_name(w.next(), name);
				w.next().write_der(&self.spki[..]);
				w.next().write_tagged(Tag::context(3), |w| {
					w.write_sequence(|w| {
						w.next().write_sequence(|w| {
							w.next()
								.write_oid(&ObjectIdentifier::from_slice(&[2, 5, 29, 17]));
							w.next().write_bytes(&san);
						});
						if let Some(alias) = alias {
							w.next().write_sequence(|w| {
								w.next().write_der(&ALIAS_OID);
								w.next()
									.write_bytes(&yasna::construct_der(|w| w.write_bytes(alias)));
							});
						}
					});
				});
			});
		});
		let signature = self.ed448.sign_raw(&tbs).to_bytes();
		yasna::construct_der(|w| {
			w.write_sequence(|w| {
				w.next().write_der(&tbs);
				w.next().write_der(&ED448_ALGORITHM);
				w.next().write_bitvec_bytes(&signature, signature.len() * 8);
			});
		})
	}

	/// The alias by which the Ed25519 key `legacy` vouches for this key:
	/// its public key and its signature of this key's id.
	pub fn alias(&self, legacy: &ed25519_dalek::SigningKey) -> [u8; ALIAS_LEN] {
		use ed25519_dalek::Signer as _;
		let mut message = [0; ALIAS_MESSAGE.len() + 32];
		message[..ALIAS_MESSAGE.len()].copy_from_slice(ALIAS_MESSAGE);
		message[ALIAS_MESSAGE.len()..].copy_from_slice(&self.digest);
		let mut out = [0; ALIAS_LEN];
		out[..32].copy_from_slice(legacy.verifying_key().as_bytes());
		out[32..].copy_from_slice(&legacy.sign(&message).to_bytes());
		out
	}
}

impl std::fmt::Debug for HybridKey {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("HybridKey")
			.field("id", &self.id())
			.finish_non_exhaustive()
	}
}

/// The X448 public key of `secret`: the secret times the base point.
pub fn x448_public(secret: [u8; X448_LEN]) -> [u8; X448_LEN] {
	x448::x448(secret, x448::X448_BASEPOINT_BYTES)
		.expect("a clamped scalar times the base point is not low order")
}

/// The X448 shared secret of `secret` and the public key `public`; `None`
/// when `public` is a low-order point (which would make it all zero).
pub fn x448_agree(secret: [u8; X448_LEN], public: [u8; X448_LEN]) -> Option<[u8; X448_LEN]> {
	x448::x448(secret, public).filter(|shared| shared.iter().any(|&byte| byte != 0))
}

/// A hybrid public key, parsed from its `SubjectPublicKeyInfo`.
#[derive(Clone, Debug)]
pub struct PublicKey {
	/// The Ed448 half.
	ed448: Ed448Public,
	/// The ML-DSA-44 half.
	mldsa: MlDsaPublic<MlDsa44>,
	/// The X448 key punch offers are sealed to.
	x448:  [u8; X448_LEN],
}

impl PublicKey {
	/// The key `spki` is: exactly the hybrid prefix and a key bundle whose
	/// Ed448 key is strict ([`strict_ed448`]); `None` for anything else
	/// (another algorithm, a truncated or padded key).
	pub fn parse(spki: &[u8]) -> Option<Self> {
		let key = spki.strip_prefix(&SPKI_PREFIX[..])?;
		if key.len() != KEY_LEN {
			return None;
		}
		let (ed448, rest) = key.split_first_chunk::<ED448_LEN>()?;
		let ed448 = strict_ed448(ed448)?;
		let (mldsa, x448) = rest.split_at(MLDSA_LEN);
		let mldsa = <&EncodedVerifyingKey<MlDsa44>>::try_from(mldsa).ok()?;
		Some(Self { ed448, mldsa: MlDsaPublic::decode(mldsa), x448: *x448.as_array()? })
	}

	/// The X448 key punch offers to this node are sealed to.
	pub const fn x448(&self) -> &[u8; X448_LEN] {
		&self.x448
	}

	/// Whether `signature` is this key's hybrid signature of `message`:
	/// [`SIG_LEN`] bytes whose halves both verify.
	pub fn verify(&self, message: &[u8], signature: &[u8]) -> bool {
		if signature.len() != SIG_LEN {
			return false;
		}
		let (ed448, mldsa) = signature.split_at(ED448_SIG_LEN);
		let Ok(ed448) = Ed448Signature::try_from(ed448) else {
			return false;
		};
		let Ok(mldsa) = MlDsaSignature::<MlDsa44>::try_from(mldsa) else {
			return false;
		};
		self.ed448.verify_ctx(&ed448, CONTEXT, message).is_ok()
			&& self.mldsa.verify_with_context(message, CONTEXT, &mldsa)
	}
}

/// The Ed448 public key `bytes` encode, when they are strict: a point on
/// the curve, encoded canonically (encoding the point again gives the same
/// bytes; the decoder alone ignores the last byte's 7 reserved bits and
/// takes a y past the field's modulus), not the identity, and in the
/// prime-order subgroup (no small-order component).
fn strict_ed448(bytes: &[u8; ED448_LEN]) -> Option<Ed448Public> {
	use ed448_goldilocks::elliptic_curve::group::{Group as _, GroupEncoding as _};

	let key = Ed448Public::from_bytes(bytes).ok()?;
	let point = key.to_edwards();
	let canonical = point.to_bytes()[..] == bytes[..];
	let prime_order = bool::from(point.is_torsion_free());
	let identity = bool::from(point.is_identity());
	(canonical && prime_order && !identity).then_some(key)
}

/// Whether `spki` is shaped as a hybrid `SubjectPublicKeyInfo`: its
/// algorithm and length (what [`PublicKey::parse`] also checks the Ed448
/// point of).
pub fn is_spki(spki: &[u8]) -> bool {
	spki.len() == SPKI_LEN && spki.starts_with(&SPKI_PREFIX)
}

/// The id of the node whose hybrid `SubjectPublicKeyInfo` is `spki`: its
/// SHA-256.
pub fn id(spki: &[u8]) -> NodeId {
	NodeId::Hybrid(Sha256::digest(spki).into())
}

/// The Ed25519 node that certificate `der` (a hybrid one, of node `node`)
/// names as its alias, when its signature of `node` verifies (strictly).
/// `None` for no alias, a malformed certificate or a bad signature.
pub fn cert_alias(der: &[u8], node: &[u8; 32]) -> Option<NodeId> {
	let alias = alias_extension(der)?;
	let (public, signature) = alias.split_first_chunk::<32>()?;
	let signature = ed25519_dalek::Signature::from_bytes(signature.as_array()?);
	let key = ed25519_dalek::VerifyingKey::from_bytes(public).ok()?;
	let mut message = Vec::with_capacity(ALIAS_MESSAGE.len() + 32);
	message.extend_from_slice(ALIAS_MESSAGE);
	message.extend_from_slice(node);
	key.verify_strict(&message, &signature).ok()?;
	Some(NodeId::Ed25519(*public))
}

/// The alias extension's value in certificate `der`: [`ALIAS_LEN`] bytes in
/// an OCTET STRING. `None` without one, or with more than one.
fn alias_extension(der: &[u8]) -> Option<[u8; ALIAS_LEN]> {
	use yasna::{Tag, models::TaggedDerValue};

	let extensions = yasna::parse_der(der, |r| {
		r.read_sequence(|r| {
			let extensions = r.next().read_sequence(|tbs| {
				// Version (optional), serial, signature, issuer, validity,
				// subject, key; then the optional unique ids and extensions.
				let mut extensions = None;
				while let Some(field) = tbs.read_optional(|r| r.read_tagged_der())? {
					if field.tag() == Tag::context(3) {
						extensions = Some(field);
					}
				}
				Ok(extensions)
			})?;
			r.next().read_der()?;
			r.next().read_der()?;
			Ok(extensions)
		})
	})
	.ok()??;
	let extensions: Vec<(Vec<u8>, Vec<u8>)> =
		yasna::parse_der(TaggedDerValue::value(&extensions), |r| {
			r.collect_sequence_of(|r| {
				r.read_sequence(|r| {
					let id = r.next().read_der()?;
					r.read_default(false, |r| r.read_bool())?;
					let value = r.next().read_bytes()?;
					Ok((id, value))
				})
			})
		})
		.ok()?;
	let mut aliases = extensions.iter().filter(|(id, _)| id[..] == ALIAS_OID[..]);
	let (_, value) = aliases.next()?;
	if aliases.next().is_some() {
		return None;
	}
	let alias = yasna::parse_der(value, |r| r.read_bytes()).ok()?;
	alias.as_array().copied()
}

#[cfg(test)]
mod tests {
	use super::*;

	#[cfg(feature = "server")]
	#[test]
	fn the_spki_and_key_file_have_the_contracted_shape() {
		let key = HybridKey::from_seed(&[7; 32]);
		assert_eq!(key.spki().len(), 1457);
		assert_eq!(key.spki()[..32], SPKI_PREFIX);
		assert!(PublicKey::parse(key.spki()).is_some());
		assert_eq!(key.id(), id(key.spki()));
		let file = key.pkcs8();
		assert_eq!(HybridKey::from_pkcs8(&file).expect("parses").id(), key.id());
		assert!(HybridKey::from_pkcs8(&file[..63]).is_none(), "truncated");
		assert!(HybridKey::from_pkcs8(&[&file[..], &[0]].concat()).is_none(), "padded");
		assert_ne!(HybridKey::from_seed(&[8; 32]).id(), key.id());
	}

	#[test]
	fn a_signature_holds_only_with_both_halves() {
		let key = HybridKey::from_seed(&[7; 32]);
		let public = PublicKey::parse(key.spki()).expect("parses");
		let signature = key.sign(b"message");
		assert_eq!(signature.len(), 2534);
		assert!(public.verify(b"message", &signature));
		assert!(!public.verify(b"messagf", &signature), "another message");
		for at in [3, ED448_SIG_LEN + 3, SIG_LEN - 1] {
			let mut tampered = signature.clone();
			tampered[at] ^= 1;
			assert!(!public.verify(b"message", &tampered), "byte {at} flipped");
		}
		assert!(!public.verify(b"message", &signature[..SIG_LEN - 1]), "truncated");
		let other = PublicKey::parse(HybridKey::from_seed(&[8; 32]).spki()).expect("parses");
		assert!(!other.verify(b"message", &signature), "another key");
	}

	#[test]
	fn only_an_exact_hybrid_spki_parses() {
		let key = HybridKey::from_seed(&[7; 32]);
		let spki = key.spki();
		assert!(PublicKey::parse(&spki[..SPKI_LEN - 1]).is_none(), "truncated");
		assert!(PublicKey::parse(&[&spki[..], &[0]].concat()).is_none(), "padded");
		let mut prefix = *spki;
		prefix[10] ^= 1;
		assert!(PublicKey::parse(&prefix[..]).is_none(), "another algorithm");
		// An Ed448 key that is no point: the first small y off the curve.
		let mut point = *spki;
		point[32..32 + ED448_LEN].fill(0);
		point[32] = (2..=u8::MAX)
			.find(|&y| {
				let mut bytes = [0; ED448_LEN];
				bytes[0] = y;
				Ed448Public::from_bytes(&bytes).is_err()
			})
			.expect("about half of all y are off the curve");
		assert!(PublicKey::parse(&point[..]).is_none(), "no Ed448 point");
	}

	/// Only a strict Ed448 key parses: the decoder alone takes a key with
	/// the last byte's reserved bits set, and a small-order point.
	#[test]
	fn only_a_strict_ed448_key_parses() {
		let key = HybridKey::from_seed(&[7; 32]);
		let ed448 = 32..32 + ED448_LEN;
		let mut reserved = *key.spki();
		reserved[ed448.end - 1] |= 0x01;
		let bytes: &[u8; ED448_LEN] = reserved[ed448.clone()].try_into().expect("57 bytes");
		assert!(Ed448Public::from_bytes(bytes).is_ok(), "the decoder ignores the reserved bits");
		assert!(PublicKey::parse(&reserved[..]).is_none(), "a non-canonical encoding");

		// (0, -1), of order 2: y = p − 1 = 2^448 − 2^224 − 2.
		let mut order_two = [0xff; ED448_LEN];
		order_two[0] = 0xfe;
		order_two[28] = 0xfe;
		order_two[56] = 0;
		let mut small = *key.spki();
		small[ed448].copy_from_slice(&order_two);
		assert!(PublicKey::parse(&small[..]).is_none(), "a small-order point");
	}

	#[cfg(feature = "server")]
	#[test]
	fn a_certificate_parses_and_carries_the_key_and_its_alias() {
		use rustls::{pki_types::CertificateDer, server::ParsedCertificate};

		let key = HybridKey::from_seed(&[7; 32]);
		let legacy = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
		let alias = key.alias(&legacy);
		let der = CertificateDer::from(key.certificate("aiden-node", Some(&alias)));
		let parsed = ParsedCertificate::try_from(&der).expect("webpki parses it");
		assert_eq!(parsed.subject_public_key_info().as_ref(), &key.spki()[..]);
		let NodeId::Hybrid(digest) = key.id() else {
			unreachable!()
		};
		assert_eq!(
			cert_alias(&der, &digest),
			Some(NodeId::Ed25519(legacy.verifying_key().to_bytes())),
			"the alias names the Ed25519 key"
		);

		let plain = key.certificate("aiden-node", None);
		ParsedCertificate::try_from(&CertificateDer::from(&plain[..])).expect("parses");
		assert_eq!(cert_alias(&plain, &digest), None, "no alias");

		// Another hybrid key cannot take the alias over: it signs the id.
		let other = HybridKey::from_seed(&[8; 32]);
		let NodeId::Hybrid(other_digest) = other.id() else {
			unreachable!()
		};
		let stolen = other.certificate("aiden-node", Some(&alias));
		assert_eq!(cert_alias(&stolen, &other_digest), None, "an alias of another key");

		let mut forged = alias;
		forged[40] ^= 1;
		let forged = key.certificate("aiden-node", Some(&forged));
		assert_eq!(cert_alias(&forged, &digest), None, "a bad alias signature");
	}
}
