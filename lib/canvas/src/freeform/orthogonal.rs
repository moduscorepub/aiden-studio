//! Freeform's orthogonal connector routing.
//!
//! `-[CRLConnectionLineOrthogonalLayout
//! createConnectedPathFrom:to:withControlPoints:clipPath:]` routes a connector
//! from its tail through its knob to its head over a sparse grid in tenths of a
//! point: a line through each end, the knob, the points Freeform steps out to
//! from side magnets, and each attached shape's center and edges (outset by a
//! 20pt margin), crossing every other. An A* search (`sub_1000B9D1C`) starts at
//! the head, has to pass the knob, and ends at the tail, preferring in order:
//! no point visited twice, no point inside a shape, fewest bends, fewest points
//! in a shape's margin, least backtracking, shortest length, then (before the
//! knob) fewest straight horizontal steps and (at the knob) turns.
//!
//! What this port does not see is approximated: an attached shape's rect is
//! its frame's bounds (Freeform casts rays from its center to its outline,
//! the same for rectangles and ellipses), and connector outsets and
//! user-placed knobs (which Freeform stores but `libfreeform` does not
//! decode) are taken as their defaults.

use std::collections::BTreeSet;

use aiden_math::DVec2;

/// How a connector end attaches, as `CRLConnectionLineMagnet` types it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Magnet {
	/// Not attached.
	None,
	/// The shape's center.
	Center,
	/// The middle of the shape's top edge.
	North,
	/// The middle of its right edge.
	East,
	/// The middle of its bottom edge.
	South,
	/// The middle of its left edge.
	West,
	/// Any other point on or in the shape.
	Custom,
}

impl Magnet {
	/// The magnet `libfreeform` names.
	pub(super) fn named(name: Option<&str>) -> Self {
		match name {
			Some("center") => Self::Center,
			Some("cardinalNorth") => Self::North,
			Some("cardinalEast") => Self::East,
			Some("cardinalSouth") => Self::South,
			Some("cardinalWest") => Self::West,
			Some("customEdge" | "customFloating") => Self::Custom,
			_ => Self::None,
		}
	}
}

/// A shape a connector end attaches to, in the connector's parent space.
#[derive(Clone, Copy, Debug)]
pub(super) struct Target {
	/// Its bounds' top-left.
	pub lo:     DVec2,
	/// Its bounds' bottom-right.
	pub hi:     DVec2,
	/// Whether it is rotated.
	pub turned: bool,
}

/// One end of a connector, in its parent space.
#[derive(Clone, Copy, Debug)]
pub(super) struct End {
	/// Where it ends: its magnet's point when attached.
	pub point:  DVec2,
	/// Where on its shape it attaches.
	pub magnet: Magnet,
	/// The shape it attaches to.
	pub target: Option<Target>,
}

impl End {
	/// Whether the end routes into a point on its shape's edge rather than
	/// its center (`headMagnetType` neither none nor center).
	const fn side(&self) -> bool {
		self.target.is_some() && !matches!(self.magnet, Magnet::None | Magnet::Center)
	}
}

/// The corners of the path Freeform draws from `tail` through `knob` to
/// `head`, tail first; `None` when its search finds no route.
pub(super) fn route(tail: &End, knob: DVec2, head: &End) -> Option<Vec<DVec2>> {
	let far = |a: DVec2, b: DVec2| a.distance(b) >= 10.0;
	if !far(tail.point, knob) || !far(head.point, knob) {
		return Some(vec![tail.point, head.point]);
	}
	if !far(tail.point, head.point) {
		let (a, k) = (tail.point, knob);
		return Some(vec![a, DVec2::new(a.x, k.y), k, DVec2::new(k.x, a.y), head.point]);
	}
	let c = [tail.point, knob, head.point].map(|p| p * 10.0);
	let tail_at = ints(c[0]);
	let head_at = ints(c[2]);
	let mut from = Area::of(tail, c[0]);
	let mut to = Area::of(head, c[2]);
	let (tail_side, head_side) = (tail.side(), head.side());
	let xs = [
		if tail_side {
			tail_at[0]
		} else {
			from.center[0]
		},
		if head_side { head_at[0] } else { to.center[0] },
	];
	let ys = [
		if tail_side {
			tail_at[1]
		} else {
			from.center[1]
		},
		if head_side { head_at[1] } else { to.center[1] },
	];
	let snapped = snap(c[1], xs, ys, 20.0);
	let distance = margin_distance(tail, head);
	let outset = |end: &End| {
		end.target.map_or([0, 0], |target| {
			ints(outset_point(end.point, target, snapped / 10.0, distance) * 10.0)
		})
	};
	let ends = Ends {
		head_side,
		tail_side,
		head: head_at,
		tail: tail_at,
		head_outset: outset(head),
		tail_outset: outset(tail),
	};
	let mut search = Search::new(&mut from, &mut to, ints(snapped), &ends);
	let mut points: Vec<DVec2> = search
		.run(&from, &to, &ends)?
		.into_iter()
		.map(|[x, y]| DVec2::new(x as f64, y as f64))
		.collect();
	if head_side {
		points.push(DVec2::new(head_at[0] as f64, head_at[1] as f64));
	}
	if tail_side {
		points.insert(0, DVec2::new(tail_at[0] as f64, tail_at[1] as f64));
	}
	Some(simplify(&points).into_iter().map(|p| p * 0.1).collect())
}

