// The backdrop of a model render (VRML Background, ISO/IEC 14772-1 6.5),
// drawn first over the whole render, opaque: a sky sphere, the ground
// partial sphere in front of it and a panorama cube in front of both, all
// infinitely far, so a pixel's color depends on its view direction only
// (turned into the backdrop's frame; translation never shows). Colors are
// as written and stored as they are: not lit, not fogged.
//
// Sky colors run from the zenith (+y) down through their angles, linear
// between, the last one below the last angle. Ground colors run from the
// nadir (-y) up; the ground ends at its last angle. Each panorama face is
// upright as seen from the center (the top with +z up, the bottom with -z
// up); its alpha shows the spheres behind.

struct Backdrop {
	// Clip space -> model space.
	unclip: mat4x4<f32>,
	// Rows of model space -> the backdrop's frame.
	turn_x: vec4<f32>,
	turn_y: vec4<f32>,
	turn_z: vec4<f32>,
	// xyz: the way the view looks, model space.
	ahead:  vec4<f32>,
	// x: sky bands, y: ground bands (first in `bands` after the sky's).
	counts: vec4<f32>,
	// 1 per face with an image: front, back, left, right; top, bottom.
	faces_a: vec4<f32>,
	faces_b: vec4<f32>,
}

@group(0) @binding(0) var<uniform> b: Backdrop;
// rgb: color, w: angle from the zenith (sky) or nadir (ground), radians.
@group(0) @binding(1) var<storage, read> bands: array<vec4<f32>>;
@group(0) @binding(2) var front_map: texture_2d<f32>;
@group(0) @binding(3) var back_map: texture_2d<f32>;
@group(0) @binding(4) var left_map: texture_2d<f32>;
@group(0) @binding(5) var right_map: texture_2d<f32>;
@group(0) @binding(6) var top_map: texture_2d<f32>;
@group(0) @binding(7) var bottom_map: texture_2d<f32>;
@group(0) @binding(8) var face_sampler: sampler;

const PI: f32 = 3.14159265;

struct Out {
	@builtin(position) position: vec4<f32>,
	// Normalized device coordinates, y up.
	@location(0) ndc: vec2<f32>,
}

// A triangle covering the render.
@vertex
fn vs_backdrop(@builtin(vertex_index) i: u32) -> Out {
	let ndc = vec2<f32>(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0);
	return Out(vec4<f32>(ndc, 0.0, 1.0), ndc);
}

// The color at `angle` along the `count` bands from `first`, linear between
// them, the last one past the last band. Angles do not decrease: a binary
// search finds the first band past the first whose angle is at least
// `angle`, and the color mixes it with the one before.
fn along(first: u32, count: u32, angle: f32) -> vec3<f32> {
	// Most sky directions lie past its final band. Reuse that read as
	// the search's upper endpoint when interpolation is needed.
	var next = bands[first + count - 1u];
	if count == 1u || !(angle <= next.w) {
		return next.rgb;
	}
	var lo = 1u;
	var hi = count - 1u;
	while lo < hi {
		let mid = (lo + hi) / 2u;
		let band = bands[first + mid];
		if angle <= band.w {
			hi = mid;
			next = band;
		} else {
			lo = mid + 1u;
		}
	}
	let prev = bands[first + lo - 1u];
	let t = clamp((angle - prev.w) / max(next.w - prev.w, 1e-6), 0.0, 1.0);
	return mix(prev.rgb, next.rgb, t);
}

// The spheres' color in unit direction `d` (backdrop frame).
fn spheres(d: vec3<f32>) -> vec3<f32> {
	let sky = u32(b.counts.x);
	let ground = u32(b.counts.y);
	// A single sky band and no spanning ground do not depend on direction.
	if sky <= 1u && ground <= 1u {
		if sky == 1u {
			return bands[0].rgb;
		}
		return vec3<f32>(0.0);
	}
	let zenith = acos(clamp(d.y, -1.0, 1.0));
	let nadir = PI - zenith;
	// Ground replaces sky completely: do not search or mix hidden sky bands.
	if ground > 1u && nadir <= bands[sky + ground - 1u].w {
		return along(sky, ground, nadir);
	}
	if sky > 0u {
		return along(0u, sky, zenith);
	}
	return vec3<f32>(0.0);
}

