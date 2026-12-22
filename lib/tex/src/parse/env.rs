//! Grids: `\begin{…}` environments (matrices, `array`, `cases`, the
//! `align` / `gather` / `equation` families), `\substack` and a formula
//! whose top level has `\\` rows or `&` cells.

use aiden_i18n::tr;

use super::{Cs, Open, Parser, Scope, Stop, Stopped, error, unexpected};
use crate::{
	Error,
	ast::{Array, ArrayKind, ColumnAlign, List, MathStyle, Node},
};

/// Rows of cells up to the token that ended the grid.
pub(super) struct Grid<'a> {
	pub rows:    Vec<Vec<List<'a>>>,
	/// `hlines[i]`: a rule above row `i`; `rows.len() + 1` long.
	pub hlines:  Vec<bool>,
	pub stopped: Stopped<'a>,
}

/// How an environment's columns align.
#[derive(Clone, Copy, Debug)]
enum Columns {
	/// All alike.
	Fixed(ColumnAlign),
	/// Right/left pairs.
	Align,
	/// `eqnarray`: right, center, left.
	Eqnarray,
	/// From the `array` column specification.
	Spec,
}

/// What follows `\begin{name}`.
#[derive(Clone, Copy, Debug)]
enum Preamble {
	None,
	/// `[t]` vertical position.
	Position,
	/// `[pos]{n}` column-pair count (`alignat`).
	Count,
	/// `[pos]{spec}` column specification (`array`).
	Spec,
	/// `[l|c|r]` column alignment (`pmatrix*`).
	Alignment,
}

/// A grid environment.
#[derive(Clone, Copy, Debug)]
struct Env {
	kind:     ArrayKind,
	style:    MathStyle,
	open:     Option<char>,
	close:    Option<char>,
	columns:  Columns,
	preamble: Preamble,
}

/// A known environment.
enum Environment {
	Grid(Env),
	/// `equation` and friends: one formula, or a gather/align grid when it
	/// has rows or cells; forces the style when it has one.
	Equation(Option<MathStyle>),
}

/// The environment named `name`.
fn environment(name: &str) -> Option<Environment> {
	use ArrayKind::*;
	use MathStyle::{Display, Script, Text};
	let grid = |kind, style, (open, close), columns, preamble| {
		Some(Environment::Grid(Env { kind, style, open, close, columns, preamble }))
	};
	let center = Columns::Fixed(ColumnAlign::Center);
	let delims = |name: &str| match name.trim_end_matches('*') {
		"pmatrix" | "psmallmatrix" => (Some('('), Some(')')),
		"bmatrix" | "bsmallmatrix" => (Some('['), Some(']')),
		"Bmatrix" | "Bsmallmatrix" => (Some('{'), Some('}')),
		"vmatrix" | "vsmallmatrix" => (Some('|'), Some('|')),
		"Vmatrix" | "Vsmallmatrix" => (Some('‖'), Some('‖')),
		_ => (None, None),
	};
	match name {
		"matrix" | "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" => {
			grid(Matrix, Text, delims(name), center, Preamble::None)
		},
		"matrix*" | "pmatrix*" | "bmatrix*" | "Bmatrix*" | "vmatrix*" | "Vmatrix*" => {
			grid(Matrix, Text, delims(name), center, Preamble::Alignment)
		},
		"smallmatrix" | "psmallmatrix" | "bsmallmatrix" | "Bsmallmatrix" | "vsmallmatrix"
		| "Vsmallmatrix" => grid(Matrix, Script, delims(name), center, Preamble::None),
		"array" => grid(Matrix, Text, (None, None), Columns::Spec, Preamble::Spec),
		"darray" => grid(Matrix, Display, (None, None), Columns::Spec, Preamble::Spec),
		"subarray" => grid(Substack, Script, (None, None), Columns::Spec, Preamble::Spec),
		"cases" | "cases*" => {
			grid(Cases, Text, (Some('{'), None), Columns::Fixed(ColumnAlign::Left), Preamble::None)
		},
		"dcases" | "dcases*" => {
			grid(Cases, Display, (Some('{'), None), Columns::Fixed(ColumnAlign::Left), Preamble::None)
		},
		"rcases" | "rcases*" => {
			grid(Cases, Text, (None, Some('}')), Columns::Fixed(ColumnAlign::Left), Preamble::None)
		},
		"drcases" | "drcases*" => {
			grid(Cases, Display, (None, Some('}')), Columns::Fixed(ColumnAlign::Left), Preamble::None)
		},
		"align" | "align*" | "flalign" | "flalign*" | "split" => {
			grid(Align, Display, (None, None), Columns::Align, Preamble::None)
		},
		"aligned" => grid(Align, Display, (None, None), Columns::Align, Preamble::Position),
		"alignat" | "alignat*" | "alignedat" => {
			grid(Align, Display, (None, None), Columns::Align, Preamble::Count)
		},
		"gather" | "gather*" | "multline" | "multline*" => {
			grid(Gather, Display, (None, None), center, Preamble::None)
		},
		"gathered" => grid(Gather, Display, (None, None), center, Preamble::Position),
		"eqnarray" | "eqnarray*" => {
			grid(Matrix, Display, (None, None), Columns::Eqnarray, Preamble::None)
		},
		"equation" | "equation*" | "displaymath" => Some(Environment::Equation(Some(Display))),
		"math" => Some(Environment::Equation(None)),
		_ => None,
	}
}

