use aiden_math::DVec2;

use super::*;
use crate::model::{
	Arrow, Bind, Form, Geo, Heads, Ids, Label, Look, Route, Stroke, Terminal, ZIndex,
};

/// A small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
	fn next(&mut self) -> u64 {
		self.0 ^= self.0 >> 12;
		self.0 ^= self.0 << 25;
		self.0 ^= self.0 >> 27;
		self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
	}

	fn below(&mut self, n: usize) -> usize {
		(self.next() % n as u64) as usize
	}

	fn unit(&mut self) -> f64 {
		(self.next() >> 11) as f64 / (1u64 << 53) as f64
	}

	fn range(&mut self, lo: f64, hi: f64) -> f64 {
		lo + (hi - lo) * self.unit()
	}
}

fn geo(id: Id, index: &str, x: f64, y: f64, w: f64, h: f64) -> Shape {
	let mut shape = Shape::new(
		id,
		ZIndex::parse(index).unwrap(),
		Kind::Geo(Geo {
			form: Form::Rect,
			w,
			h,
			stroke: Stroke::default(),
			fill: None,
			label: Label::default(),
			fill_style: Default::default(),
			grown: DVec2::ZERO,
		}),
	);
	shape.x = x;
	shape.y = y;
	shape
}

fn group(id: Id, index: &str, x: f64, y: f64) -> Shape {
	let mut shape = Shape::new(id, ZIndex::parse(index).unwrap(), Kind::Group);
	shape.x = x;
	shape.y = y;
	shape
}

fn arrow(id: Id, index: &str, start: Option<Id>, end: Option<Id>) -> Shape {
	let terminal = |point: DVec2, target: Option<Id>| Terminal {
		point,
		bind: target.map(|target| Bind { target, anchor: DVec2::splat(0.5), precise: false }),
	};
	Shape::new(
		id,
		ZIndex::parse(index).unwrap(),
		Kind::Arrow(Arrow {
			start:     terminal(DVec2::ZERO, start),
			end:       terminal(DVec2::new(40.0, 30.0), end),
			route:     Route::Straight,
			bend:      None,
			waypoints: Vec::new(),
			stroke:    Stroke::default(),
			heads:     Heads::default(),
			label:     String::new(),
			label_at:  0.5,
		}),
	)
}

fn child(mut shape: Shape, parent: Id) -> Shape {
	shape.parent = Some(parent);
	shape
}

fn put(doc: &mut Doc, shapes: impl IntoIterator<Item = Shape>) -> Change {
	doc.apply(&Change { ops: shapes.into_iter().map(Op::Put).collect() })
}

fn close(a: DVec2, b: DVec2) -> bool {
	a.distance(b) < 1e-9
}

/// Every derived structure equals a document rebuilt from the records.
fn assert_matches_rebuild(doc: &Doc, rng: &mut Rng) {
	let fresh = Doc::new(doc.snapshot());
	let mut parents: Vec<Option<Id>> = doc.derived.children.keys().copied().collect();
	parents.extend(fresh.derived.children.keys().copied());
	parents.sort_unstable();
	parents.dedup();
	let mut listed = 0;
	for parent in parents {
		let kids = doc.children(parent);
		assert_eq!(kids, fresh.children(parent), "children of {parent:?}");
		assert!(!kids.is_empty(), "no empty lists are kept");
		let keys: Vec<_> = kids
			.iter()
			.map(|&k| (&doc.shape(k).unwrap().index, k))
			.collect();
		assert!(keys.is_sorted_by(|a, b| a < b), "children sorted by (index, id)");
		listed += kids.len();
	}
	assert_eq!(listed, doc.records().shapes().len(), "every shape listed exactly once");
	assert_eq!(doc.paint_order(), fresh.paint_order());
	let mut shapes: Vec<Id> = doc.records().shapes().map(|s| s.id).collect();
	shapes.sort_unstable();
	for &id in &shapes {
		assert_eq!(doc.transform(id), fresh.transform(id), "transform of {id}");
		assert_eq!(doc.bounds(id), fresh.bounds(id), "bounds of {id}");
		assert_eq!(doc.depth(id), fresh.depth(id), "depth of {id}");
		assert_eq!(doc.bound_to(id), fresh.bound_to(id), "arrows bound to {id}");
		assert_eq!(doc.derived.nodes[&id].parent, fresh.derived.nodes[&id].parent);
	}
	assert_eq!(doc.derived.nodes.len(), shapes.len());
	assert_eq!(doc.derived.grid.len(), fresh.derived.grid.len());
	let mut targets: Vec<_> = doc.derived.bound.keys().collect();
	let mut fresh_targets: Vec<_> = fresh.derived.bound.keys().collect();
	targets.sort_unstable();
	fresh_targets.sort_unstable();
	assert_eq!(targets, fresh_targets);

	for _ in 0..8 {
		let area = DRect::new(
			rng.range(-600.0, 600.0),
			rng.range(-600.0, 600.0),
			rng.range(0.0, 700.0),
			rng.range(0.0, 700.0),
		);
		let mut got = Vec::new();
		doc.query(area, &mut got);
		got.sort_unstable();
		let mut want: Vec<Id> = shapes
			.iter()
			.copied()
			.filter(|&id| !is_group(doc.shape(id).unwrap()) && doc.bounds(id).touches(&area))
			.collect();
		want.sort_unstable();
		assert_eq!(got, want, "query {area:?}");
	}
}

