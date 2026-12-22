use super::*;
use crate::testutil::{Rng, random_changes};

fn applied(s: &str, cs: &ChangeSet) -> String {
	let mut out = s.to_owned();
	cs.apply_to_string(&mut out);
	out
}

#[test]
fn invert_undoes_and_compose_equals_sequence() {
	let mut rng = Rng::new(11);
	for _ in 0..3000 {
		let s = rng.text_below(40);
		let a = random_changes(&s, &mut rng);
		let s1 = applied(&s, &a);
		assert_eq!(a.new_len(), s1.len());
		let inv = a.invert(&Rope::from(s.as_str()));
		assert_eq!(applied(&s1, &inv), s, "invert of {a:?}");
		let b = random_changes(&s1, &mut rng);
		let s2 = applied(&s1, &b);
		let ab = a.compose(&b);
		assert_eq!(applied(&s, &ab), s2, "compose {a:?} then {b:?}");
		assert_eq!(ab.new_len(), s2.len());
		let mut rope = Rope::from(s.as_str());
		rope.apply(&ab);
		assert_eq!(rope, *s2);
		// Canonical: sorted, strictly separated, no no-ops.
		for [a, b] in ab.edits().array_windows() {
			assert!(a.range.end < b.range.start);
		}
		assert!(
			ab.edits()
				.iter()
				.all(|e| !e.range.is_empty() || !e.text.is_empty())
		);
	}
}

#[test]
fn transform_converges_tp1() {
	let mut rng = Rng::new(12);
	for _ in 0..5000 {
		let s = rng.text_below(30);
		let a = random_changes(&s, &mut rng);
		let b = random_changes(&s, &mut rng);
		let a2 = a.transform(&b, Side::Left);
		let b2 = b.transform(&a, Side::Right);
		let via_b = applied(&applied(&s, &b), &a2);
		let via_a = applied(&applied(&s, &a), &b2);
		assert_eq!(via_a, via_b, "a={a:?} b={b:?}");
		assert_eq!(a2.new_len(), via_b.len());
		assert_eq!(a.compose(&b2), b.compose(&a2), "both paths compose to one change");
	}
}

#[test]
fn map_follows_the_text_around_each_position() {
	let mut rng = Rng::new(13);
	for _ in 0..3000 {
		let s = rng.text_below(30);
		let cs = random_changes(&s, &mut rng);
		let out = applied(&s, &cs);
		let mut mapper = cs.mapper();
		for pos in (0..=s.len()).filter(|&p| s.is_char_boundary(p)) {
			let before = cs.map(pos, Bias::Before);
			let after = cs.map(pos, Bias::After);
			assert!(before <= after && after <= out.len());
			assert_eq!(mapper.map(pos, Bias::Before), before);
			let touched = cs
				.edits()
				.iter()
				.any(|e| e.range.start <= pos && pos <= e.range.end);
			if !touched {
				assert_eq!(before, after);
				// Untouched text keeps its neighborhood.
				let next = s[pos..].chars().next();
				assert_eq!(out[before..].chars().next(), next);
			}
		}
	}
}

#[test]
fn builder_merges_touching_edits_and_from_edits_rejects_bad_input() {
	let mut b = ChangeSet::builder(10);
	b.replace(1..3, "x")
		.replace(3..4, "y")
		.insert(6, "")
		.delete(8..8);
	let cs = b.finish();
	assert_eq!(cs.edits().len(), 1);
	assert_eq!(&*cs.edits()[0].text, "xy");
	assert_eq!(cs.edits()[0].range, 1..4);
	assert_eq!(cs.new_len(), 9);
	let e = |r: Range<usize>| (r, Arc::<str>::from("z"));
	assert!(matches!(
		ChangeSet::from_edits(5, [e(1..2), e(0..1)]),
		Err(ChangeError::Unordered { .. })
	));
	assert!(matches!(ChangeSet::from_edits(5, [e(4..6)]), Err(ChangeError::OutOfBounds { .. })));
	let cs = ChangeSet::insert(3, 1, "é");
	assert_eq!(cs.check(&Rope::from("abc")), Ok(()));
	let mut rope = Rope::from("aé");
	assert!(matches!(
		ChangeSet::delete(3, 0..2).check(&rope),
		Err(ChangeError::NotCharBoundary { at: 2 })
	));
	ChangeSet::delete(3, 0..1).apply(&mut rope);
	assert_eq!(rope, "é");
}

#[test]
fn a_typed_char_allocates_only_its_text() {
	let empty = ChangeSet::delete(4, 1..2);
	assert!(Arc::ptr_eq(&empty.edits()[0].text, &empty_text()), "deletions share one empty text");
	let typed = ChangeSet::insert(4, 2, "a");
	assert!(!typed.edits.spilled(), "one edit lives inline");
}
