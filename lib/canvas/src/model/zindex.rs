//! Fractional paint-order keys.
//!
//! The npm `fractional-indexing` algorithm both earlier engines used
//! (base 62, `a0`-style keys): a variable-length integer part whose length
//! the head character encodes, then an optional fraction that never ends in
//! the zero digit. Appending on top only increments the integer part, so a
//! board where every new shape lands on top keeps keys short.

use serde::{Deserialize, Deserializer, Serialize, de::Error as _};

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = DIGITS.len();
const ZERO: u8 = DIGITS[0];
const TOP: u8 = DIGITS[BASE - 1];
/// The smallest integer part, `"A"` and 26 zeros.
///
/// Nothing sorts before it without a fraction, so it is not a key itself.
const MIN_INTEGER: &str = "A00000000000000000000000000";

/// A shape's position among its siblings.
///
/// A base-62 fractional index (`"a0"`, `"a0V"`, `"a1"`, …) compared as a
/// byte string, so a key fits between any two others without renumbering —
/// what lets replicas insert concurrently. Equal keys tie-break on
/// [`super::Id`].
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct ZIndex(String);

impl ZIndex {
	/// The key of a first shape among empty siblings (`"a0"`).
	#[must_use]
	pub fn first() -> Self {
		Self(String::from("a0"))
	}

	/// The key's text.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}

	/// `text` as a key; `None` unless it is a well-formed fractional index
	/// (a complete integer part of base-62 digits, a fraction not ending in
	/// the zero digit).
	#[must_use]
	pub fn parse(text: &str) -> Option<Self> {
		valid(text).then(|| Self(text.to_owned()))
	}

	/// A key sorting strictly between `lo` and `hi` (`None`: open below or
	/// above). When `lo >= hi` (siblings whose keys collided) the result
	/// sorts after `lo` instead, so this never fails.
	#[must_use]
	pub fn between(lo: Option<&Self>, hi: Option<&Self>) -> Self {
		let hi = match (lo, hi) {
			(Some(lo), Some(hi)) if lo >= hi => None,
			_ => hi,
		};
		Self(key_between(lo.map(Self::as_str), hi.map(Self::as_str)))
	}

	/// `n` ascending keys strictly between `lo` and `hi`, spread evenly
	/// through the gap (bisecting it, so a bounded gap grows keys only
	/// logarithmically in `n`). `lo >= hi` is treated as in
	/// [`ZIndex::between`].
	#[must_use]
	pub fn n_between(lo: Option<&Self>, hi: Option<&Self>, n: usize) -> Vec<Self> {
		let hi = match (lo, hi) {
			(Some(lo), Some(hi)) if lo >= hi => None,
			_ => hi,
		};
		let mut out = Vec::with_capacity(n);
		n_keys(lo.map(Self::as_str), hi.map(Self::as_str), n, &mut out);
		out.into_iter().map(Self).collect()
	}
}

impl<'de> Deserialize<'de> for ZIndex {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
		Self::parse(&text).ok_or_else(|| {
			D::Error::custom(aiden_i18n::tr!("error.paint_order", text = format!("{text:?}")))
		})
	}
}

fn digit(c: u8) -> Option<usize> {
	match c {
		b'0'..=b'9' => Some(usize::from(c - b'0')),
		b'A'..=b'Z' => Some(usize::from(c - b'A') + 10),
		b'a'..=b'z' => Some(usize::from(c - b'a') + 36),
		_ => None,
	}
}

/// The length (head included) of the integer part head `head` declares.
fn integer_len(head: u8) -> Option<usize> {
	match head {
		b'a'..=b'z' => Some(usize::from(head - b'a') + 2),
		b'A'..=b'Z' => Some(usize::from(b'Z' - head) + 2),
		_ => None,
	}
}

fn valid(key: &str) -> bool {
	let bytes = key.as_bytes();
	let Some(len) = bytes.first().copied().and_then(integer_len) else {
		return false;
	};
	len <= bytes.len()
		&& bytes[1..].iter().all(|&c| digit(c).is_some())
		&& key != MIN_INTEGER
		&& (bytes.len() == len || bytes.last() != Some(&ZERO))
}

