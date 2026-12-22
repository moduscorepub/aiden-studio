//! Which rows a scan reads: the rowid bounds of its `WHERE`, less the
//! chunks and pages whose statistics show no row can pass a term.
//!
//! Pruning only drops reads; SQLite still tests every row it gets, so a
//! term pruning can't judge (an unknown statistic, a value SQLite might
//! convert first, see [`crate::table::compare::operand`]) keeps the rows.

use std::{cmp::Ordering, ops::Range};

use rusqlite::types::ValueRef;

use crate::table::{
	compare::{Scalar, compare, operand},
	source::{Bounds, Source},
};

/// A test on one column that statistics can decide.
#[derive(Clone, Debug)]
pub enum Test {
	/// `= v`, or `IS v` with a non-null `v`.
	Eq(Scalar),
	/// `IN (…)`.
	In(Vec<Scalar>),
	/// `> v`
	Gt(Scalar),
	/// `>= v`
	Ge(Scalar),
	/// `< v`
	Lt(Scalar),
	/// `<= v`
	Le(Scalar),
	/// `!= v`
	Ne(Scalar),
	/// `IS NULL`
	IsNull,
	/// `IS NOT NULL`
	NotNull,
}

/// A [`Test`] on a column.
#[derive(Clone, Debug)]
pub struct Term {
	pub column: usize,
	pub test:   Test,
}

impl Term {
	/// A comparison of `column` with `rhs` as pruning can judge it; `None`
	/// when it can't (a `NULL` or a value SQLite may convert).
	pub fn compare(
		source: &Source,
		column: usize,
		rhs: ValueRef<'_>,
		make: fn(Scalar) -> Test,
	) -> Option<Self> {
		let rhs = operand(rhs, source.columns[column].kind.affinity)?;
		(rhs != ValueRef::Null).then(|| Self { column, test: make(Scalar::of(rhs)) })
	}

	/// An `IN` list as pruning can judge it.
	pub fn within(source: &Source, column: usize, values: Vec<ValueRef<'_>>) -> Option<Self> {
		let affinity = source.columns[column].kind.affinity;
		let values = values
			.into_iter()
			.filter(|v| *v != ValueRef::Null)
			.map(|v| operand(v, affinity).map(Scalar::of))
			.collect::<Option<Vec<_>>>()?;
		Some(Self { column, test: Test::In(values) })
	}
}

impl Test {
	/// Whether some row these bounds describe may pass.
	fn may_pass(&self, bounds: &Bounds) -> bool {
		let all_null = bounds.nulls == Some(bounds.rows);
		match self {
			Self::IsNull => bounds.nulls != Some(0),
			_ if all_null => false,
			Self::NotNull => true,
			Self::Eq(v) => within(bounds, v),
			Self::In(values) => values.iter().any(|v| within(bounds, v)),
			Self::Gt(v) => !is(bounds.max.as_ref(), v, |o| o != Ordering::Greater),
			Self::Ge(v) => !is(bounds.max.as_ref(), v, |o| o == Ordering::Less),
			Self::Lt(v) => !is(bounds.min.as_ref(), v, |o| o != Ordering::Less),
			Self::Le(v) => !is(bounds.min.as_ref(), v, |o| o == Ordering::Greater),
			Self::Ne(v) => {
				!(is(bounds.min.as_ref(), v, |o| o == Ordering::Equal)
					&& is(bounds.max.as_ref(), v, |o| o == Ordering::Equal))
			},
		}
	}
}

/// Whether `v` may lie between the bounds.
fn within(bounds: &Bounds, v: &Scalar) -> bool {
	!is(bounds.min.as_ref(), v, |o| o == Ordering::Greater)
		&& !is(bounds.max.as_ref(), v, |o| o == Ordering::Less)
}

/// Whether the known `bound` compares to `v` as `holds` wants; `false`
/// when the bound is unknown or the two don't compare.
fn is(bound: Option<&Scalar>, v: &Scalar, holds: impl Fn(Ordering) -> bool) -> bool {
	bound
		.and_then(|b| compare(b.as_ref(), v.as_ref()))
		.is_some_and(holds)
}