/// `p` truncated toward zero, as `FCVTZS` converts.
const fn ints(p: DVec2) -> [i64; 2] {
	[p.x as i64, p.y as i64]
}

/// `-[CRLConnectionLineOrthogonalLayout
/// axisSnapPoint:toXs:toYs:withThreshold:]`: each coordinate of `p` moves onto
/// the nearest of its lines (the later on a tie) when closer than `threshold`.
fn snap(p: DVec2, xs: [i64; 2], ys: [i64; 2], threshold: f64) -> DVec2 {
	let nearest = |v: f64, lines: [i64; 2]| {
		lines.iter().fold(f64::MAX, |best, &line| {
			let off = v - line as f64;
			if best.abs() >= off.abs() { off } else { best }
		})
	};
	let (dx, dy) = (nearest(p.x, xs), nearest(p.y, ys));
	DVec2::new(
		if dx.abs() < threshold { p.x - dx } else { p.x },
		if dy.abs() < threshold { p.y - dy } else { p.y },
	)
}

/// `-[CRLConnectionLineOrthogonalLayout p_getAdjustedShapeOutset]`: how far
/// side magnets step out, 20pt unless two unrotated shapes face each other
/// east to west more than 40pt apart, when it is that gap.
fn margin_distance(tail: &End, head: &End) -> f64 {
	let (Some(t), Some(h)) = (tail.target, head.target) else {
		return 20.0;
	};
	if t.turned || h.turned {
		return 20.0;
	}
	let gap = match (head.magnet, tail.magnet) {
		(Magnet::East, Magnet::West) => t.lo.x - h.hi.x,
		(Magnet::West, Magnet::East) => h.lo.x - t.hi.x,
		_ => return 20.0,
	};
	if gap <= 40.0 { 20.0 } else { gap }
}

/// `-[CRLConnectionLineOrthogonalLayout
/// outsetFromMagnetPosition:withRect:controlPoint:distance:]`: where a route
/// steps out to from side magnet `magnet` of `target`, toward `knob`.
fn outset_point(magnet: DVec2, target: Target, knob: DVec2, distance: f64) -> DVec2 {
	let (lo, hi) = (target.lo, target.hi);
	let size = hi - lo;
	let center = (lo + hi) * 0.5;
	let reach = size.x.hypot(size.y) * 0.5 + 2.0;
	let angle = ((magnet.y - center.y) as f32).atan2((magnet.x - center.x) as f32);
	let angle = (f64::from(angle) + std::f64::consts::TAU) % std::f64::consts::TAU;
	let (sin, cos) = angle.sin_cos();
	let far = DVec2::new(
		magnet.x + cos * (reach - (magnet.x - center.x).abs()),
		magnet.y + sin * (reach - (magnet.y - center.y).abs()),
	);
	if crosses(magnet, far, lo, DVec2::new(hi.x, lo.y)) {
		let y = if knob.y <= lo.y - distance || knob.y > magnet.y + 2.0 {
			lo.y - distance
		} else {
			knob.y
		};
		DVec2::new(magnet.x, y)
	} else if crosses(center, far, DVec2::new(lo.x, hi.y), hi) {
		let y = if knob.y >= hi.y + distance || knob.y < magnet.y - 2.0 {
			hi.y + distance
		} else {
			knob.y
		};
		DVec2::new(magnet.x, y)
	} else if crosses(center, far, lo, DVec2::new(lo.x, hi.y)) {
		let x = if knob.x <= lo.x - distance || knob.x > magnet.x + 2.0 {
			lo.x - distance
		} else {
			knob.x
		};
		DVec2::new(x, magnet.y)
	} else {
		let x = if knob.x >= hi.x + distance || knob.x < magnet.x - 2.0 {
			hi.x + distance
		} else {
			knob.x
		};
		DVec2::new(x, magnet.y)
	}
}