#[test]
fn derived_state_survives_random_edits() {
	const KEYS: [&str; 5] = ["a0", "a1", "a2", "a0V", "Zz"];
	let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
	let mut ids = Ids::new(5);
	let mut doc = Doc::new(Snapshot::default());
	let mut pool: Vec<Id> = Vec::new();
	for step in 0..600 {
		let pick =
			|rng: &mut Rng, pool: &[Id]| (!pool.is_empty()).then(|| pool[rng.below(pool.len())]);
		let mut ops = Vec::new();
		for _ in 0..=rng.below(3) {
			let index = KEYS[rng.below(KEYS.len())];
			let roll = rng.below(10);
			let target = pick(&mut rng, &pool);
			let existing = target.and_then(|t| doc.shape(t).cloned());
			match (roll, existing) {
				(0..=2, _) | (_, None) => {
					let id = ids.mint();
					pool.push(id);
					let (x, y) = (rng.range(-500.0, 500.0), rng.range(-500.0, 500.0));
					let mut shape = match rng.below(4) {
						0 => group(id, index, x, y),
						1 => arrow(id, index, pick(&mut rng, &pool), pick(&mut rng, &pool)),
						_ => geo(id, index, x, y, rng.range(1.0, 200.0), rng.range(1.0, 200.0)),
					};
					shape.rotation = if rng.below(3) == 0 {
						rng.range(-3.0, 3.0)
					} else {
						0.0
					};
					// Parents may be any shape, missing, or not yet created.
					shape.parent = match rng.below(4) {
						0 => None,
						1 => Some(ids.mint()),
						_ => pick(&mut rng, &pool),
					};
					ops.push(Op::Put(shape));
				},
				(3..=4, Some(mut shape)) => {
					shape.x += rng.range(-50.0, 50.0);
					shape.y += rng.range(-50.0, 50.0);
					if rng.below(2) == 0 {
						shape.rotation = rng.range(-3.0, 3.0);
					}
					ops.push(Op::Put(shape));
				},
				(5, Some(mut shape)) => {
					shape.parent = if rng.below(4) == 0 {
						None
					} else {
						pick(&mut rng, &pool)
					};
					ops.push(Op::Put(shape));
				},
				(6, Some(mut shape)) => {
					shape.index = ZIndex::parse(index).unwrap();
					ops.push(Op::Put(shape));
				},
				(7, Some(mut shape)) => {
					match &mut shape.kind {
						Kind::Geo(g) => g.w = rng.range(1.0, 300.0),
						Kind::Arrow(a) => {
							a.end.bind = pick(&mut rng, &pool).map(|target| Bind {
								target,
								anchor: DVec2::ZERO,
								precise: true,
							});
						},
						kind @ Kind::Group => {
							*kind = geo(shape.id, "a0", 0.0, 0.0, 30.0, 30.0).kind;
						},
						_ => {},
					}
					shape.opacity = rng.range(0.0, 1.0) as f32;
					ops.push(Op::Put(shape));
				},
				(_, Some(shape)) => ops.push(Op::Remove(shape.id)),
			}
		}
		let before = doc.snapshot();
		let undo = doc.apply(&Change { ops });
		if step % 7 == 0 {
			assert_matches_rebuild(&doc, &mut rng);
		}
		if step % 31 == 0 {
			doc.apply(&undo);
			assert_eq!(doc.snapshot(), before);
			assert_matches_rebuild(&doc, &mut rng);
		}
	}
	assert_matches_rebuild(&doc, &mut rng);
	assert!(doc.records().shapes().len() > 50, "the walk built a real document");
}

