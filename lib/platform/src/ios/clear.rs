//! Whether a pushed payload may touch a notification: the checks the app
//! makes on what a push says, apart from where the keys and the ledger are
//! kept (`push`).
//!
//! A push comes through a gateway and Apple, neither of which is trusted
//! with more than dropping it. So a payload counts only for an id of its
//! own grant, `<grant>.pane-<digits>` ([`Pushed::owned`]): it can then never
//! name a notification the app posted itself or another host's. And a
//! `clear` withdraws a notification only when it is its sender's
//! ([`Pushed::withdraws`]): its sealed text opens under the grant's key as
//! kind `clear`, and its `seq` is above the last the Notification Service
//! Extension showed for the id, so a `clear` sent again later cannot
//! withdraw a newer notification.
//!
//! The formats are the extension's
//! (`tools/ios/extensions/shared/{KeyStore,Sealed,SeqLedger}.swift`).

use std::collections::HashMap;

use aes_gcm::{
	Aes256Gcm, KeyInit,
	aead::{AeadInOut, inout::InOutBuf},
};
use serde::Deserialize;
use aiden_encoding::base64::{Engine as _, URL_SAFE_NO_PAD};

/// AES-GCM nonce length.
const NONCE_LEN: usize = 12;
/// AES-GCM tag length.
const TAG_LEN: usize = 16;
/// The kind of a payload that withdraws a notification.
const CLEAR: &str = "clear";

/// A pushed payload's `aiden` dictionary (version 1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushed {
	/// The grant it was pushed with.
	pub grant:  String,
	/// The notification it is about.
	pub id:     String,
	/// `needs-you`, `finished`, `failed` or `clear`.
	pub kind:   String,
	/// Its sealed text, base64url.
	pub sealed: String,
}

/// The key store's value.
#[derive(Deserialize)]
struct KeyStore {
	/// The format's version.
	v:    u32,
	/// A key per grant.
	keys: Vec<StoredKey>,
}

/// A grant's key in the key store.
#[derive(Deserialize)]
struct StoredKey {
	/// The grant.
	grant: String,
	/// Its 32-byte key, base64url without padding.
	key:   String,
}

/// The extension's ledger: what it showed.
#[derive(Deserialize)]
struct Ledger {
	/// What it showed per grant.
	grants: HashMap<String, Shown>,
}

/// What the extension showed for one grant.
#[derive(Deserialize)]
struct Shown {
	/// The highest `seq` among the ids it forgot.
	floor: Option<u64>,
	/// The `seq` last shown per notification id.
	shown: HashMap<String, u64>,
}

/// The part of a sealed text's plaintext the app reads.
#[derive(Deserialize)]
struct Plain {
	/// The plaintext's version.
	v:   u32,
	/// Its number among the grant's pushes.
	seq: u64,
}

impl Ledger {
	/// The `seq` a payload for `id` of `grant` must exceed, if any: the last
	/// shown for the id, else the grant's floor.
	fn last(&self, grant: &str, id: &str) -> Option<u64> {
		let grant = self.grants.get(grant)?;
		grant.shown.get(id).copied().or(grant.floor)
	}
}

impl Pushed {
	/// Whether the id is one of the grant's own, `<grant>.pane-<digits>`.
	pub fn owned(&self) -> bool {
		!self.grant.is_empty()
			&& self
				.id
				.strip_prefix(self.grant.as_str())
				.and_then(|rest| rest.strip_prefix(".pane-"))
				.is_some_and(|pane| !pane.is_empty() && pane.bytes().all(|b| b.is_ascii_digit()))
	}

	/// Whether this is a `clear` to act on, given the key store's value
	/// (`keys`) and the extension's stored ledger (`ledger`, `None` when it
	/// has shown nothing yet). A ledger that cannot be read withdraws
	/// nothing: what was shown is then unknown.
	pub fn withdraws(&self, keys: &[u8], ledger: Option<&[u8]>) -> bool {
		if self.kind != CLEAR || !self.owned() {
			return false;
		}
		let Some(seq) = key(keys, &self.grant).and_then(|key| self.seq(&key)) else {
			return false;
		};
		let last = match ledger.map(serde_json::from_slice::<Ledger>) {
			Some(Ok(ledger)) => ledger.last(&self.grant, &self.id),
			Some(Err(_)) => return false,
			None => None,
		};
		last.is_none_or(|last| seq > last)
	}

