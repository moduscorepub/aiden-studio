//! Gitignore-style wildcard matching (git's `wildmatch` with
//! `WM_PATHNAME`), for the static lint.

/// Whether `pat` matches all of `path` (`/`-separated): `*` and `?` stop
/// at `/`, `**` as a whole path part spans folders, `[…]` classes, `\`
/// escapes.
pub(super) fn matches(pat: &[u8], path: &[u8]) -> bool {
	let (mut p, mut t) = (0, 0);
	while p < pat.len() {
		match pat[p] {
			b'\\' if p + 1 < pat.len() => {
				if path.get(t) != Some(&pat[p + 1]) {
					return false;
				}
				p += 2;
				t += 1;
			},
			b'?' => {
				if path.get(t).is_none_or(|&c| c == b'/') {
					return false;
				}
				p += 1;
				t += 1;
			},
			b'*' => {
				let start = p;
				while p < pat.len() && pat[p] == b'*' {
					p += 1;
				}
				let whole = p - start == 2
					&& (start == 0 || pat[start - 1] == b'/')
					&& (p == pat.len() || pat[p] == b'/');
				if whole {
					if p == pat.len() {
						return true;
					}
					// `**/`: zero or more folders.
					let rest = &pat[p + 1..];
					let mut k = t;
					loop {
						if matches(rest, &path[k..]) {
							return true;
						}
						match path[k..].iter().position(|&c| c == b'/') {
							Some(j) => k += j + 1,
							None => return false,
						}
					}
				}
				let rest = &pat[p..];
				let mut k = t;
				loop {
					if matches(rest, &path[k..]) {
						return true;
					}
					if k >= path.len() || path[k] == b'/' {
						return false;
					}
					k += 1;
				}
			},
			b'[' => match class(pat, p, path.get(t).copied()) {
				Some((true, next)) => {
					p = next;
					t += 1;
				},
				Some((false, _)) => return false,
				None => {
					if path.get(t) != Some(&b'[') {
						return false;
					}
					p += 1;
					t += 1;
				},
			},
			c => {
				if path.get(t) != Some(&c) {
					return false;
				}
				p += 1;
				t += 1;
			},
		}
	}
	t == path.len()
}

/// The class opening at `pat[at]` against `c`: whether it matches and the
/// byte after its `]` (`None`: unterminated, so a literal `[`).
fn class(pat: &[u8], at: usize, c: Option<u8>) -> Option<(bool, usize)> {
	let mut p = at + 1;
	let negated = matches!(pat.get(p), Some(b'!' | b'^'));
	if negated {
		p += 1;
	}
	let mut hit = false;
	let mut first = true;
	loop {
		let mut lo = *pat.get(p)?;
		if lo == b']' && !first {
			break;
		}
		first = false;
		if lo == b'\\' {
			p += 1;
			lo = *pat.get(p)?;
		}
		p += 1;
		let mut hi = lo;
		if pat.get(p) == Some(&b'-') && pat.get(p + 1).is_some_and(|&b| b != b']') {
			hi = pat[p + 1];
			if hi == b'\\' {
				hi = *pat.get(p + 2)?;
				p += 1;
			}
			p += 2;
		}
		if c.is_some_and(|c| (lo..=hi).contains(&c)) {
			hit = true;
		}
	}
	let ok = c.is_some_and(|c| c != b'/') && hit != negated;
	Some((ok, p + 1))
}