/// `TSULineIntersectsLine`: whether segments `a`–`b` and `c`–`d` meet,
/// within 0.01.
fn crosses(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
	const NEAR: f64 = 0.01;
	let within = |v: f64, p: f64, q: f64| v >= p.min(q) - NEAR && v <= p.max(q) + NEAR;
	let (dy1, dx1) = (b.y - a.y, a.x - b.x);
	let (dy2, dx2) = (d.y - c.y, c.x - d.x);
	let det = dy1 * dx2 - dx1 * dy2;
	if det != 0.0 {
		let k2 = c.y * dx2 + dy2 * c.x;
		let k1 = a.y * dx1 + dy1 * a.x;
		let x = (dx2 * k1 - k2 * dx1) / det;
		let y = (dy1 * k2 - k1 * dy2) / det;
		return within(x, a.x, b.x)
			&& within(y, a.y, b.y)
			&& within(x, c.x, d.x)
			&& within(y, c.y, d.y);
	}
	if ((b.x - a.x) * (c.y - a.y) - (c.x - a.x) * dy1).abs() >= 8.900_295_434_028_806e-308 {
		return false;
	}
	(within(c.x, a.x, b.x) && within(c.y, a.y, b.y))
		|| (within(d.x, a.x, b.x) && within(d.y, a.y, b.y))
}

/// `-[TSUBezierPath bezierPathByRemovingRedundantElements]` on a polyline:
/// drops repeated points and merges a segment into the one before when it
/// carries on in the same direction.
fn simplify(points: &[DVec2]) -> Vec<DVec2> {
	let near = |a: DVec2, b: DVec2| {
		(a.x == b.x || (a.x - b.x).abs() < 0.01) && ((a.y - b.y).abs() < 0.01 || a.y == b.y)
	};
	let Some((&first, rest)) = points.split_first() else {
		return Vec::new();
	};
	let mut out = vec![first];
	let (mut before, mut last) = (first, first);
	let mut line = false;
	for &p in rest {
		if near(last, p) {
			last = p;
			continue;
		}
		let collinear =
			((last.x - before.x) * (p.y - before.y) - (p.x - before.x) * (last.y - before.y)).abs()
				< 8.900_295_434_028_806e-308;
		if line && collinear && (last - before).dot(p - before) > 0.0 {
			if let Some(end) = out.last_mut() {
				*end = p;
			}
		} else {
			out.push(p);
			before = last;
		}
		line = true;
		last = p;
	}
	out
}

/// The search directions, `CRLConnectionLineOrthogonalLayout`'s order: down,
/// right, up, left (as indices into [`STEP`]).
const ORDER: [usize; 4] = [0, 3, 1, 2];
/// Each direction's reverse.
const OPPOSITE: [usize; 4] = [1, 0, 3, 2];
/// Each direction's step: down, up, left, right.
const STEP: [[i64; 2]; 4] = [[0, 1], [0, -1], [-1, 0], [1, 0]];

/// Grid point flags.
const CENTER: u16 = 1;
const EDGE: u16 = 2;
const PORT: u16 = 4;
const KNOB: u16 = 8;
const INSIDE: u16 = 0x10;
const MARGIN: u16 = 0x20;
const HEAD_EDGE: u16 = 0x40;
const HEAD_MAGNET: u16 = 0x80;
const TAIL_MAGNET: u16 = 0x100;

/// An integer rect in tenths of a point.
#[derive(Clone, Copy, Debug, Default)]
struct Rect {
	x: i64,
	y: i64,
	w: i64,
	h: i64,
}

impl Rect {
	/// Whether `p` lies strictly inside.
	const fn holds(self, [x, y]: [i64; 2]) -> bool {
		x > self.x && x < self.x + self.w && y > self.y && y < self.y + self.h
	}

	/// Grown by `m` on every side.
	const fn grown(self, m: i64) -> Self {
		Self { x: self.x - m, y: self.y - m, w: self.w + 2 * m, h: self.h + 2 * m }
	}
}

/// The search's view of one end: its shape's rect (empty at a free end),
/// center and margin, where routes leave its edges and where they step out
/// to, per direction.
#[derive(Debug, Default)]
struct Area {
	rect:   Rect,
	center: [i64; 2],
	margin: i64,
	edge:   [usize; 4],
	port:   [usize; 4],
}

