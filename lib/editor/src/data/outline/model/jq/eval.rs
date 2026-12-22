use std::cmp::Ordering;

use aiden_data::{NodeId, Tree, Value};

use super::{
	super::{SegRef, literal, seg_of, step},
	Expr, Literal, Op, Part, Query, Stage,
};

impl Query<'_> {
	pub(in crate::data::outline::model) fn visit(
		&self,
		tree: &Tree,
		text: Option<&str>,
		record: NodeId,
		hash: u64,
		mut emit: impl FnMut(NodeId, u64),
	) {
		walk(tree, text, &self.0, &[], record, hash, &mut emit);
	}
}

/// Continue in place for one-to-one steps; only iteration forks the cursor.
fn walk<'p, 'q>(
	tree: &Tree,
	text: Option<&str>,
	mut stages: &'p [Stage<'q>],
	mut path: &'p [Part<'q>],
	mut id: NodeId,
	mut hash: u64,
	emit: &mut impl FnMut(NodeId, u64),
) {
	loop {
		if let Some((part, rest)) = path.split_first() {
			path = rest;
			if matches!(part, Part::Each) {
				for (i, &child) in tree.node(id).children.iter().enumerate() {
					walk(tree, text, stages, rest, child, step(hash, seg_of(tree, id, child, i)), emit);
				}
				return;
			}
			let Some((child, seg)) = lookup(tree, id, part) else {
				return;
			};
			id = child;
			hash = step(hash, seg);
		} else if let Some((stage, rest)) = stages.split_first() {
			stages = rest;
			match stage {
				Stage::Path(parts) => path = parts,
				Stage::Select(expr) if !predicate(tree, text, id, expr) => return,
				Stage::Select(_) => {},
			}
		} else {
			emit(id, hash);
			return;
		}
	}
}

fn lookup<'p>(tree: &Tree, id: NodeId, part: &'p Part<'_>) -> Option<(NodeId, SegRef<'p>)> {
	let node = tree.node(id);
	match part {
		Part::Key(key) if node.value == Value::Map => Some((tree.child(id, key)?, SegRef::Key(key))),
		Part::Index(index) if node.value == Value::List => {
			let offset = usize::try_from(index.unsigned_abs()).ok()?;
			let i = if *index < 0 {
				node.children.len().checked_sub(offset)?
			} else {
				offset
			};
			Some((*node.children.get(i)?, SegRef::Index(i)))
		},
		_ => None,
	}
}

fn resolve(tree: &Tree, id: NodeId, path: &[Part<'_>]) -> Option<NodeId> {
	path
		.iter()
		.try_fold(id, |id, part| Some(lookup(tree, id, part)?.0))
}

fn predicate(tree: &Tree, text: Option<&str>, id: NodeId, expr: &Expr<'_>) -> bool {
	match expr {
		Expr::And(a, b) => predicate(tree, text, id, a) && predicate(tree, text, id, b),
		Expr::Or(a, b) => predicate(tree, text, id, a) || predicate(tree, text, id, b),
		Expr::Not(a) => !predicate(tree, text, id, a),
		Expr::Truth(path) => resolve(tree, id, path)
			.is_some_and(|id| !matches!(tree.node(id).value, Value::Null | Value::Bool(false))),
		Expr::Compare(path, op, rhs) => {
			let id = resolve(tree, id, path);
			let value = id.map_or(&Value::Null, |id| &tree.node(id).value);
			let order = match (value, rhs) {
				(Value::Str(s), Literal::String(r)) => s.as_str().cmp(r.as_ref()),
				(Value::Bool(b), Literal::Bool(r)) => b.cmp(r),
				(Value::Int(_) | Value::Float(_) | Value::Number(_), Literal::Number(r)) => {
					let number = literal(tree, text, id.expect("numeric node"));
					// Recovery keeps malformed numeric tokens for display. They are
					// not JSON numbers and cannot participate in numeric ordering.
					if !tree.errors.is_empty()
						&& serde_json::from_str::<&serde_json::value::RawValue>(&number).is_err()
					{
						return matches!(op, Op::Ne);
					}
					decimal_cmp(&number, r)
				},
				_ => {
					let left = match value {
						Value::Null => 0,
						Value::Bool(_) => 1,
						Value::Int(_) | Value::Float(_) | Value::Number(_) => 2,
						Value::Str(_) => 3,
						Value::List => 4,
						Value::Map => 5,
						// Not a JSON value; no JSON literal equals it.
						_ => return matches!(op, Op::Ne),
					};
					let right = match rhs {
						Literal::Null => 0,
						Literal::Bool(_) => 1,
						Literal::Number(_) => 2,
						Literal::String(_) => 3,
					};
					left.cmp(&right)
				},
			};
			match op {
				Op::Eq => order.is_eq(),
				Op::Ne => !order.is_eq(),
				Op::Lt => order.is_lt(),
				Op::Le => order.is_le(),
				Op::Gt => order.is_gt(),
				Op::Ge => order.is_ge(),
			}
		},
	}
}

/// A nonzero JSON decimal is the significant digits (dot ignored) times a
/// power of ten. Compare the position of its leading digit first, then its
/// significant digits with implicit trailing zeroes. No binary floats or
/// allocation, even for exponents larger than machine integers.
struct Decimal<'a> {
	sign:     i8,
	digits:   &'a str,
	exponent: &'a str,
	shift:    i128,
}

