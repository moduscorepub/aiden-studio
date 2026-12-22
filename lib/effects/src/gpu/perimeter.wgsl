// `perimeter-gradient()` paint (perimeter.rs): compiled into the primitive
// shader.

// Keep the zero-width border's radius normalization and corner angle local
// to this paint, independent of the shared border implementation.
fn perimeter_paint_radius(r: vec2f) -> vec2f {
	let m = max(r, vec2f(0.0));
	return select(m, vec2f(0.0), m.x <= 0.0 || m.y <= 0.0);
}

fn perimeter_paint_corner_turn(b: f32, a: f32, rk: vec2f) -> f32 {
	let div = select(vec2f(max(0.0, 1e-3), max(0.0, 1e-3)), rk, rk.x > 0.0);
	return atan2(b / div.y, a / div.x) * 0.63661977;
}

// Both perimeter helpers use these radii and arcs. Share them explicitly:
// equal corners need just one Ramanujan square root, not one per corner
// in each helper.
fn perimeter_paint_arcs(a: vec2f, b: vec2f, c: vec2f, d: vec2f) -> vec4f {
	let aa = quarter_arc(a);
	var ab = aa;
	if any(b != a) {
		ab = quarter_arc(b);
	}
	var ac = ab;
	if any(c != b) {
		ac = quarter_arc(c);
	}
	var ad = ac;
	if any(d != c) {
		ad = quarter_arc(d);
	}
	return vec4f(aa, ab, ac, ad);
}

fn perimeter_paint_lengths(extent: vec2f, a: vec2f, b: vec2f, c: vec2f, d: vec2f, arcs: vec4f) -> vec4f {
	return max(vec4f(
		extent.x - a.x - b.x,
		extent.y - b.y - c.y,
		extent.x - c.x - d.x,
		extent.y - d.y - a.y,
	) + (arcs + arcs.yzwx) * 0.5, vec4f(0.0));
}

// The zero-width border position, using the already computed corner arcs.
// Its extent must remain c1 - c0: replacing it with rect.zw changes the
// rounding of corner positions when the rectangle has a nonzero origin.
fn perimeter_paint_at(p: vec2f, rect: vec4f, ra: vec2f, rb: vec2f, rc: vec2f, rd: vec2f, arcs: vec4f) -> vec2f {
	let c0 = rect.xy + vec2f(0.0) * 0.5;
	let c1 = rect.xy + rect.zw - vec2f(0.0) * 0.5;
	// Only a corner's preceding-side half needs a border side length;
	// straight-side positions need none.
	let extent = c1 - c0;
	let da = p - (c0 + ra);
	if !(-da.x <= 0.0 || -da.y <= 0.0) {
		let t = perimeter_paint_corner_turn(-da.y, -da.x, ra);
		let length = max((extent.y - rd.y - ra.y) + (arcs.w + arcs.x) * 0.5, 0.0);
		return select(vec2f(0.0, arcs.x * (t - 0.5)), vec2f(3.0, length - arcs.x * (0.5 - t)), t < 0.5);
	}
	let db = p - vec2f(c1.x - rb.x, c0.y + rb.y);
	if !(-db.y <= 0.0 || db.x <= 0.0) {
		let t = perimeter_paint_corner_turn(db.x, -db.y, rb.yx);
		let length = max((extent.x - ra.x - rb.x) + (arcs.x + arcs.y) * 0.5, 0.0);
		return select(vec2f(1.0, arcs.y * (t - 0.5)), vec2f(0.0, length - arcs.y * (0.5 - t)), t < 0.5);
	}
	let dc = p - (c1 - rc);
	if !(dc.x <= 0.0 || dc.y <= 0.0) {
		let t = perimeter_paint_corner_turn(dc.y, dc.x, rc);
		let length = max((extent.y - rb.y - rc.y) + (arcs.y + arcs.z) * 0.5, 0.0);
		return select(vec2f(2.0, arcs.z * (t - 0.5)), vec2f(1.0, length - arcs.z * (0.5 - t)), t < 0.5);
	}
	let dd = p - vec2f(c0.x + rd.x, c1.y - rd.y);
	if !(dd.y <= 0.0 || -dd.x <= 0.0) {
		let t = perimeter_paint_corner_turn(-dd.x, dd.y, rd.yx);
		let length = max((extent.x - rc.x - rd.x) + (arcs.z + arcs.w) * 0.5, 0.0);
		return select(vec2f(3.0, arcs.w * (t - 0.5)), vec2f(2.0, length - arcs.w * (0.5 - t)), t < 0.5);
	}
	let dist = vec4f(abs(p.y - c0.y), abs(p.x - c1.x), abs(p.y - c1.y), abs(p.x - c0.x));
	var side = 0u;
	var best = dist.x;
	if dist.y < best {
		best = dist.y;
		side = 1u;
	}
	if dist.z < best {
		best = dist.z;
		side = 2u;
	}
	if dist.w < best {
		side = 3u;
	}
	let s = vec4f(p.x - c0.x - ra.x, p.y - c0.y - rb.y, c1.x - rc.x - p.x, c1.y - rd.y - p.y);
	let arc = select(select(arcs.x, arcs.y, side == 1u), select(arcs.z, arcs.w, side == 3u), side >= 2u);
	let straight = select(select(s.x, s.y, side == 1u), select(s.z, s.w, side == 3u), side >= 2u);
	return vec2f(f32(side), arc * 0.5 + straight);
}