impl Area {
	/// The area of `end`, whose point is `at` in tenths.
	fn of(end: &End, at: DVec2) -> Self {
		let at = ints(at);
		let Some(target) = end.target else {
			return Self {
				rect: Rect { x: at[0], y: at[1], w: 0, h: 0 },
				center: at,
				..Self::default()
			};
		};
		let (lo, hi) = (target.lo * 10.0, target.hi * 10.0);
		let (x, y) = (lo.x as i64, lo.y as i64);
		let mut rect = Rect { x, y, w: (hi.x - x as f64) as i64, h: (hi.y - y as f64) as i64 };
		let center = ints((lo + hi) * 0.5);
		// sub_1000B91D4: a center on an edge widens the rect past it.
		let Rect { w, h, .. } = rect;
		if h != 0 || w != 0 {
			if h != 0 {
				if center[0] == rect.x {
					rect.x -= 1;
					rect.w += 1;
				}
				if center[0] == rect.x + rect.w {
					rect.w += 1;
				}
			}
			if h == 0 || rect.w != 0 {
				if center[1] == rect.y {
					rect.y -= 1;
					rect.h += 1;
				}
				if center[1] == rect.y + rect.h {
					rect.h += 1;
				}
			}
		}
		let margin = if rect.w >= 1 && rect.h >= 1 { 200 } else { 0 };
		Self { rect, center, margin, ..Self::default() }
	}
}

/// What the search needs to know about both ends, in tenths.
struct Ends {
	head_side:   bool,
	tail_side:   bool,
	head:        [i64; 2],
	tail:        [i64; 2],
	head_outset: [i64; 2],
	tail_outset: [i64; 2],
}

/// A grid point with its neighbors per direction.
#[derive(Debug)]
struct Point {
	at:    [i64; 2],
	next:  [Option<usize>; 4],
	flags: u16,
}

/// The lexicographic cost Freeform's heap orders routes by.
#[derive(Clone, Copy, Debug, Default)]
struct Cost {
	revisit: bool,
	inside:  bool,
	bends:   i64,
	margin:  i64,
	detour:  f64,
	length:  f64,
	penalty: f64,
}

impl Cost {
	/// The worst estimate, where the heuristic's minimum starts.
	const WORST: Self = Self {
		revisit: true,
		inside:  true,
		bends:   i64::MAX,
		margin:  i64::MAX,
		detour:  f64::MAX,
		length:  f64::MAX,
		penalty: f64::MAX,
	};

	/// `sub_1000BD234`: whether `self` comes strictly before `other`.
	fn before(&self, other: &Self) -> bool {
		if self.revisit != other.revisit {
			return !self.revisit;
		}
		if self.inside != other.inside {
			return !self.inside;
		}
		if self.bends != other.bends {
			return self.bends < other.bends;
		}
		if self.margin != other.margin {
			return self.margin < other.margin;
		}
		if self.detour != other.detour {
			return self.detour < other.detour;
		}
		if self.length != other.length {
			return self.length < other.length;
		}
		self.penalty != other.penalty && self.penalty < other.penalty
	}

	/// `self` with estimate `h` added.
	fn plus(self, h: Self) -> Self {
		Self {
			revisit: self.revisit | h.revisit,
			inside:  self.inside | h.inside,
			bends:   self.bends.wrapping_add(h.bends),
			margin:  self.margin.wrapping_add(h.margin),
			detour:  self.detour + h.detour,
			length:  self.length + h.length,
			penalty: self.penalty + h.penalty,
		}
	}
}

/// A search node: a route so far, ending at a grid point.
#[derive(Clone, Debug)]
struct Step {
	point:  usize,
	dir:    usize,
	passed: bool,
	parent: Option<usize>,
	/// What the route has cost, `detour` aside.
	raw:    Cost,
	/// Its cost, backtracking included.
	cost:   Cost,
	/// Its cost plus the estimate to the tail: the heap's key.
	key:    Cost,
	goal:   bool,
	walk:   bool,
}

/// The grid and the search nodes, which never move once made (indices stand
/// in for Freeform's pointers).
struct Search {
	points: Vec<Point>,
	steps:  Vec<Step>,
	knob:   usize,
}

/// The most nodes the search takes off its heap before giving up; Freeform
/// routes ordinary connectors in a few hundred.
const LIMIT: usize = 20_000;