/// The rows of `rows` (rowid bounds) that `terms` don't rule out, sorted
/// and disjoint.
pub fn ranges(source: &Source, rows: Range<u64>, terms: &[Term]) -> Vec<Range<u64>> {
	let mut out: Vec<Range<u64>> = Vec::new();
	for (chunk, span) in source.chunks().iter().enumerate() {
		let span = span.start.max(rows.start)..span.end.min(rows.end);
		if span.is_empty() {
			continue;
		}
		let ruled_out = terms.iter().any(|term| {
			source.columns[term.column]
				.chunks
				.get(chunk)
				.is_some_and(|bounds| !term.test.may_pass(bounds))
		});
		if ruled_out {
			continue;
		}
		let mut kept = vec![span];
		for term in terms {
			let pages = source.pages(term.column, chunk);
			if pages.is_empty() {
				continue;
			}
			let passing = pages
				.iter()
				.filter(|page| term.test.may_pass(&page.bounds))
				.map(|page| page.rows.clone());
			kept = intersect(&kept, passing);
			if kept.is_empty() {
				break;
			}
		}
		for range in kept {
			match out.last_mut() {
				Some(last) if last.end == range.start => last.end = range.end,
				_ => out.push(range),
			}
		}
	}
	out
}

/// The rows in both `a` and `b` (each sorted and disjoint).
fn intersect(a: &[Range<u64>], b: impl Iterator<Item = Range<u64>>) -> Vec<Range<u64>> {
	let mut out = Vec::new();
	let mut a = a.iter().peekable();
	for b in b {
		while let Some(range) = a.peek() {
			let start = range.start.max(b.start);
			let end = range.end.min(b.end);
			if start < end {
				out.push(start..end);
			}
			if range.end <= b.end {
				a.next();
			} else {
				break;
			}
		}
	}
	out
}

/// `ranges` without their first `skip` rows and cut after `take` more.
pub fn window(ranges: &mut Vec<Range<u64>>, mut skip: u64, take: Option<u64>) {
	let mut left = take.unwrap_or(u64::MAX);
	ranges.retain_mut(|range| {
		let len = range.end - range.start;
		if skip >= len {
			skip -= len;
			return false;
		}
		range.start += skip;
		skip = 0;
		if left == 0 {
			return false;
		}
		let len = range.end - range.start;
		if len > left {
			range.end = range.start + left;
		}
		left -= len.min(left);
		true
	});
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::table::compare::Scalar as Value;

	fn bounds(min: i64, max: i64, nulls: Option<u64>) -> Bounds {
		Bounds { min: Some(Value::Integer(min)), max: Some(Value::Integer(max)), nulls, rows: 10 }
	}

	#[test]
	fn comparisons_rule_out_only_impossible_bounds() {
		let b = bounds(10, 20, Some(0));
		assert!(Test::Eq(Value::Integer(10)).may_pass(&b));
		assert!(!Test::Eq(Value::Integer(21)).may_pass(&b));
		assert!(!Test::Gt(Value::Integer(20)).may_pass(&b));
		assert!(Test::Ge(Value::Integer(20)).may_pass(&b));
		assert!(!Test::Lt(Value::Integer(10)).may_pass(&b));
		assert!(Test::Le(Value::Integer(10)).may_pass(&b));
		assert!(!Test::IsNull.may_pass(&b));
		assert!(Test::In(vec![Value::Integer(1), Value::Integer(15)]).may_pass(&b));
		assert!(!Test::Ne(Value::Integer(7)).may_pass(&bounds(7, 7, Some(3))));
		// Numbers sort before text: no number is above 'a'.
		assert!(!Test::Gt(Value::Text(b"a"[..].into())).may_pass(&b));
		assert!(Test::Lt(Value::Text(b"a"[..].into())).may_pass(&b));
	}

	#[test]
	fn unknown_statistics_keep_rows() {
		let unknown = Bounds { rows: 10, ..Bounds::default() };
		for test in [Test::Eq(Value::Integer(1)), Test::Gt(Value::Integer(1)), Test::IsNull] {
			assert!(test.may_pass(&unknown));
		}
		let all_null = bounds(0, 0, Some(10));
		assert!(!Test::NotNull.may_pass(&all_null));
		assert!(!Test::Eq(Value::Integer(0)).may_pass(&all_null));
	}

	#[test]
	fn intersections_and_windows_keep_order() {
		assert_eq!(intersect(&[0..10, 20..30], std::iter::once(5..25)), [5..10, 20..25]);
		let all = std::slice::from_ref(&(0..100));
		assert_eq!(intersect(all, [10..20, 30..40].into_iter()), [10..20, 30..40]);
		let mut ranges = vec![0..10, 20..30, 40..50];
		window(&mut ranges, 15, Some(12));
		assert_eq!(ranges, [25..30, 40..47]);
		window(&mut ranges, 12, None);
		assert!(ranges.is_empty());
	}
}