#[test]
fn transforms_compose_parent_translation_and_rotation() {
	let mut ids = Ids::new(1);
	let (g, a) = (ids.mint(), ids.mint());
	let mut outer = group(g, "a0", 100.0, 50.0);
	outer.rotation = std::f64::consts::FRAC_PI_2;
	let inner = child(geo(a, "a0", 10.0, 0.0, 20.0, 10.0), g);
	let doc = Doc::new(Snapshot { shapes: vec![outer, inner.clone()], ..Snapshot::default() });
	// Clockwise a quarter turn (y down): local +x points down the page.
	assert!(close(doc.transform(a).transform_point2(DVec2::ZERO), DVec2::new(100.0, 60.0)));
	assert!(close(
		doc.transform(a).transform_point2(DVec2::new(20.0, 0.0)),
		DVec2::new(100.0, 80.0)
	));
	let expected = geom::bounds(&inner).transform(&doc.transform(a));
	assert_eq!(doc.bounds(a), expected);
	assert_eq!(doc.bounds(g), expected, "a group's bounds are its descendants'");
	assert_eq!(doc.transform(Id(42)), DAffine2::IDENTITY);
}

#[test]
fn children_and_paint_order_nest_groups() {
	let mut ids = Ids::new(2);
	let (g, a, b, c, d) = (ids.mint(), ids.mint(), ids.mint(), ids.mint(), ids.mint());
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [
		geo(a, "a0", 0.0, 0.0, 10.0, 10.0),
		group(g, "a1", 0.0, 0.0),
		child(geo(b, "a1", 0.0, 0.0, 10.0, 10.0), g),
		child(geo(c, "a0", 0.0, 0.0, 10.0, 10.0), g),
		geo(d, "a2", 0.0, 0.0, 10.0, 10.0),
	]);
	assert_eq!(doc.children(None), [a, g, d]);
	assert_eq!(doc.children(Some(g)), [c, b]);
	assert_eq!(doc.paint_order(), [a, c, b, d]);
	assert_eq!(doc.depth(g), Some(2), "a group sits at its topmost descendant");
	assert_eq!(doc.depth(Id(7)), None);

	// Moving shapes keeps the cached paint order.
	let cached: *const Paint = doc.paint();
	put(&mut doc, [geo(a, "a0", 50.0, 0.0, 10.0, 10.0)]);
	assert!(std::ptr::eq(cached, doc.paint()), "moves never rebuild paint order");

	// Reordering does rebuild it.
	put(&mut doc, [geo(a, "a3", 50.0, 0.0, 10.0, 10.0)]);
	assert_eq!(doc.children(None), [g, d, a]);
	assert_eq!(doc.paint_order(), [c, b, d, a]);
}

#[test]
fn missing_parents_put_shapes_on_the_page() {
	let mut ids = Ids::new(3);
	let (g, a) = (ids.mint(), ids.mint());
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [child(geo(a, "a0", 5.0, 5.0, 10.0, 10.0), g)]);
	assert_eq!(doc.children(None), [a]);
	assert!(close(doc.transform(a).translation, DVec2::new(5.0, 5.0)));

	put(&mut doc, [group(g, "a1", 100.0, 0.0)]);
	assert_eq!(doc.children(None), [g]);
	assert_eq!(doc.children(Some(g)), [a]);
	assert!(close(doc.transform(a).translation, DVec2::new(105.0, 5.0)));

	doc.apply(&Change::from(Op::Remove(g)));
	assert_eq!(doc.children(None), [a]);
	assert!(close(doc.transform(a).translation, DVec2::new(5.0, 5.0)));
	assert!(doc.children(Some(g)).is_empty());
}