impl Search {
	/// `sub_1000BD678`: the grid through every line the route may use, with
	/// `from` (the tail's area) and `to` (the head's) linked into it.
	fn new(from: &mut Area, to: &mut Area, knob: [i64; 2], ends: &Ends) -> Self {
		let lines = |area: &Area| {
			let r = area.rect;
			let m = area.margin;
			[[r.x - m, r.y - m], area.center, [r.x + r.w + m, r.y + r.h + m]]
		};
		let marks: Vec<[i64; 2]> = lines(from)
			.into_iter()
			.chain(lines(to))
			.chain([knob, ends.head, ends.tail, ends.head_outset, ends.tail_outset])
			.collect();
		let xs: Vec<i64> = marks
			.iter()
			.map(|p| p[0])
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect();
		let ys: Vec<i64> = marks
			.iter()
			.map(|p| p[1])
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect();
		let (nx, ny) = (xs.len(), ys.len());
		let mut points = Vec::with_capacity(nx * ny + 8);
		for &x in &xs {
			for &y in &ys {
				points.push(Point { at: [x, y], next: [None; 4], flags: 0 });
			}
		}
		// Points were made column by column; the grid indexes them row by row.
		let at = |[x, y]: [i64; 2]| -> usize {
			let (Ok(i), Ok(j)) = (xs.binary_search(&x), ys.binary_search(&y)) else {
				unreachable!("every mark has its lines")
			};
			i * ny + j
		};
		for i in 0..nx {
			for j in 0..ny {
				let p = &mut points[i * ny + j];
				p.next[0] = (j + 1 < ny).then(|| i * ny + j + 1);
				p.next[1] = (j > 0).then(|| i * ny + j - 1);
				p.next[2] = (i > 0).then(|| (i - 1) * ny + j);
				p.next[3] = (i + 1 < nx).then(|| (i + 1) * ny + j);
			}
		}
		points[at(from.center)].flags |= CENTER;
		points[at(to.center)].flags |= CENTER;
		let knob = at(knob);
		points[knob].flags |= KNOB;
		for (area, side, outset, magnet, flag) in [
			(&mut *from, ends.tail_side, ends.tail_outset, ends.tail, TAIL_MAGNET),
			(&mut *to, ends.head_side, ends.head_outset, ends.head, HEAD_MAGNET),
		] {
			let r = area.rect;
			let m = area.margin;
			let [cx, cy] = area.center;
			area.port = [
				at([cx, r.y + r.h + m]),
				at([cx, r.y - m]),
				at([r.x - m, cy]),
				at([r.x + r.w + m, cy]),
			];
			if side {
				area.port = [at(outset); 4];
				points[at(magnet)].flags |= flag;
			}
		}
		for i in 0..4 {
			points[from.port[i]].flags |= PORT;
			points[to.port[i]].flags |= PORT;
		}
		let tail_outset = at(ends.tail_outset);
		let head_outset = at(ends.head_outset);
		let from_center = at(from.center);
		let to_center = at(to.center);
		edges(&mut points, from, from_center, false, ends.tail_side, tail_outset);
		edges(&mut points, to, to_center, true, ends.head_side, head_outset);
		let (from_rect, to_rect) = (from.rect, to.rect);
		let (from_margin, to_margin) = (from.rect.grown(from.margin), to.rect.grown(to.margin));
		for p in &mut points {
			if p.flags & (EDGE | HEAD_EDGE) != EDGE {
				if from_rect.holds(p.at) {
					p.flags |= INSIDE;
				}
				if from_margin.holds(p.at) {
					p.flags |= MARGIN;
				}
			}
			if p.flags & (EDGE | HEAD_EDGE) != EDGE | HEAD_EDGE {
				if to_rect.holds(p.at) {
					p.flags |= INSIDE;
				}
				if to_margin.holds(p.at) {
					p.flags |= MARGIN;
				}
			}
		}
		Self { points, steps: Vec::new(), knob }
	}

	/// `sub_1000B9D1C`: the route's grid points from the tail to the head;
	/// `None` when there is none.
	fn run(&mut self, from: &Area, to: &Area, ends: &Ends) -> Option<Vec<[i64; 2]>> {
		let mut open: Vec<usize> = Vec::new();
		for d in ORDER {
			let start = self.alloc(Step {
				point:  to.edge[d],
				dir:    d,
				passed: false,
				parent: None,
				raw:    Cost::default(),
				cost:   Cost::default(),
				key:    Cost::default(),
				goal:   false,
				walk:   false,
			});
			let step = self.walk(start, d, to.port[d])?;
			let h = self.estimate(step, from);
			self.steps[step].key = self.steps[step].cost.plus(h);
			open.push(step);
		}
		// Freeform heapifies the starts by address before ordering by cost.
		make_heap(&mut open, |a, b| a < b);
		let near_head =
			ends.head_side && manhattan(ends.head_outset, self.points[self.knob].at) <= 219;
		let mut goal = None;
		for _ in 0..LIMIT {
			let steps = &self.steps;
			let Some(current) = pop_heap(&mut open, |a, b| steps[b].key.before(&steps[a].key)) else {
				break;
			};
			if self.steps[current].goal {
				goal = Some(current);
				break;
			}
			let (point, dir) = (self.steps[current].point, self.steps[current].dir);
			let dead_end = ORDER
				.into_iter()
				.all(|d| d == OPPOSITE[dir] || self.points[point].next[d].is_none());
			for d in ORDER {
				if d == OPPOSITE[dir] && !dead_end {
					continue;
				}
				let Some(mut child) = self.child(current, self.points[point].next[d], d, false) else {
					continue;
				};
				if self.steps[child].passed || near_head {
					let flags = self.points[self.steps[child].point].flags;
					if ends.tail_side && flags & TAIL_MAGNET != 0 {
						self.steps[child].goal = true;
					} else if flags & PORT != 0 {
						for e in ORDER {
							if e != d && self.steps[child].point == from.port[e] {
								child = self.walk(child, OPPOSITE[e], from.edge[e])?;
								self.steps[child].goal = true;
								break;
							}
						}
					}
				}
				let h = if self.steps[child].goal {
					Cost::default()
				} else {
					self.estimate(child, from)
				};
				self.steps[child].key = self.steps[child].cost.plus(h);
				open.push(child);
				let steps = &self.steps;
				sift_up(&mut open, |a, b| steps[b].key.before(&steps[a].key));
			}
		}
		let mut points = Vec::new();
		let mut step = Some(goal?);
		while let Some(s) = step {
			points.push(self.points[self.steps[s].point].at);
			step = self.steps[s].parent;
		}
		Some(points)
	}

