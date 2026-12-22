// `flux()` paint (flux.rs): a gradient with energy flowing through it toward
// its end, compiled into the primitive shader. Rows after the header: size,
// heat, time; the start color; the end color (straight sRGB).
//
// Every motion repeats over FLUX_LOOP seconds (the noise lattice wraps every
// FLUX_CELLS cells along x and each layer moves a whole number of wraps per
// loop; every pulse is a whole number of cycles), so a looping clock never
// jumps.

const FLUX_LOOP: f32 = 60.0;
const FLUX_CELLS: f32 = 16.0;
const FLUX_TAU: f32 = 6.2831853;

fn flux_wrap_x(x: f32) -> f32 {
	return x - FLUX_CELLS * floor(x / FLUX_CELLS);
}

// A hash of lattice cell `c`, with x already wrapped.
fn flux_hash(c: vec2f) -> f32 {
	return fract(sin(dot(c, vec2f(127.1, 311.7))) * 43758.5453);
}

// Smooth value noise over the wrapped lattice.
fn flux_noise(p: vec2f) -> f32 {
	let i = floor(p);
	let f = fract(p);
	let u = f * f * (3.0 - 2.0 * f);
	let x0 = flux_wrap_x(i.x);
	let x1 = flux_wrap_x(i.x + 1.0);
	let y1 = i.y + 1.0;
	let a = flux_hash(vec2f(x0, i.y));
	let b = flux_hash(vec2f(x1, i.y));
	let c = flux_hash(vec2f(x0, y1));
	let d = flux_hash(vec2f(x1, y1));
	return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// A pulse of `cycles` whole cycles per loop at time `t`, 0–1.
fn flux_pulse(t: f32, cycles: f32) -> f32 {
	return 0.5 + 0.5 * sin(t * FLUX_TAU * cycles / FLUX_LOOP);
}

fn paint_main(pr: Prim, p: vec2f, fp: vec2f) -> vec4f {
	let head = data[pr.paint];
	let row = data[pr.paint + 1u];
	let start = data[pr.paint + 2u];
	let end = data[pr.paint + 3u];
	let size = max(row.xy, vec2f(1.0));
	let heat = clamp(row.z, 0.0, 1.0);
	let t = row.w;
	let local = p - head.zw;
	let uv = clamp(local / size, vec2f(0.0), vec2f(1.0));
	var rgb = mix(start.rgb, end.rgb, smoothstep(0.0, 1.0, uv.x));
	let alpha = mix(start.a, end.a, uv.x);
	if heat > 0.0 {
		// The drift: whole wraps per loop, faster as it heats. Cells are long
		// and flat, so the noise streams along the fill.
		let wraps = 1.0 + floor(heat * heat * 14.0);
		let drift = wraps * FLUX_CELLS / FLUX_LOOP * t;
		let q = vec2f(local.x / 38.0 - drift, local.y / 9.0);
		let n1 = flux_noise(q);
		let n2 = flux_noise(vec2f(2.0 * q.x - drift, 2.0 * q.y + 3.1));
		let n = n1 * 0.65 + n2 * 0.35;
		// Energy: the gradient brightens and dims with the stream.
		let amp = 0.05 + 0.2 * heat;
		rgb = rgb * (1.0 + amp * (n - 0.5) * 2.0);
		// Filaments along the stream's ridges, from the middle heat.
		if heat > 0.25 {
			let ridge = 1.0 - abs(n * 2.0 - 1.0);
			let wisp = pow(ridge, mix(30.0, 10.0, heat)) * smoothstep(0.25, 0.7, heat);
			rgb = mix(rgb, vec3f(1.0), wisp * 0.4);
		}
		// Fire near the top: flames between the colors, rising from the foot,
		// and sparks riding the stream.
		let fire = smoothstep(0.82, 1.0, heat);
		if fire > 0.0 {
			let flame = mix(start.rgb, end.rgb, smoothstep(0.2, 0.9, n + (1.0 - uv.y) * 0.35));
			rgb = mix(rgb, flame, fire * 0.75);
			let s = vec2f(local.x / 7.0 - 6.0 * drift, local.y / 7.0);
			let center = fract(s) - 0.5;
			// Leave the falloff to length and smoothstep near the rim.
			if dot(center, center) < 0.068 {
				let id = floor(s) + vec2f(41.0, 17.0);
				let h = flux_hash(vec2f(flux_wrap_x(id.x), id.y));
				if h >= 0.85 {
					let twinkle = 0.5 + 0.5 * sin(t * FLUX_TAU * 150.0 / FLUX_LOOP + h * FLUX_TAU);
					let spark = smoothstep(0.26, 0.0, length(center)) * twinkle;
					rgb = rgb + vec3f(1.0, 0.86, 0.6) * spark * fire;
				}
			}
		}
		// The front: a bright edge where the fill stops, pulsing with heat.
		let front = smoothstep(size.x - 22.0, size.x, local.x);
		if front > 0.0 {
			let pulse = 0.7 + 0.3 * flux_pulse(t, 30.0 + 60.0 * floor(heat * 3.0));
			rgb = mix(rgb, vec3f(1.0), front * (0.12 + 0.3 * heat) * pulse);
		}
	}
	let c = clamp(vec4f(rgb, alpha), vec4f(0.0), vec4f(1.0));
	return paint_dither(vec4f(c.rgb * c.a, c.a), fp);
}