// Header: kind, stop count, phase, tiled; then rect, radii (two rows), tile
// rows and ordered stops (offset row, premultiplied color row).
fn perimeter_paint(base: u32, p: vec2f) -> vec4f {
	let header = data[base];
	var local = p;
	if header.w > 0.5 {
		let tile = paint_tile_local(p, data[base + 4u], data[base + 5u], true);
		if tile.z <= 0.0 {
			return vec4f(0.0);
		}
		local = tile.xy;
	}
	// Tile rejection still applies to a solid stop; its perimeter does not.
	if u32(header.y) == 1u {
		return data[base + 7u];
	}
	let rect = data[base + 1u];
	let r0 = data[base + 2u];
	let r1 = data[base + 3u];
	let ra = perimeter_paint_radius(r0.xy - vec2f(0.0) * 0.5);
	let rb = perimeter_paint_radius(r0.zw - vec2f(0.0) * 0.5);
	let rc = perimeter_paint_radius(r1.xy - vec2f(0.0) * 0.5);
	let rd = perimeter_paint_radius(r1.zw - vec2f(0.0) * 0.5);
	let arcs = perimeter_paint_arcs(ra, rb, rc, rd);
	let extent = rect.zw - vec2f(0.0) * 0.5;
	let lengths = perimeter_paint_lengths(extent, ra, rb, rc, rd, arcs);
	let total = dot(lengths, vec4f(1.0));
	var t = 0.0;
	if total > 1e-6 {
		let at = perimeter_paint_at(local, rect, ra, rb, rc, rd, arcs);
		var along = at.y;
		// Keep the original left-to-right additions, without indexed reads
		// or adding zero for sides that precede no further side.
		if at.x > 0.0 { along += lengths.x; }
		if at.x > 1.0 { along += lengths.y; }
		if at.x > 2.0 { along += lengths.z; }
		t = fract(along / total + header.z);
	}
	return sample_gradient_stops(base + 6u, u32(header.y), t, GRADIENT_PREMULTIPLIED_SRGB);
}

// The perimeter's rows follow the registered record's header row.
fn paint_main(pr: Prim, p: vec2f, fp: vec2f) -> vec4f {
	let base = pr.paint + 1u;
	if u32(data[base].y) == 0u {
		return vec4f(0.0);
	}
	return paint_dither(perimeter_paint(base, p), fp);
}