	fn alloc(&mut self, step: Step) -> usize {
		self.steps.push(step);
		self.steps.len() - 1
	}

	/// `sub_1000BE684`: the route from `step` straight on in `dir` until
	/// `target`; `None` when the grid ends first.
	fn walk(&mut self, mut step: usize, dir: usize, target: usize) -> Option<usize> {
		self.steps[step].walk = true;
		while self.steps[step].point != target {
			let next = self.points[self.steps[step].point].next[dir];
			step = self.child(step, next, dir, true)?;
		}
		Some(step)
	}

	/// `sub_1000BE480`: the route `parent` continued to `point` in `dir`.
	fn child(
		&mut self,
		parent: usize,
		point: Option<usize>,
		dir: usize,
		walk: bool,
	) -> Option<usize> {
		let point = point?;
		let p = &self.steps[parent];
		let from = &self.points[p.point];
		let to = &self.points[point];
		let raw = p.raw;
		let mut penalty = raw.penalty;
		if !p.passed && dir == p.dir && dir >= 2 {
			penalty += 5.0;
		}
		let mut bends = raw.bends;
		if dir != p.dir {
			if from.flags & KNOB != 0 {
				penalty -= 20.0;
			}
			bends += if dir == OPPOSITE[p.dir] { 2 } else { 1 };
		}
		let mut revisit = raw.revisit;
		let mut ancestor = Some(parent);
		while let Some(a) = ancestor {
			if self.steps[a].point == point {
				revisit = true;
				break;
			}
			ancestor = self.steps[a].parent;
		}
		let raw = Cost {
			revisit,
			inside: to.flags & INSIDE != 0 || raw.inside,
			bends,
			margin: raw.margin + i64::from(!walk && to.flags & MARGIN != 0),
			detour: 0.0,
			length: raw.length + manhattan(from.at, to.at) as f64,
			penalty,
		};
		let passed = p.passed || to.flags & KNOB != 0;
		let child = self.alloc(Step {
			point,
			dir,
			passed,
			parent: Some(parent),
			raw,
			cost: raw,
			key: raw,
			goal: false,
			walk,
		});
		let cost = Cost { detour: self.detour(child), ..raw };
		self.steps[child].cost = cost;
		self.steps[child].key = cost;
		Some(child)
	}

	/// `sub_1000BE380`: how far the route doubles back on each axis, its
	/// straight walks out of and into shapes aside.
	fn detour(&self, step: usize) -> f64 {
		let [mut down, mut up, mut left, mut right] = [0.0; 4];
		let mut child = step;
		while let Some(parent) = self.steps[child].parent {
			if !(self.steps[child].walk && self.steps[parent].walk) {
				let a = self.points[self.steps[child].point].at;
				let b = self.points[self.steps[parent].point].at;
				let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
				match (dx, dy) {
					(0, dy) if dy > 0 => down += dy as f64,
					(0, dy) if dy < 0 => up -= dy as f64,
					(dx, 0) if dx > 0 => right += dx as f64,
					(dx, 0) if dx < 0 => left -= dx as f64,
					_ => {},
				}
			}
			child = parent;
		}
		left.min(right) + down.min(up)
	}

	/// `sub_1000BEBA0`: the best estimate of the rest of the route over the
	/// tail area's four ports (the later of equal ones).
	fn estimate(&self, step: usize, from: &Area) -> Cost {
		ORDER.into_iter().fold(Cost::WORST, |best, d| {
			let candidate = self.estimate_via(step, from, d);
			if best.before(&candidate) {
				best
			} else {
				candidate
			}
		})
	}