	/// The `seq` of the sealed text, when it opens under `key` for this
	/// grant, id and kind and is a version 1 plaintext.
	fn seq(&self, key: &[u8; 32]) -> Option<u64> {
		let aad = format!("aiden-push v1\0{}\0{}\0{}", self.grant, self.id, self.kind);
		let sealed = URL_SAFE_NO_PAD.decode(&self.sealed).ok()?;
		let (&nonce, rest) = sealed.split_first_chunk::<NONCE_LEN>()?;
		let (body, &tag) = rest.split_last_chunk::<TAG_LEN>()?;
		let mut plain = vec![0; body.len()];
		let buffer = InOutBuf::new(body, &mut plain).ok()?;
		Aes256Gcm::new(&(*key).into())
			.decrypt_inout_detached(&nonce.into(), aad.as_bytes(), buffer, &tag.into())
			.ok()?;
		let plain: Plain = serde_json::from_slice(&plain).ok()?;
		(plain.v == 1).then_some(plain.seq)
	}
}

/// The key of `grant` in the key store's value `keys`.
fn key(keys: &[u8], grant: &str) -> Option<[u8; 32]> {
	let store: KeyStore = serde_json::from_slice(keys).ok()?;
	if store.v != 1 {
		return None;
	}
	let stored = store.keys.iter().find(|stored| stored.grant == grant)?;
	URL_SAFE_NO_PAD.decode(&stored.key).ok()?.try_into().ok()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The grant of `tools/ios/extensions/tests/sealed-v1.json`.
	const GRANT: &str = "EBESExQVFhcYGRobHB0eHw";
	/// A pane of that grant.
	const ID: &str = "EBESExQVFhcYGRobHB0eHw.pane-12";
	/// The vector's key (bytes 0x00..=0x1f), as the key store holds it.
	const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8";
	/// `{"v":1,"seq":8,…,"title":"","body":"","actions":[]}` sealed by
	/// `CryptoKit` under that key as kind `clear` for [`ID`].
	const CLEAR_8: &str = r"sLGys7S1tre4ubq74ncsidb8l300neaA92Wk4OVIa-gkGbYBbf2ywWqy3jRtJFBOQeSE3MAtwiVEm66XXQx5ojkBc8JhqBhZcPdF3YjKHJgo3gm-YP6YfLwqwFAl5KDdxgtX566mBXoDn5-ooqFZaIaweGhs0qA";
	/// The same with `seq` 18446744073709551615.
	const CLEAR_MAX: &str = r"8PHy8_T19vf4-fr7EiQ1IkYL_lbskoa4tHtagiTXbvYMN3irYWYKlWwC5DYpPDTlNKGLqK9h-kAkCcO5-3AlHBkHZKJw9Aq7KwmD3y0XULRaB2FVC0EfQEuVsCUx5BR4LAeuxptLYMlYtwd16tY-4r6GrdDwmmu2F4CpOJmwq8JpbsipS1z74AA_";
	/// The same with `seq` 8 in a version 2 plaintext.
	const CLEAR_V2: &str = r"4OHi4-Tl5ufo6errT-C_oc_ypgmzZg9sZCTUoaTRGd3Ps_Qsr7JaTToBBKg7jZKGW5_aBFS4x99DeC-jFDO-Ij_ZKqLvm83OhtvvD84Qy_voll4Sl6CB-WjRYmZ70I5VkkTKiD2L4rdSmqO7S27_oDvrGq4qVIc";
	/// `seq` 8 sealed as kind `clear` for [`LOCAL_ID`].
	const CLEAR_LOCAL_ID: &str = r"wMHCw8TFxsfIycrLe2pRRU1JunzrvIyACJTEdC0HwQUN1SaOGfB7OgFNU5TU-eTTUOFnZ607NnaB5kmr_QSxH_D3kSuoB1q5lotePzcOqRHLpBPIG7ciPtZ7PecmMsPAqH4Ht_hzyZTiDTPE9SBfxrc5sXCBDpo";
	/// `seq` 8 sealed as kind `clear` for [`OTHER_GRANT_ID`].
	const CLEAR_OTHER_GRANT_ID: &str = r"0NHS09TV1tfY2drbV4WQTFKW3YMrOlmdzO6rw65-f-9xqoFyALl-pjkDAuW0eBJ4gCQdDUTSTpQBJKgrf30cZbbFiGwAj_YmirO8-rAmOQNT0bNlyuHScF655GIh97E6zHFdfvkLZLhMxY1CkhvE4s1PnU25FI8";
	/// The vector's `sealed`: `seq` 7 as kind `needs-you` for [`ID`].
	const NEEDS_YOU_7: &str = r"oKGio6SlpqeoqaqrnToKD3_6Lp0RAPbxPU3s_BHYeyqjgHtYrz0Wtk-bWSO6GTSLjRhxWTrqZqdxWK_bN3ooLUDqK0xtfH830Bzgko6e6gJAhSZX1JGLfeGtpdbvJ4nGqqXgWNRXafvY7iT66KRNxHGO9vTr4SYR6eSCXwQ1BceqFe9TD7ysx5s4kySrP8IM7GCsNVY6iuJ9JOL0soLwFg_M4KwlO76GlS1lyQYy9eY";
	/// The id of a notification the app posts itself.
	const LOCAL_ID: &str = "pane:12";
	/// A pane of another grant.
	const OTHER_GRANT_ID: &str = "ICEiIyQlJicoKSorLC0uLw.pane-12";

	/// A payload of [`GRANT`].
	fn pushed(id: &str, kind: &str, sealed: &str) -> Pushed {
		Pushed {
			grant:  GRANT.to_owned(),
			id:     id.to_owned(),
			kind:   kind.to_owned(),
			sealed: sealed.to_owned(),
		}
	}

	/// The key store holding `key` for [`GRANT`], as `Host::set_push_keys`
	/// writes it.
	fn keys(key: &str) -> Vec<u8> {
		format!(
			r#"{{"v":1,"keys":[{{"grant":"other","key":"AAAA","host":"x"}},{{"grant":"{GRANT}","key":"{key}","host":"devbox"}}]}}"#
		)
		.into_bytes()
	}

	/// The ledger as the extension's `JSONEncoder` writes it for [`GRANT`]:
	/// `seq` shown for `id`, and `floor` when it forgot ids.
	fn ledger(id: &str, seq: u64, floor: Option<u64>) -> Vec<u8> {
		let floor = floor.map_or_else(String::new, |floor| format!(r#","floor":{floor}"#));
		format!(r#"{{"grants":{{"{GRANT}":{{"shown":{{"{id}":{seq}}}{floor}}}}}}}"#).into_bytes()
	}

	/// Whether the `clear` for [`ID`] sealed as `sealed` withdraws its
	/// notification when the extension's ledger is `ledger`.
	fn withdraws(sealed: &str, ledger: Option<&[u8]>) -> bool {
		pushed(ID, "clear", sealed).withdraws(&keys(KEY), ledger)
	}

	#[test]
	fn clear_that_opens_and_is_newer_withdraws() {
		assert!(withdraws(CLEAR_8, Some(&ledger(ID, 7, None))));
		assert!(withdraws(CLEAR_8, None), "nothing was shown yet");
		assert!(withdraws(CLEAR_8, Some(br#"{"grants":{}}"#)));
		let other_pane = ledger("EBESExQVFhcYGRobHB0eHw.pane-13", 9, None);
		assert!(withdraws(CLEAR_8, Some(&other_pane)), "another id's seq does not count");
		let other_grant = String::from_utf8_lossy(&ledger(ID, 9, Some(9))).replace(GRANT, "other");
		assert!(withdraws(CLEAR_8, Some(other_grant.as_bytes())));
		assert!(withdraws(CLEAR_MAX, Some(&ledger(ID, u64::MAX - 1, None))));
	}

	#[test]
	fn clear_not_above_the_ledger_is_ignored() {
		assert!(!withdraws(CLEAR_8, Some(&ledger(ID, 8, None))), "the same seq");
		assert!(!withdraws(CLEAR_8, Some(&ledger(ID, 9, None))), "a newer one was shown since");
		let forgotten = |floor| ledger("EBESExQVFhcYGRobHB0eHw.pane-13", 90, Some(floor));
		assert!(!withdraws(CLEAR_8, Some(&forgotten(8))), "an id it forgot, at the floor");
		assert!(withdraws(CLEAR_8, Some(&forgotten(7))), "an id it forgot, above the floor");
		assert!(!withdraws(CLEAR_8, Some(b"not a ledger")), "what was shown is unknown");
		assert!(!withdraws(CLEAR_8, Some(b"")));
	}

	#[test]
	fn clear_that_does_not_open_is_ignored() {
		assert!(!withdraws("", None), "nothing sealed");
		assert!(!withdraws(NEEDS_YOU_7, None), "sealed as another kind");
		assert!(!withdraws(&CLEAR_8[..CLEAR_8.len() - 4], None), "cut short");
		assert!(!withdraws(&CLEAR_8.replacen('s', "t", 1), None), "another nonce");
		assert!(!withdraws(CLEAR_V2, None), "another plaintext version");
		assert!(!withdraws(CLEAR_LOCAL_ID, None), "sealed for another id");
		let clear = pushed(ID, "clear", CLEAR_8);
		assert!(!clear.withdraws(&keys(&KEY.replacen('w', "x", 1)), None), "another key");
		assert!(!clear.withdraws(&keys("AAECAwQF"), None), "a key that is not 32 bytes");
		assert!(!clear.withdraws(br#"{"v":1,"keys":[]}"#, None), "no key for the grant");
		let other_version = String::from_utf8_lossy(&keys(KEY)).replacen(r#""v":1"#, r#""v":2"#, 1);
		assert!(!clear.withdraws(other_version.as_bytes(), None), "another key store version");
		assert!(!clear.withdraws(b"", None), "no key store");
	}

	#[test]
	fn other_kinds_withdraw_nothing() {
		let keys = keys(KEY);
		assert!(!pushed(ID, "needs-you", NEEDS_YOU_7).withdraws(&keys, None));
		assert!(!pushed(ID, "needs-you", CLEAR_8).withdraws(&keys, None));
		assert!(!pushed(ID, "finished", CLEAR_8).withdraws(&keys, None));
	}

	#[test]
	fn clear_for_an_id_outside_its_grant_is_ignored() {
		let keys = keys(KEY);
		let local = pushed(LOCAL_ID, "clear", CLEAR_LOCAL_ID);
		assert!(!local.withdraws(&keys, None), "a notification the app posted itself");
		let other = pushed(OTHER_GRANT_ID, "clear", CLEAR_OTHER_GRANT_ID);
		assert!(!other.withdraws(&keys, None), "another grant's pane");
	}

	#[test]
	fn ids_belong_to_their_grant() {
		let owned = |id: &str| pushed(id, "clear", "").owned();
		assert!(owned(ID));
		assert!(owned("EBESExQVFhcYGRobHB0eHw.pane-0"));
		assert!(owned("EBESExQVFhcYGRobHB0eHw.pane-18446744073709551616"));
		for id in [
			"",
			LOCAL_ID,
			OTHER_GRANT_ID,
			"pane-12",
			".pane-12",
			"EBESExQVFhcYGRobHB0eHw",
			"EBESExQVFhcYGRobHB0eHw.pane-",
			"EBESExQVFhcYGRobHB0eHw.pane-12 ",
			"EBESExQVFhcYGRobHB0eHw.pane-1x",
			"EBESExQVFhcYGRobHB0eHw.pane--1",
			"EBESExQVFhcYGRobHB0eHw.pane-١٢",
			"EBESExQVFhcYGRobHB0eHw:pane-12",
			"EBESExQVFhcYGRobHB0eHwx.pane-12",
			"xEBESExQVFhcYGRobHB0eHw.pane-12",
		] {
			assert!(!owned(id), "{id:?}");
		}
		let no_grant = Pushed { grant: String::new(), ..pushed(".pane-12", "clear", "") };
		assert!(!no_grant.owned());
	}
}