impl<'a> Decimal<'a> {
	fn new(s: &'a str) -> Self {
		let negative = s.starts_with('-');
		let unsigned = s.trim_start_matches('-');
		let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, ""));
		let dot = mantissa.find('.').unwrap_or(mantissa.len());
		let digits = mantissa.trim_start_matches(['0', '.']);
		let skipped = mantissa.len() - digits.len();
		Self {
			sign: if digits.is_empty() {
				0
			} else if negative {
				-1
			} else {
				1
			},
			digits,
			exponent,
			shift: dot as i128 - (skipped - usize::from(skipped > dot)) as i128,
		}
	}
}

fn decimal_cmp(a: &str, b: &str) -> Ordering {
	let a = Decimal::new(a);
	let b = Decimal::new(b);
	if a.sign != b.sign || a.sign == 0 {
		return a.sign.cmp(&b.sign);
	}
	let order = exponent_cmp(&a, &b).then_with(|| {
		let mut a = a.digits.bytes().filter(|&c| c != b'.');
		let mut b = b.digits.bytes().filter(|&c| c != b'.');
		loop {
			let (x, y) = (a.next(), b.next());
			if x.is_none() && y.is_none() {
				break Ordering::Equal;
			}
			let order = x.unwrap_or(b'0').cmp(&y.unwrap_or(b'0'));
			if !order.is_eq() {
				break order;
			}
		}
	});
	if a.sign < 0 { order.reverse() } else { order }
}

fn exponent_cmp(a: &Decimal<'_>, b: &Decimal<'_>) -> Ordering {
	let e = a.exponent.trim_start_matches(['+', '-']).as_bytes();
	let f = b.exponent.trim_start_matches(['+', '-']).as_bytes();
	let sign_e = if a.exponent.starts_with('-') { -1 } else { 1 };
	let sign_f = if b.exponent.starts_with('-') { -1 } else { 1 };
	let mut delta: i128 = 0;
	for remaining in (1..=e.len().max(f.len())).rev() {
		let digit = |digits: &[u8]| {
			digits
				.len()
				.checked_sub(remaining)
				.map_or(0, |i| i128::from(digits[i] - b'0'))
		};
		delta = delta * 10 + sign_e * digit(e) - sign_f * digit(f);
		// No remaining digit, nor the mantissa's (usize-sized) shift,
		// can change the sign once the exponents are this far apart.
		if delta.unsigned_abs() > i128::MAX as u128 / 16 {
			return delta.cmp(&0);
		}
	}
	(delta + a.shift - b.shift).cmp(&0)
}