#[test]
fn parent_cycles_break_at_the_smallest_id() {
	let (g1, g2, a) = (Id(1), Id(2), Id(3));
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [
		child(group(g1, "a0", 10.0, 0.0), g2),
		child(group(g2, "a0", 0.0, 20.0), g1),
		child(geo(a, "a0", 0.0, 0.0, 5.0, 5.0), g2),
	]);
	assert_eq!(doc.children(None), [g1]);
	assert_eq!(doc.children(Some(g1)), [g2]);
	assert_eq!(doc.children(Some(g2)), [a]);
	assert_eq!(doc.paint_order(), [a]);
	assert_eq!([doc.parent(g1), doc.parent(g2), doc.parent(a)], [None, Some(g1), Some(g2)]);
	assert!(close(doc.transform(a).translation, DVec2::new(10.0, 20.0)));
	let mut rng = Rng(7);
	assert_matches_rebuild(&doc, &mut rng);

	// Breaking the cycle elsewhere restores the link the breaker lost.
	put(&mut doc, [group(g2, "a0", 0.0, 20.0)]);
	assert_eq!(doc.children(None), [g2]);
	assert_eq!(doc.children(Some(g2)), [g1, a]);
	assert!(close(doc.transform(g1).translation, DVec2::new(10.0, 20.0)));
	assert_matches_rebuild(&doc, &mut rng);

	// A self-parented group is on the page.
	put(&mut doc, [child(group(g2, "a0", 0.0, 20.0), g2)]);
	assert_eq!(doc.children(None), [g2]);
	assert_eq!([doc.parent(g2), doc.parent(a), doc.parent(Id(99))], [None, Some(g2), None]);
	assert_matches_rebuild(&doc, &mut rng);
}

#[test]
fn versions_follow_records_ancestors_and_look() {
	let mut ids = Ids::new(4);
	let (g, a, b) = (ids.mint(), ids.mint(), ids.mint());
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [
		group(g, "a0", 0.0, 0.0),
		child(geo(a, "a0", 0.0, 0.0, 10.0, 10.0), g),
		geo(b, "a1", 0.0, 0.0, 10.0, 10.0),
	]);
	let v = |doc: &Doc| [doc.version(g), doc.version(a), doc.version(b)];
	let start = v(&doc);

	put(&mut doc, [group(g, "a0", 30.0, 0.0)]);
	let moved = v(&doc);
	assert!(moved[0] > start[0] && moved[1] > start[1], "an ancestor's move reaches children");
	assert_eq!(moved[2], start[2], "unrelated shapes keep their version");

	let mut faded = group(g, "a0", 30.0, 0.0);
	faded.opacity = 0.5;
	put(&mut doc, [faded]);
	let after_fade = v(&doc);
	assert!(after_fade[1] > moved[1], "an ancestor's opacity reaches children");

	put(&mut doc, [child(geo(a, "a0", 0.0, 0.0, 20.0, 10.0), g)]);
	let edited = v(&doc);
	assert!(edited[1] > after_fade[1]);
	assert_eq!((edited[0], edited[2]), (after_fade[0], after_fade[2]), "edits stay local");

	doc.apply(&Change::from(Op::Meta(Meta { look: Look::Mono, ..Meta::default() })));
	let looked = v(&doc);
	assert!(looked.iter().zip(edited).all(|(n, o)| *n > o), "the look reaches every shape");
	doc.apply(&Change::from(Op::Meta(Meta { look: Look::Mono, ..Meta::default() })));
	assert_eq!(v(&doc), looked, "an unchanged look changes nothing");
	assert_eq!(doc.version(Id(99)), 0);
}

#[test]
fn a_replaced_document_never_repeats_a_version() {
	// A reset rebuilds the document from a resync snapshot whose shape has
	// other contents under the same id: caches keyed by version must miss.
	let a = Id(1);
	let old = Doc::new(Snapshot {
		shapes: vec![geo(a, "a0", 0.0, 0.0, 10.0, 10.0)],
		..Snapshot::default()
	});
	let fresh = Doc::new(Snapshot {
		shapes: vec![geo(a, "a0", 0.0, 0.0, 99.0, 10.0)],
		..Snapshot::default()
	});
	assert!(fresh.version(a) > old.version(a), "{} vs {}", fresh.version(a), old.version(a));
	let mut old = old;
	put(&mut old, [geo(a, "a0", 5.0, 0.0, 10.0, 10.0)]);
	assert!(fresh.version(a) > old.version(a), "an older document's later edits stay below");
}

