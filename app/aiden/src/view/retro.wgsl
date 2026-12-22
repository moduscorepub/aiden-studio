// CSS `retro()`'s filter pass ([`crate::view::retro`]). v0 = (pixel size in
// logical px, color levels per channel, scanline strength); v14 = (used
// extent in device px, device px per logical px, passes). Each block of the
// pixel grid takes the color at its center, quantized to the levels through a
// 4×4 ordered dither over the grid, and its last rows (a third of it, at
// least one) dim by the scanline strength; without a grid every other device
// row dims.

// The 4×4 Bayer threshold (0–15) of grid cell `p`: the bits of `x ^ y` and
// `y`, interleaved and reversed.
fn retro_bayer(p: vec2i) -> f32 {
	let x = p.x & 3;
	let y = p.y & 3;
	let v = x ^ y;
	return f32(((v & 1) << 3u) | ((y & 1) << 2u) | (v & 2) | ((y & 2) >> 1u));
}

fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	let ext = vec2f(fp.v[14].xy);
	let size = max(1, i32(round(fp.v[0].x * fp.v[14].z)));
	let cell = q / size;
	let origin = cell * size;
	// The block's center, inside the used extent: a linear tap there
	// averages the texels around it.
	let center = min(vec2f(origin) + 0.5 * f32(size), ext - 0.5);
	let s = textureSampleLevel(src, lin, center / vec2f(textureDimensions(src)), 0.0);
	if s.a <= 0.0 {
		return vec4f(0.0);
	}
	let steps = max(round(fp.v[0].y), 2.0) - 1.0;
	let t = (retro_bayer(cell) + 0.5) / 16.0;
	let c = clamp(floor(s.rgb / s.a * steps + t) / steps, vec3f(0.0), vec3f(1.0));
	let row = q.y - origin.y;
	let dim = select(row >= size - max(1, size / 3), (q.y & 1) == 1, size == 1);
	let lit = select(1.0, 1.0 - clamp(fp.v[0].z, 0.0, 1.0), dim);
	return vec4f(c * lit * s.a, s.a);
}
