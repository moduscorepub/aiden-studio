//! `*`/`?` globs: lens `match` patterns (case-sensitive) and block `files`
//! patterns (ASCII case-insensitive).

/// Whether `pattern` matches all of `text`: `*` is any run of characters
/// (including none), `?` exactly one character, anything else itself.
#[must_use]
pub fn matches(pattern: &str, text: &str) -> bool {
	glob(pattern, text, |a, b| a == b)
}

/// [`matches`] comparing ASCII letters case-insensitively.
#[must_use]
pub fn matches_ignore_case(pattern: &str, text: &str) -> bool {
	glob(pattern, text, |a, b| a.eq_ignore_ascii_case(&b))
}

/// Iterative wildcard match with single-star backtracking (linear in
/// practice, never exponential).
fn glob(pattern: &str, text: &str, eq: impl Fn(char, char) -> bool) -> bool {
	let p: Vec<char> = pattern.chars().collect();
	let t: Vec<char> = text.chars().collect();
	let (mut pi, mut ti) = (0, 0);
	let mut star: Option<(usize, usize)> = None;
	while ti < t.len() {
		match p.get(pi) {
			Some('*') => {
				star = Some((pi, ti));
				pi += 1;
			},
			Some(&c) if c == '?' || eq(c, t[ti]) => {
				pi += 1;
				ti += 1;
			},
			_ => match star {
				Some((sp, st)) => {
					pi = sp + 1;
					ti = st + 1;
					star = Some((sp, st + 1));
				},
				None => return false,
			},
		}
	}
	p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn table() {
		let cases: &[(&str, &str, bool, bool)] = &[
			// pattern, text, case-sensitive, ignore-case
			("", "", true, true),
			("", "a", false, false),
			("*", "", true, true),
			("*", "anything at all", true, true),
			("kubectl get *", "kubectl get pods", true, true),
			("kubectl get *", "kubectl get", false, false),
			("kubectl get *", "kubectl get ", true, true),
			("k get *", "kubectl get pods", false, false),
			("*.yaml", "deploy.yaml", true, true),
			("*.yaml", "deploy.YAML", false, true),
			("*.yaml", "deploy.yml", false, false),
			("?.txt", "a.txt", true, true),
			("?.txt", "ab.txt", false, false),
			("a*b*c", "aXXbYYc", true, true),
			("a*b*c", "aXXbYY", false, false),
			("a**", "a", true, true),
			("*a", "bba", true, true),
			("ñ?", "ñé", true, true),
			("Makefile", "makefile", false, true),
		];
		for &(pattern, text, sensitive, insensitive) in cases {
			assert_eq!(matches(pattern, text), sensitive, "{pattern:?} vs {text:?}");
			assert_eq!(
				matches_ignore_case(pattern, text),
				insensitive,
				"{pattern:?} vs {text:?} (ignore case)"
			);
		}
	}
}