#[test]
fn bound_to_tracks_arrow_ends() {
	let mut ids = Ids::new(6);
	let (a, b, r) = (ids.mint(), ids.mint(), ids.mint());
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [
		geo(a, "a0", 0.0, 0.0, 10.0, 10.0),
		geo(b, "a1", 100.0, 0.0, 10.0, 10.0),
		arrow(r, "a2", Some(a), Some(a)),
	]);
	assert_eq!(doc.bound_to(a), [r]);
	put(&mut doc, [arrow(r, "a2", Some(a), Some(b))]);
	assert_eq!((doc.bound_to(a), doc.bound_to(b)), (&[r][..], &[r][..]));
	doc.apply(&Change::from(Op::Remove(b)));
	assert_eq!(doc.bound_to(b), [r], "a deleted target's arrows still name it");
	doc.apply(&Change::from(Op::Remove(r)));
	assert!(doc.bound_to(a).is_empty() && doc.bound_to(b).is_empty());
}

#[test]
fn queries_follow_moves_and_removes() {
	let mut ids = Ids::new(8);
	let (g, a, b) = (ids.mint(), ids.mint(), ids.mint());
	let mut doc = Doc::new(Snapshot::default());
	put(&mut doc, [
		group(g, "a0", 0.0, 0.0),
		child(geo(a, "a0", 0.0, 0.0, 10.0, 10.0), g),
		geo(b, "a1", 2000.0, 0.0, 10.0, 10.0),
	]);
	let found = |doc: &Doc, x: f64, y: f64| {
		let mut out = Vec::new();
		doc.query(DRect::new(x, y, 1.0, 1.0), &mut out);
		out.sort_unstable();
		out
	};
	assert_eq!(found(&doc, 5.0, 5.0), [a], "groups are not indexed");
	put(&mut doc, [group(g, "a0", 3000.0, 0.0)]);
	assert!(found(&doc, 5.0, 5.0).is_empty(), "children move with their group");
	assert_eq!(found(&doc, 3005.0, 5.0), [a]);
	doc.apply(&Change::from(Op::Remove(b)));
	assert!(found(&doc, 2005.0, 5.0).is_empty());
}

/// Prints the spatial index's cost on a large board:
/// `cango test -p aiden-canvas --release -- --ignored spatial_index_cost
/// --nocapture`.
#[test]
#[ignore = "measurement"]
fn spatial_index_cost() {
	use std::time::Instant;

	let mut rng = Rng(42);
	let mut ids = Ids::new(9);
	let shapes: Vec<Shape> = (0..10_000)
		.map(|_| {
			let (x, y) = (rng.range(0.0, 50_000.0), rng.range(0.0, 50_000.0));
			geo(ids.mint(), "a0", x, y, rng.range(20.0, 400.0), rng.range(20.0, 400.0))
		})
		.collect();
	let t = Instant::now();
	let mut doc = Doc::new(Snapshot { shapes: shapes.clone(), ..Snapshot::default() });
	let built = t.elapsed();

	let t = Instant::now();
	for i in 0..1_000 {
		let mut shape = shapes[(i * 7) % shapes.len()].clone();
		shape.x += rng.range(-300.0, 300.0);
		shape.y += rng.range(-300.0, 300.0);
		doc.apply(&Change::from(Op::Put(shape)));
	}
	let moved = t.elapsed();

	let mut out = Vec::new();
	let mut hits = 0;
	let t = Instant::now();
	for _ in 0..1_000 {
		out.clear();
		let area = DRect::new(rng.range(0.0, 48_000.0), rng.range(0.0, 49_000.0), 1920.0, 1080.0);
		doc.query(area, &mut out);
		hits += out.len();
	}
	let queried = t.elapsed();
	let mut out = Vec::new();
	let t = Instant::now();
	doc.query(DRect::new(-1e6, -1e6, 2e6, 2e6), &mut out);
	let everything = t.elapsed();
	println!(
		"10k shapes: build {built:?}; 1k moves {moved:?} ({:?} each); 1k 1920x1080 queries \
		 {queried:?} ({:?} each, {} hits avg); whole-board query {everything:?} ({} hits)",
		moved / 1_000,
		queried / 1_000,
		hits / 1_000,
		out.len()
	);
}
