//! What the recipe list shows and runs, apart from the DOM: the sections a
//! justfile's recipes fall into, the arguments a run passes, where an
//! import points.

use std::path::{Path, PathBuf};

use aiden_deps::just::{Import, Justfile, Param, Recipe};

/// The recipes listed, by index into [`Justfile::recipes`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
	/// Public recipes by `[group]`: ungrouped first (`None`), then the
	/// groups in file order. A recipe in several groups is in each.
	pub groups:  Vec<(Option<String>, Vec<usize>)>,
	/// Private recipes (`_name`, `[private]`), folded under one row.
	pub private: Vec<usize>,
}

impl Layout {
	/// Lists `file`'s recipes matching `query` (by name, alias or doc,
	/// ignoring case; empty: all).
	pub fn of(file: &Justfile, query: &str) -> Self {
		let query = query.trim().to_lowercase();
		let hit = |r: &Recipe| {
			query.is_empty()
				|| r.name.to_lowercase().contains(&query)
				|| r.aliases.iter().any(|a| a.to_lowercase().contains(&query))
				|| r
					.doc
					.as_deref()
					.is_some_and(|d| d.to_lowercase().contains(&query))
		};
		let mut out = Self::default();
		let mut ungrouped = Vec::new();
		for (i, r) in file.recipes.iter().enumerate().filter(|(_, r)| hit(r)) {
			if r.private() {
				out.private.push(i);
				continue;
			}
			let groups = r.groups();
			if groups.is_empty() {
				ungrouped.push(i);
			}
			for g in groups {
				match out
					.groups
					.iter_mut()
					.find(|(name, _)| name.as_deref() == Some(g))
				{
					Some((_, list)) => list.push(i),
					None => out.groups.push((Some(g.to_owned()), vec![i])),
				}
			}
		}
		if !ungrouped.is_empty() {
			out.groups.insert(0, (None, ungrouped));
		}
		out
	}

	/// Whether nothing is listed.
	pub const fn is_empty(&self) -> bool {
		self.groups.is_empty() && self.private.is_empty()
	}

	/// The recipes in the order ↑↓ visit them (each once), the private ones
	/// when `private` is unfolded.
	pub fn order(&self, private: bool) -> Vec<usize> {
		let mut out: Vec<usize> = Vec::new();
		for (_, list) in &self.groups {
			for &i in list {
				if !out.contains(&i) {
					out.push(i);
				}
			}
		}
		if private {
			out.extend(&self.private);
		}
		out
	}
}

/// What a run of a recipe asks first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Asks {
	/// Its parameters (some have no default).
	pub args:    bool,
	/// Its `[confirm]` question.
	pub confirm: bool,
}

impl Asks {
	/// What running `recipe` asks first.
	pub fn of(recipe: &Recipe) -> Self {
		Self { args: recipe.needs_args(), confirm: recipe.confirm().is_some() }
	}

	/// Whether it runs at once.
	pub const fn nothing(self) -> bool {
		!self.args && !self.confirm
	}
}

/// What parameter `p`'s field starts with: its default when that is a
/// string literal.
pub fn prefill(p: &Param) -> String {
	p.default_value().unwrap_or_default()
}

/// The arguments the fields `values` (one per parameter of `params`) pass:
/// up to the last filled field; an empty field before it passes its
/// literal default. `Err(i)`: field `i` needs a value (a required
/// parameter, or an expression default the run can't skip).
pub fn args_for(params: &[Param], values: &[String]) -> Result<Vec<String>, usize> {
	let filled = |i: usize| values.get(i).is_some_and(|v| !v.trim().is_empty());
	if let Some(i) = params
		.iter()
		.enumerate()
		.position(|(i, p)| p.required() && !filled(i))
	{
		return Err(i);
	}
	let Some(last) = (0..params.len()).rev().find(|&i| filled(i)) else {
		return Ok(Vec::new());
	};
	let mut out = Vec::new();
	for (i, p) in params.iter().enumerate().take(last + 1) {
		let value = values.get(i).map_or("", String::as_str);
		if value.trim().is_empty() {
			// A variadic parameter is last: it is filled here.
			out.push(p.default_value().ok_or(i)?);
		} else if p.variadic.is_some() {
			out.extend(words(value));
		} else {
			out.push(value.to_owned());
		}
	}
	Ok(out)
}

