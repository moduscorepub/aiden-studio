// CSS `drain()`'s filter pass ([`crate::view::drain`]). v0.x = the reveal
// (0–1); v1 = its ring's color (premultiplied); v14 = (used extent in device
// px, device px per logical px, passes). Outside a circle around the middle
// the content shows in grey; inside it, whose radius is the reveal times the
// half diagonal (1 reaches the corners), it shows as it is, ringed by a
// hairline.
fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	let clear = textureLoad(src, q, 0);
	let ext = fp.v[14].xy;
	let scale = max(fp.v[14].z, 1.0);
	let p = vec2f(q) + 0.5;

	// The revealed circle, antialiased over a device px.
	let half = 0.5 * ext;
	let reveal = clamp(fp.v[0].x, 0.0, 1.0);
	let edge = length(p - half) - reveal * length(half);
	let inside = clamp(0.5 - edge, 0.0, 1.0);
	let grey = vec4f(vec3f(dot(clear.rgb, vec3f(0.2126, 0.7152, 0.0722))), clear.a);
	var out = mix(grey, clear, inside);

	// A logical px of hairline rings the circle while it grows.
	if reveal > 0.0 {
		let ring = clamp(1.0 - abs(edge) / scale, 0.0, 1.0) * fp.v[1];
		out = ring + out * (1.0 - ring.a);
	}
	return out;
}