impl<'a> Parser<'a> {
	/// Rows (`\\`) of cells (`&`) up to the first other stop, with the
	/// `\hline`s at row starts. A final `\\` opens no row.
	pub(super) fn grid(&mut self, scope: Scope) -> Result<Grid<'a>, Error> {
		let mut rows = Vec::new();
		let mut hlines = Vec::new();
		let mut row = Vec::new();
		let stopped = loop {
			if row.is_empty() {
				let mut rule = false;
				while self.hline() {
					rule = true;
				}
				hlines.push(rule);
			}
			let (cell, stopped) = self.list(scope)?;
			row.push(cell);
			match stopped.stop {
				Stop::Cell => {},
				Stop::Row => rows.push(std::mem::take(&mut row)),
				_ => {
					rows.push(row);
					break stopped;
				},
			}
		};
		if rows.len() > 1
			&& rows
				.last()
				.is_some_and(|row| matches!(row.as_slice(), [cell] if cell.is_empty()))
		{
			rows.pop();
		}
		hlines.resize(rows.len() + 1, false);
		Ok(Grid { rows, hlines, stopped })
	}

	/// Consumes a `\hline` or `\hdashline` at the cursor.
	fn hline(&mut self) -> bool {
		self.skip_space();
		let rest = &self.src[self.pos..];
		for word in ["\\hline", "\\hdashline"] {
			if let Some(after) = rest.strip_prefix(word)
				&& !after.starts_with(|ch: char| ch.is_ascii_alphabetic())
			{
				self.pos += word.len();
				return true;
			}
		}
		false
	}

	/// `\begin{name} … \end{name}` after the `\begin`.
	pub(super) fn environment(&mut self, begin: Cs<'a>) -> Result<Node<'a>, Error> {
		let (name, at) = self.raw_group(begin.raw)?;
		let name = name.trim();
		let env = environment(name)
			.ok_or_else(|| error(tr!("error.unknown_environment", name = name), at))?;
		let (mut columns, mut vlines) = (Vec::new(), vec![false]);
		let mut pattern = match &env {
			Environment::Grid(env) => env.columns,
			Environment::Equation(_) => Columns::Align,
		};
		match env {
			Environment::Grid(Env { preamble: Preamble::None, .. }) | Environment::Equation(_) => {},
			Environment::Grid(Env { preamble: Preamble::Position, .. }) => {
				self.optional_raw()?;
			},
			Environment::Grid(Env { preamble: Preamble::Count, .. }) => {
				self.optional_raw()?;
				let (count, at) = self.raw_group(begin.raw)?;
				if count.trim().parse::<usize>().is_err() {
					return Err(error(tr!("error.invalid_column_count", count = count), at));
				}
			},
			Environment::Grid(Env { preamble: Preamble::Spec, .. }) => {
				self.optional_raw()?;
				let (spec, at) = self.raw_group(begin.raw)?;
				column_spec(spec, &mut columns, &mut vlines)
					.ok_or_else(|| error(tr!("error.invalid_column_spec", spec = spec), at))?;
			},
			Environment::Grid(Env { preamble: Preamble::Alignment, .. }) => {
				if let Some((align, at)) = self.optional_raw()? {
					pattern = Columns::Fixed(alignment(align.trim()).ok_or_else(|| {
						error(tr!("error.invalid_column_alignment", alignment = align), at)
					})?);
				}
			},
		}
		let grid = self.grid(Scope::Group)?;
		if grid.stopped.stop != Stop::End(name) {
			return Err(unexpected(grid.stopped, Open::Env(name, begin.at)));
		}
		Ok(match env {
			Environment::Grid(env) => Node::Array(build(&env, pattern, grid, (columns, vlines))),
			Environment::Equation(style) => match (formula(grid), style) {
				(Ok(array), _) => Node::Array(array),
				(Err(body), Some(style)) => Node::Style { style, body },
				(Err(body), None) => Node::Group(body),
			},
		})
	}

	/// `\substack{a \\ b}` after the command.
	pub(super) fn substack(&mut self, cs: Cs<'a>) -> Result<Node<'a>, Error> {
		self.skip_space();
		let open = self.pos;
		if !self.eat('{') {
			return Err(error(tr!("error.missing_argument", command = cs.raw), open));
		}
		let grid = self.grid(Scope::Group)?;
		if grid.stopped.stop != Stop::Brace {
			return Err(unexpected(grid.stopped, Open::Brace(open)));
		}
		let env = Env {
			kind:     ArrayKind::Substack,
			style:    MathStyle::Script,
			open:     None,
			close:    None,
			columns:  Columns::Fixed(ColumnAlign::Center),
			preamble: Preamble::None,
		};
		Ok(Node::Array(build(&env, env.columns, grid, (Vec::new(), vec![false]))))
	}
}

/// The whole formula: its only cell, or a grid of its rows.
pub(super) fn document(grid: Grid<'_>) -> List<'_> {
	match formula(grid) {
		Ok(array) => vec![Node::Array(array)],
		Err(list) => list,
	}
}

/// A grid holding one cell as that cell, else an `align` array when it has
/// `&` cells and a `gather` array when it only has rows.
fn formula(grid: Grid<'_>) -> Result<Array<'_>, List<'_>> {
	if grid.rows.len() == 1 && grid.rows[0].len() == 1 && !grid.hlines.contains(&true) {
		let mut rows = grid.rows;
		return Err(rows.pop().and_then(|mut row| row.pop()).unwrap_or_default());
	}
	let aligned = grid.rows.iter().any(|row| row.len() > 1);
	let env = Env {
		kind:     if aligned {
			ArrayKind::Align
		} else {
			ArrayKind::Gather
		},
		style:    MathStyle::Display,
		open:     None,
		close:    None,
		columns:  if aligned {
			Columns::Align
		} else {
			Columns::Fixed(ColumnAlign::Center)
		},
		preamble: Preamble::None,
	};
	Ok(build(&env, env.columns, grid, (Vec::new(), vec![false])))
}

/// The array of `env` over `grid`, columns aligned by `pattern` (with the
/// `array` specification `spec`: alignments and vertical rules).
fn build<'a>(
	env: &Env,
	pattern: Columns,
	grid: Grid<'a>,
	spec: (Vec<ColumnAlign>, Vec<bool>),
) -> Array<'a> {
	let (spec_columns, mut vlines) = spec;
	let mut rows = grid.rows;
	let width = rows
		.iter()
		.map(Vec::len)
		.max()
		.unwrap_or(0)
		.max(spec_columns.len());
	let columns = (0..width)
		.map(|i| match pattern {
			Columns::Fixed(align) => align,
			Columns::Align if i.is_multiple_of(2) => ColumnAlign::Right,
			Columns::Align => ColumnAlign::Left,
			Columns::Eqnarray => match i {
				0 => ColumnAlign::Right,
				1 => ColumnAlign::Center,
				_ => ColumnAlign::Left,
			},
			Columns::Spec => spec_columns
				.get(i)
				.or_else(|| spec_columns.last())
				.copied()
				.unwrap_or(ColumnAlign::Center),
		})
		.collect::<Vec<_>>();
	vlines.resize(columns.len() + 1, false);
	if env.kind == ArrayKind::Align {
		for row in &mut rows {
			for cell in row.iter_mut().skip(1).step_by(2) {
				cell.insert(0, Node::Group(List::new()));
			}
		}
	}
	Array {
		rows,
		columns,
		vlines,
		hlines: grid.hlines,
		kind: env.kind,
		style: env.style,
		open: env.open,
		close: env.close,
	}
}