/// Splits a variadic field into arguments as a shell would: blanks
/// separate, quotes group (`a 'b c'` → `a`, `b c`), `\` escapes.
pub fn words(s: &str) -> Vec<String> {
	let mut out = Vec::new();
	let mut word = String::new();
	let mut started = false;
	let mut chars = s.chars();
	while let Some(c) = chars.next() {
		match c {
			c if c.is_whitespace() => {
				if started {
					out.push(std::mem::take(&mut word));
					started = false;
				}
			},
			'\'' | '"' => {
				started = true;
				for d in chars.by_ref() {
					if d == c {
						break;
					}
					word.push(d);
				}
			},
			'\\' => {
				started = true;
				if let Some(d) = chars.next() {
					word.push(d);
				}
			},
			c => {
				started = true;
				word.push(c);
			},
		}
	}
	if started {
		out.push(word);
	}
	out
}

/// The file `import` points at from the justfile in `dir`: an import's
/// path, a module's path (a folder: its `mod.just` or justfile), else
/// `name.just`, `name/mod.just`, `name/justfile`, `name/.justfile` — the
/// first that exists.
pub fn resolve(dir: &Path, import: &Import) -> Option<PathBuf> {
	let home = |p: &str| match p.strip_prefix("~/") {
		Some(rest) => std::env::var_os("HOME").map(|h| PathBuf::from(h).join(rest)),
		None => Some(dir.join(p)),
	};
	let in_folder = |folder: PathBuf| {
		["mod.just", "justfile", "Justfile", ".justfile"]
			.into_iter()
			.map(|f| folder.join(f))
			.find(|p| p.is_file())
	};
	match (&import.module, &import.path) {
		(_, Some(path)) => {
			let p = home(path)?;
			if p.is_dir() {
				in_folder(p)
			} else {
				p.is_file().then_some(p)
			}
		},
		(Some(name), None) => {
			let file = dir.join(format!("{name}.just"));
			if file.is_file() {
				Some(file)
			} else {
				in_folder(dir.join(name))
			}
		},
		(None, None) => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn file(text: &str) -> Justfile {
		Justfile::parse(text)
	}

	fn params(header: &str) -> Vec<Param> {
		file(&format!("{header}:\n")).recipes.remove(0).params
	}

	fn s(v: &[&str]) -> Vec<String> {
		v.iter().map(|&x| x.to_owned()).collect()
	}

	#[test]
	fn groups_ungrouped_first_and_folds_private() {
		let f = file(concat!(
			"[group('b')]\nz:\nplain:\n",
			"[group('a')]\n[group('b')]\nboth:\n_hidden:\n",
			"[private]\n[group('a')]\nsecret:\n",
			"[group('a')]\nlast:\nalias q := plain\n",
		));
		let l = Layout::of(&f, "");
		let names = |list: &[usize]| {
			list
				.iter()
				.map(|&i| f.recipes[i].name.as_str())
				.collect::<Vec<_>>()
		};
		let groups: Vec<_> = l
			.groups
			.iter()
			.map(|(g, list)| (g.as_deref(), names(list)))
			.collect();
		assert_eq!(groups, [
			(None, vec!["plain"]),
			(Some("b"), vec!["z", "both"]),
			(Some("a"), vec!["both", "last"])
		]);
		assert_eq!(names(&l.private), ["_hidden", "secret"]);
		assert_eq!(names(&l.order(false)), ["plain", "z", "both", "last"]);
		assert_eq!(names(&l.order(true)), ["plain", "z", "both", "last", "_hidden", "secret"]);
	}

	#[test]
	fn filters_by_name_alias_and_doc() {
		let f = file("# Builds the APP.\nbuild:\ntest:\n# Ships.\n_release:\nalias tst := test\n");
		let names = |q: &str| {
			let l = Layout::of(&f, q);
			l.order(true)
				.into_iter()
				.map(|i| f.recipes[i].name.clone())
				.collect::<Vec<_>>()
		};
		assert_eq!(names("app"), ["build"]);
		assert_eq!(names("TST"), ["test"]);
		assert_eq!(names("REL"), ["_release"]);
		assert_eq!(names("ship"), ["_release"]);
		assert!(Layout::of(&f, "nothing").is_empty());
	}

	#[test]
	fn asks_for_required_arguments_and_confirmation() {
		let f = file("a x='1':\nb x:\nc +f:\nd *f:\n[confirm]\ne:\n[confirm('Sure?')]\nf v:\n");
		let asks: Vec<_> = f.recipes.iter().map(Asks::of).collect();
		assert!(asks[0].nothing());
		assert_eq!(asks[1], Asks { args: true, confirm: false });
		assert!(asks[2].args);
		assert!(asks[3].nothing());
		assert_eq!(asks[4], Asks { args: false, confirm: true });
		assert_eq!(asks[5], Asks { args: true, confirm: true });
	}

	#[test]
	fn passes_arguments_up_to_the_last_filled_field() {
		let p = params("r version target='release' extra=EXTRA");
		assert_eq!(prefill(&p[0]), "");
		assert_eq!(prefill(&p[1]), "release");
		assert_eq!(prefill(&p[2]), "");
		assert_eq!(args_for(&p, &s(&["", "release", ""])), Err(0));
		assert_eq!(args_for(&p, &s(&["1.2", "release", ""])), Ok(s(&["1.2", "release"])));
		// A cleared literal default before a filled field passes the default.
		assert_eq!(args_for(&p, &s(&["1.2", "", "x"])), Ok(s(&["1.2", "release", "x"])));
		// An expression default can't be skipped.
		let q = params("r a=env('A') b='b'");
		assert_eq!(args_for(&q, &s(&["", "c"])), Err(0));
		assert_eq!(args_for(&q, &s(&["", ""])), Ok(vec![]));
		assert_eq!(args_for(&q, &s(&["", "b"])), Err(0));
	}

	#[test]
	fn splits_variadic_fields_into_words() {
		let p = params("r name +files");
		assert_eq!(args_for(&p, &s(&["n", "a 'b c' d\\ e"])), Ok(s(&["n", "a", "b c", "d e"])));
		assert_eq!(args_for(&p, &s(&["n", "  "])), Err(1));
		let star = params("r *rest");
		assert_eq!(args_for(&star, &s(&[""])), Ok(vec![]));
		assert_eq!(args_for(&star, &s(&["\"\" x"])), Ok(s(&["", "x"])));
		assert_eq!(words("  "), Vec::<String>::new());
	}

	#[test]
	fn resolves_imports_and_modules() {
		let dir = std::env::temp_dir().join(format!("aiden-just-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&dir);
		std::fs::create_dir_all(dir.join("deploy")).unwrap();
		std::fs::create_dir_all(dir.join("tools")).unwrap();
		std::fs::write(dir.join("common.just"), "").unwrap();
		std::fs::write(dir.join("deploy/justfile"), "").unwrap();
		std::fs::write(dir.join("tools/mod.just"), "").unwrap();
		let f = file("import 'common.just'\nmod deploy\nmod t 'tools'\nmod missing\n");
		let got: Vec<_> = f.imports.iter().map(|i| resolve(&dir, i)).collect();
		assert_eq!(got, [
			Some(dir.join("common.just")),
			Some(dir.join("deploy/justfile")),
			Some(dir.join("tools/mod.just")),
			None
		]);
		let _ = std::fs::remove_dir_all(&dir);
	}
}