/// The integer part of a valid key.
fn integer(key: &str) -> &str {
	&key[..integer_len(key.as_bytes()[0]).unwrap_or(2)]
}

/// `x + 1` in the integer encoding; `None` past the largest.
fn increment(x: &str) -> Option<String> {
	let mut out = x.as_bytes().to_vec();
	for d in out[1..].iter_mut().rev() {
		let v = digit(*d).unwrap_or(0) + 1;
		if v < BASE {
			*d = DIGITS[v];
			return Some(ascii(out));
		}
		*d = ZERO;
	}
	match out[0] {
		b'Z' => Some(String::from("a0")),
		b'z' => None,
		head => {
			out[0] = head + 1;
			if out[0] > b'a' {
				out.push(ZERO);
			} else {
				out.pop();
			}
			Some(ascii(out))
		},
	}
}

/// `x - 1` in the integer encoding; `None` below the smallest.
fn decrement(x: &str) -> Option<String> {
	let mut out = x.as_bytes().to_vec();
	for d in out[1..].iter_mut().rev() {
		let v = digit(*d).unwrap_or(0);
		if v > 0 {
			*d = DIGITS[v - 1];
			return Some(ascii(out));
		}
		*d = TOP;
	}
	match out[0] {
		b'a' => Some(format!("Z{}", TOP as char)),
		b'A' => None,
		head => {
			out[0] = head - 1;
			if out[0] < b'Z' {
				out.push(TOP);
			} else {
				out.pop();
			}
			Some(ascii(out))
		},
	}
}

fn ascii(bytes: Vec<u8>) -> String {
	String::from_utf8(bytes).expect("base-62 digits are ASCII")
}

/// A fraction strictly between fractions `a` and `b` (`None`: 1), never
/// ending in the zero digit. Requires `a < b`, neither ending in zero.
fn midpoint(a: &[u8], b: Option<&[u8]>, out: &mut Vec<u8>) {
	let (mut a, mut b) = (a, b);
	loop {
		if let Some(bb) = b {
			let n = bb
				.iter()
				.zip(a.iter().copied().chain(std::iter::repeat(ZERO)))
				.take_while(|(x, y)| *x == y)
				.count();
			out.extend_from_slice(&bb[..n]);
			a = a.get(n..).unwrap_or(&[]);
			b = Some(&bb[n..]);
		}
		let da = a.first().and_then(|&c| digit(c)).unwrap_or(0);
		let db = b
			.and_then(|b| b.first())
			.and_then(|&c| digit(c))
			.unwrap_or(BASE);
		if db > da + 1 {
			// `Math.round` of the mean: half rounds up.
			out.push(DIGITS[(da + db).div_ceil(2)]);
			return;
		}
		if let Some(bb) = b
			&& bb.len() > 1
		{
			out.push(bb[0]);
			return;
		}
		out.push(DIGITS[da]);
		a = a.get(1..).unwrap_or(&[]);
		b = None;
	}
}

/// `fractional-indexing`'s `generateKeyBetween` for valid keys `a < b`.
fn key_between(a: Option<&str>, b: Option<&str>) -> String {
	let with_fraction = |int: &str, fa: &[u8], fb: Option<&[u8]>| {
		let mut out = int.as_bytes().to_vec();
		midpoint(fa, fb, &mut out);
		ascii(out)
	};
	match (a, b) {
		(None, None) => String::from("a0"),
		(None, Some(b)) => {
			let ib = integer(b);
			let fb = &b.as_bytes()[ib.len()..];
			if ib == MIN_INTEGER {
				return with_fraction(ib, &[], Some(fb));
			}
			if ib < b {
				return ib.to_owned();
			}
			match decrement(ib) {
				// The smallest integer is not a key alone: take the top half
				// of the fractions under it, all below `ib`.
				Some(i) if i == MIN_INTEGER => with_fraction(&i, &[], None),
				Some(i) => i,
				None => with_fraction(ib, &[], Some(fb)),
			}
		},
		(Some(a), None) => {
			let ia = integer(a);
			let fa = &a.as_bytes()[ia.len()..];
			increment(ia).unwrap_or_else(|| with_fraction(ia, fa, None))
		},
		(Some(a), Some(b)) => {
			let (ia, ib) = (integer(a), integer(b));
			let (fa, fb) = (&a.as_bytes()[ia.len()..], &b.as_bytes()[ib.len()..]);
			if ia == ib {
				return with_fraction(ia, fa, Some(fb));
			}
			match increment(ia) {
				Some(i) if i.as_str() < b => i,
				_ => with_fraction(ia, fa, None),
			}
		},
	}
}