/// `l`, `c` or `r`.
fn alignment(letter: &str) -> Option<ColumnAlign> {
	Some(match letter {
		"l" => ColumnAlign::Left,
		"c" => ColumnAlign::Center,
		"r" => ColumnAlign::Right,
		_ => return None,
	})
}

/// Largest `*{n}{…}` repetition accepted in a column specification.
const MAX_REPEAT: usize = 64;

/// Appends the columns of an `array` specification (`l c r`, `p{…}`, `|`,
/// `@{…}`, `*{n}{…}`) to `columns`; `vlines` (one longer than `columns`)
/// records the `|` rules. `None` when the specification is invalid.
fn column_spec(spec: &str, columns: &mut Vec<ColumnAlign>, vlines: &mut Vec<bool>) -> Option<()> {
	let mut rest = spec;
	loop {
		rest = rest.trim_start();
		let Some(ch) = rest.chars().next() else {
			return Some(());
		};
		rest = &rest[ch.len_utf8()..];
		match ch {
			'l' | 'c' | 'r' | 'p' | 'm' | 'b' | 'X' => {
				if matches!(ch, 'p' | 'm' | 'b') {
					rest = braced(rest)?.1;
				}
				columns.push(match ch {
					'c' => ColumnAlign::Center,
					'r' => ColumnAlign::Right,
					_ => ColumnAlign::Left,
				});
				vlines.push(false);
			},
			'|' | ':' => *vlines.last_mut()? = true,
			'@' | '!' | '>' | '<' => rest = braced(rest)?.1,
			'*' => {
				let (count, after) = braced(rest)?;
				let (repeated, after) = braced(after)?;
				rest = after;
				let count = count
					.trim()
					.parse::<usize>()
					.ok()
					.filter(|&n| n <= MAX_REPEAT)?;
				for _ in 0..count {
					column_spec(repeated, columns, vlines)?;
				}
			},
			_ => return None,
		}
	}
}

/// Splits `{inner}rest` (after optional spaces) into `inner` and `rest`.
fn braced(text: &str) -> Option<(&str, &str)> {
	let inner = text.trim_start().strip_prefix('{')?;
	let mut depth = 0usize;
	for (i, b) in inner.bytes().enumerate() {
		match b {
			b'{' => depth += 1,
			b'}' if depth == 0 => return Some((&inner[..i], &inner[i + 1..])),
			b'}' => depth -= 1,
			_ => {},
		}
	}
	None
}