	/// `sub_1000BE8F0`: the estimate to the tail through port `d`: bends and
	/// length, past the knob first when it is still ahead, flagged when the
	/// way runs through a shape.
	fn estimate_via(&self, step: usize, from: &Area, d: usize) -> Cost {
		let s = &self.steps[step];
		let at = &self.points[s.point];
		let port = &self.points[from.port[d]];
		let knob = &self.points[self.knob];
		let mut out = Cost::default();
		if s.passed || at.flags & KNOB != 0 {
			out.length = manhattan(at.at, port.at) as f64;
			out.bends = bends(at.at, s.dir, port.at, d);
		} else {
			out.length = (manhattan(at.at, knob.at) + manhattan(knob.at, port.at)) as f64;
			out.bends = ORDER
				.into_iter()
				.map(|a| bends(at.at, s.dir, knob.at, a) + bends(knob.at, OPPOSITE[a], port.at, d))
				.min()
				.unwrap_or(i64::MAX);
		}
		let blocked = (!s.passed && knob.flags & INSIDE != 0)
			|| port.flags & INSIDE != 0
			|| self.points[from.edge[d]].flags & INSIDE != 0;
		out.inside = blocked;
		out
	}
}

/// `sub_1000BD450`: where routes cross `area`'s edges, per direction: the
/// grid point the center's line reaches on the edge, added between its
/// neighbors when no line crosses there; the outset point at a side magnet.
fn edges(
	points: &mut Vec<Point>,
	area: &mut Area,
	center: usize,
	head: bool,
	side: bool,
	outset: usize,
) {
	for d in ORDER {
		let mut p = center;
		while area.rect.holds(points[p].at) {
			let Some(next) = points[p].next[d] else {
				break;
			};
			p = next;
		}
		if side {
			p = outset;
		} else {
			let r = area.rect;
			let [cx, cy] = area.center;
			let edge = match d {
				0 => [cx, r.y + r.h],
				1 => [cx, r.y],
				2 => [r.x, cy],
				_ => [r.x + r.w, cy],
			};
			if points[p].at != edge {
				let o = OPPOSITE[d];
				let inner = points[p].next[o];
				let new = points.len();
				let mut next = [None; 4];
				next[d] = Some(p);
				next[o] = inner;
				points.push(Point { at: edge, next, flags: 0 });
				if let Some(inner) = inner {
					points[inner].next[d] = Some(new);
				}
				points[p].next[o] = Some(new);
				p = new;
			}
		}
		let flags = points[p].flags & !(EDGE | HEAD_EDGE);
		points[p].flags = flags | EDGE | if head { HEAD_EDGE } else { 0 };
		area.edge[d] = p;
	}
}

/// `sub_100143F68`.
const fn manhattan(a: [i64; 2], b: [i64; 2]) -> i64 {
	(a[0] - b[0]).abs() + (a[1] - b[1]).abs()
}

/// `sub_1000BE734`: the bends a route at `at` heading `dir` needs to arrive
/// at `target` through a port facing `side` (moving against it).
fn bends(at: [i64; 2], dir: usize, target: [i64; 2], side: usize) -> i64 {
	let into = OPPOSITE[side];
	let dot = |d: usize, v: [i64; 2]| STEP[d][0] * v[0] + STEP[d][1] * v[1];
	let ahead = [target[0] - at[0], target[1] - at[1]];
	let behind = [at[0] - target[0], at[1] - target[1]];
	if at == target {
		return if dir == into {
			0
		} else if dir == side {
			4
		} else {
			1
		};
	}
	let vertical = |d: usize| STEP[d][0] == 0;
	let horizontal = |d: usize| STEP[d][1] == 0;
	if dir == into {
		if dot(dir, ahead) < 0 {
			return 4;
		}
		if (at[0] == target[0] && vertical(dir)) || (at[1] == target[1] && horizontal(dir)) {
			return 0;
		}
		return 2;
	}
	if dir == side {
		if (at[0] == target[0] && vertical(side)) || (at[1] == target[1] && horizontal(side)) {
			return 4;
		}
		return 2;
	}
	if dot(dir, ahead) >= 0 && dot(side, behind) >= 0 {
		1
	} else {
		3
	}
}

/// libc++ `std::make_heap` with `comp` (`__sift_down` from the last parent).
fn make_heap(v: &mut [usize], comp: impl Fn(usize, usize) -> bool) {
	let n = v.len();
	if n > 1 {
		for start in (0..=(n - 2) / 2).rev() {
			sift_down(v, &comp, start);
		}
	}
}