/// `fractional-indexing`'s `generateNKeysBetween`, appending to `out`.
fn n_keys(a: Option<&str>, b: Option<&str>, n: usize, out: &mut Vec<String>) {
	match n {
		0 => {},
		1 => out.push(key_between(a, b)),
		_ if b.is_none() => {
			let mut c = key_between(a, None);
			for _ in 1..n {
				let next = key_between(Some(&c), None);
				out.push(std::mem::replace(&mut c, next));
			}
			out.push(c);
		},
		_ if a.is_none() => {
			let start = out.len();
			let mut c = key_between(None, b);
			for _ in 1..n {
				let next = key_between(None, Some(&c));
				out.push(std::mem::replace(&mut c, next));
			}
			out.push(c);
			out[start..].reverse();
		},
		_ => {
			let mid = n / 2;
			let c = key_between(a, b);
			n_keys(a, Some(&c), mid, out);
			let c = out.push_mut(c).clone();
			n_keys(Some(&c), b, n - mid - 1, out);
		},
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn key(text: &str) -> ZIndex {
		ZIndex::parse(text).unwrap()
	}

	fn between(lo: &str, hi: &str) -> String {
		let (lo, hi) = (key(lo), key(hi));
		ZIndex::between(Some(&lo), Some(&hi)).0
	}

	#[test]
	fn matches_fractional_indexing_reference_values() {
		// Values from the npm package's test table.
		assert_eq!(ZIndex::between(None, None).0, "a0");
		assert_eq!(ZIndex::between(None, Some(&key("a0"))).0, "Zz");
		assert_eq!(ZIndex::between(Some(&key("a0")), None).0, "a1");
		assert_eq!(ZIndex::between(Some(&key("a1")), None).0, "a2");
		assert_eq!(ZIndex::between(Some(&key("az")), None).0, "b00");
		assert_eq!(ZIndex::between(Some(&key("Zz")), None).0, "a0");
		assert_eq!(ZIndex::between(None, Some(&key("a0V"))).0, "a0");
		assert_eq!(ZIndex::between(None, Some(&key("b00"))).0, "az");
		assert_eq!(between("a0", "a1"), "a0V");
		assert_eq!(between("a1", "a2"), "a1V");
		assert_eq!(between("a0V", "a1"), "a0l");
		assert_eq!(between("Zz", "a0"), "ZzV");
		assert_eq!(between("Zz", "a1"), "a0");
		assert_eq!(between("a0", "a0V"), "a0G");
		assert_eq!(between("a0", "a0G"), "a08");
		assert_eq!(between("b125", "b129"), "b127");
		assert_eq!(between("a0", "a1V"), "a1");
		assert_eq!(between("Zz", "a01"), "a0");
		assert_eq!(ZIndex::between(None, Some(&key("a0V"))).0, "a0");
		assert_eq!(ZIndex::between(Some(&key("b999")), None).0, "b9A");
		assert_eq!(
			ZIndex::between(None, Some(&key("A00000000000000000000000000V"))).0,
			"A00000000000000000000000000G"
		);
		let n: Vec<_> = ZIndex::n_between(Some(&key("a0")), Some(&key("a1")), 7)
			.into_iter()
			.map(|k| k.0)
			.collect();
		assert_eq!(n, ["a08", "a0G", "a0O", "a0V", "a0d", "a0l", "a0t"]);
		let n: Vec<_> = ZIndex::n_between(None, Some(&key("a0")), 3)
			.into_iter()
			.map(|k| k.0)
			.collect();
		assert_eq!(n, ["Zx", "Zy", "Zz"]);
		assert_eq!(
			ZIndex::between(Some(&key("zzzzzzzzzzzzzzzzzzzzzzzzzzz")), None).0,
			"zzzzzzzzzzzzzzzzzzzzzzzzzzzV"
		);
	}

	#[test]
	fn between_stays_strictly_ordered_under_bisection() {
		let lo = ZIndex::first();
		let hi = ZIndex::between(Some(&lo), None);
		let (mut a, mut b) = (lo.clone(), hi.clone());
		for i in 0..200 {
			let mid = ZIndex::between(Some(&a), Some(&b));
			assert!(a < mid && mid < b, "{a:?} < {mid:?} < {b:?}");
			assert!(valid(mid.as_str()) && !mid.as_str().ends_with('0'), "{mid:?}");
			if i % 2 == 0 { a = mid } else { b = mid }
		}
		let mut top = lo;
		for _ in 0..64 {
			let mid = ZIndex::between(Some(&top), Some(&hi));
			assert!(top < mid && mid < hi);
			top = mid;
		}
	}

	#[test]
	fn appends_and_prepends_stay_short() {
		let mut last = ZIndex::first();
		let mut first = ZIndex::first();
		for _ in 0..1000 {
			let next = ZIndex::between(Some(&last), None);
			assert!(next > last);
			last = next;
			let prev = ZIndex::between(None, Some(&first));
			assert!(prev < first);
			first = prev;
		}
		// The npm package gives "bF8" and "Yks".
		assert_eq!((last.as_str(), first.as_str()), ("bF8", "Yks"));
	}

	#[test]
	fn colliding_bounds_still_give_a_key_after_lo() {
		let a = key("a5");
		for hi in [key("a5"), key("a1")] {
			let k = ZIndex::between(Some(&a), Some(&hi));
			assert!(k > a, "{k:?}");
		}
		let ks = ZIndex::n_between(Some(&a), Some(&key("a1")), 3);
		assert!(ks.is_sorted_by(|a, b| a < b) && ks[0] > a);
	}

	#[test]
	fn n_between_is_ascending_and_inside_the_gap() {
		let (lo, hi) = (key("a0"), key("a1"));
		for (l, h) in [(Some(&lo), Some(&hi)), (None, Some(&lo)), (Some(&hi), None), (None, None)] {
			for n in [0, 1, 2, 7, 100] {
				let ks = ZIndex::n_between(l, h, n);
				assert_eq!(ks.len(), n);
				assert!(ks.is_sorted_by(|a, b| a < b));
				assert!(
					ks.iter()
						.all(|k| l.is_none_or(|l| k > l) && h.is_none_or(|h| k < h))
				);
				assert!(ks.iter().all(|k| valid(k.as_str())));
			}
		}
		// Bisection: 100 keys in one gap stay a few digits long.
		let ks = ZIndex::n_between(Some(&lo), Some(&hi), 100);
		assert!(ks.iter().all(|k| k.as_str().len() <= 5), "{ks:?}");
	}

	#[test]
	fn keys_below_the_second_smallest_integer_stay_valid() {
		let second = key("A00000000000000000000000001");
		let below = ZIndex::between(None, Some(&second));
		assert!(below < second, "{below:?}");
		assert!(ZIndex::parse(below.as_str()).is_some(), "{below:?} is a key");
		let lower = ZIndex::n_between(None, Some(&second), 3);
		assert!(lower.is_sorted_by(|a, b| a < b) && lower[2] < second);
		assert!(lower.iter().all(|k| ZIndex::parse(k.as_str()).is_some()), "{lower:?}");
	}

	#[test]
	fn malformed_keys_are_refused() {
		for bad in ["", "a", "b0", "a00", "a0 ", "a0-", "!0", "A00000000000000000000000000", "é0"] {
			assert!(ZIndex::parse(bad).is_none(), "{bad:?}");
			let json = serde_json::to_string(bad).unwrap();
			assert!(serde_json::from_str::<ZIndex>(&json).is_err(), "{bad:?}");
		}
		for good in ["a0", "Zz", "a0V", "b00", "b001", "zzzzzzzzzzzzzzzzzzzzzzzzzzz"] {
			let parsed: ZIndex = serde_json::from_str(&serde_json::to_string(good).unwrap()).unwrap();
			assert_eq!(parsed.as_str(), good);
		}
	}
}