// The cube face direction `d` (backdrop frame) looks at: 0 front (-z),
// 1 back (+z), 2 left (-x), 3 right (+x), 4 top (+y), 5 bottom (-y).
fn face_of(d: vec3<f32>) -> u32 {
	let a = abs(d);
	if a.z >= a.x && a.z >= a.y {
		return select(1u, 0u, d.z < 0.0);
	}
	if a.x >= a.y {
		return select(3u, 2u, d.x < 0.0);
	}
	return select(5u, 4u, d.y > 0.0);
}

// Where direction `d` meets face `face`'s image (origin top-left).
fn face_uv(face: u32, d: vec3<f32>) -> vec2<f32> {
	var right = vec2<f32>(0.0);
	switch face {
		case 0u: { right = vec2<f32>(d.x, -d.y) / max(-d.z, 1e-6); }
		case 1u: { right = vec2<f32>(-d.x, -d.y) / max(d.z, 1e-6); }
		case 2u: { right = vec2<f32>(-d.z, -d.y) / max(-d.x, 1e-6); }
		case 3u: { right = vec2<f32>(d.z, -d.y) / max(d.x, 1e-6); }
		case 4u: { right = vec2<f32>(d.x, -d.z) / max(d.y, 1e-6); }
		default: { right = vec2<f32>(d.x, d.z) / max(-d.y, 1e-6); }
	}
	return right * 0.5 + 0.5;
}

fn has_face(face: u32) -> bool {
	if face < 4u {
		return b.faces_a[face] > 0.5;
	}
	return b.faces_b[face - 4u] > 0.5;
}

// Face `face`'s premultiplied texel at `uv`, gradients `dx`, `dy`.
fn face_texel(face: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec4<f32> {
	switch face {
		case 0u: { return textureSampleGrad(front_map, face_sampler, uv, dx, dy); }
		case 1u: { return textureSampleGrad(back_map, face_sampler, uv, dx, dy); }
		case 2u: { return textureSampleGrad(left_map, face_sampler, uv, dx, dy); }
		case 3u: { return textureSampleGrad(right_map, face_sampler, uv, dx, dy); }
		case 4u: { return textureSampleGrad(top_map, face_sampler, uv, dx, dy); }
		default: { return textureSampleGrad(bottom_map, face_sampler, uv, dx, dy); }
	}
}

@fragment
fn fs_backdrop(in: Out) -> @location(0) vec4<f32> {
	let panorama = any(b.faces_a > vec4<f32>(0.5)) || any(b.faces_b.xy > vec2<f32>(0.5));
	// Uniform flat backdrops need neither a view ray nor spherical angles.
	if !panorama && u32(b.counts.x) <= 1u && u32(b.counts.y) <= 1u {
		return vec4<f32>(clamp(spheres(vec3<f32>(0.0)), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
	}
	// Two points the pixel shows, in whichever depth order the projection
	// keeps: the ray between them, pointing away from the eye.
	let p0 = b.unclip * vec4<f32>(in.ndc, 0.25, 1.0);
	let p1 = b.unclip * vec4<f32>(in.ndc, 0.75, 1.0);
	let span = p1.xyz / p1.w - p0.xyz / p0.w;
	let ray = select(span, -span, dot(span, b.ahead.xyz) < 0.0);
	let turned = vec3<f32>(dot(b.turn_x.xyz, ray), dot(b.turn_y.xyz, ray), dot(b.turn_z.xyz, ray));
	let d = normalize(turned);
	var color = spheres(d);
	// The uniform face mask skips all cube work when there is no panorama.
	if panorama {
		// Gradients remain in uniform control flow and continuous across
		// the cube's edges, before choosing a face per fragment.
		let dx = dpdx(d);
		let dy = dpdy(d);
		let face = face_of(d);
		if has_face(face) {
			let uv = face_uv(face, d);
			let gx = face_uv(face, d + dx) - uv;
			let gy = face_uv(face, d + dy) - uv;
			let texel = face_texel(face, uv, gx, gy);
			color = texel.rgb + color * (1.0 - texel.a);
		}
	}
	return vec4<f32>(clamp(color, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