/// libc++ `std::__sift_down`.
fn sift_down(v: &mut [usize], comp: &impl Fn(usize, usize) -> bool, mut start: usize) {
	let len = v.len();
	if len < 2 || (len - 2) / 2 < start {
		return;
	}
	let mut child = 2 * start + 1;
	if child + 1 < len && comp(v[child], v[child + 1]) {
		child += 1;
	}
	if comp(v[child], v[start]) {
		return;
	}
	let top = v[start];
	loop {
		v[start] = v[child];
		start = child;
		if (len - 2) / 2 < child {
			break;
		}
		child = 2 * child + 1;
		if child + 1 < len && comp(v[child], v[child + 1]) {
			child += 1;
		}
		if comp(v[child], top) {
			break;
		}
	}
	v[start] = top;
}

/// libc++ `std::pop_heap` (Floyd's sift down, then `__sift_up`) and
/// `pop_back`.
fn pop_heap(v: &mut Vec<usize>, comp: impl Fn(usize, usize) -> bool) -> Option<usize> {
	let len = v.len();
	if len > 1 {
		let top = v[0];
		let mut hole = 0;
		let mut child = 0;
		loop {
			let mut index = hole + child + 1;
			child = 2 * child + 1;
			if child + 1 < len && comp(v[index], v[index + 1]) {
				index += 1;
				child += 1;
			}
			v[hole] = v[index];
			hole = index;
			if child > (len - 2) / 2 {
				break;
			}
		}
		if hole == len - 1 {
			v[hole] = top;
		} else {
			v[hole] = v[len - 1];
			v[len - 1] = top;
			sift_up(&mut v[..=hole], comp);
		}
	}
	v.pop()
}

/// libc++ `std::__sift_up` of the last element.
fn sift_up(v: &mut [usize], comp: impl Fn(usize, usize) -> bool) {
	let len = v.len();
	if len < 2 {
		return;
	}
	let mut parent = (len - 2) / 2;
	let mut last = len - 1;
	if !comp(v[parent], v[last]) {
		return;
	}
	let item = v[last];
	loop {
		v[last] = v[parent];
		last = parent;
		if parent == 0 {
			break;
		}
		parent = (parent - 1) / 2;
		if !comp(v[parent], item) {
			break;
		}
	}
	v[last] = item;
}

#[cfg(test)]
mod tests {
	use super::*;

	fn free(x: f64, y: f64) -> End {
		End { point: DVec2::new(x, y), magnet: Magnet::None, target: None }
	}

	fn axis_aligned(points: &[DVec2]) -> bool {
		points
			.array_windows()
			.all(|&[a, b]| a.x == b.x || a.y == b.y)
	}

	#[test]
	fn free_ends_turn_through_the_knob() {
		let route = route(&free(0.0, 0.0), DVec2::new(50.0, 50.0), &free(100.0, 100.0)).unwrap();
		// Vertical legs at the ends and the middle leg through the knob: the
		// search charges each straight horizontal step before the knob.
		assert_eq!(route, [
			DVec2::new(0.0, 0.0),
			DVec2::new(0.0, 50.0),
			DVec2::new(100.0, 50.0),
			DVec2::new(100.0, 100.0)
		]);
	}

	#[test]
	fn a_knob_near_an_end_or_ends_near_each_other_skip_the_search() {
		let straight = route(&free(0.0, 0.0), DVec2::new(5.0, 5.0), &free(100.0, 0.0)).unwrap();
		assert_eq!(straight, [DVec2::ZERO, DVec2::new(100.0, 0.0)]);
		let loop_ = route(&free(0.0, 0.0), DVec2::new(40.0, 30.0), &free(5.0, 0.0)).unwrap();
		assert_eq!(loop_, [
			DVec2::ZERO,
			DVec2::new(0.0, 30.0),
			DVec2::new(40.0, 30.0),
			DVec2::new(40.0, 0.0),
			DVec2::new(5.0, 0.0)
		]);
	}

	#[test]
	fn attached_ends_leave_their_shape_from_an_edge() {
		let target = Target { lo: DVec2::ZERO, hi: DVec2::new(100.0, 60.0), turned: false };
		let tail =
			End { point: DVec2::new(50.0, 30.0), magnet: Magnet::Center, target: Some(target) };
		let route = route(&tail, DVec2::new(220.0, 120.0), &free(300.0, 200.0)).unwrap();
		assert!(axis_aligned(&route), "{route:?}");
		let first = route[0];
		let on_edge = (first.x == 100.0 && first.y == 30.0) || (first.x == 50.0 && first.y == 60.0);
		assert!(on_edge, "starts at the right or bottom edge's middle: {route:?}");
		assert_eq!(*route.last().unwrap(), DVec2::new(300.0, 200.0));
		let inside = |p: DVec2| p.x > 0.0 && p.x < 100.0 && p.y > 0.0 && p.y < 60.0;
		assert!(route.array_windows().all(|&[a, b]| !inside((a + b) * 0.5)), "{route:?}");
	}
}
