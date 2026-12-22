// Draws a deferred tile using Skia's Perlin noise at float precision, then
// folds color space conversions and a color matrix over the quantized
// 8-bit premultiplied noise as straight colors. Output: premultiplied sRGB.
// Parameters: `TurbulenceParams` (gpu_types.rs), built by turbulence.rs.

const FRACTAL: u32 = 1u;
const STITCH: u32 = 2u;
const LINEAR: u32 = 4u;
const MATRIX: u32 = 8u;
const MATRIX_LINEAR: u32 = 16u;

struct Turbulence {
	offset:    vec2<f32>,
	scale:     f32,
	octaves:   u32,
	freq:      vec2<f32>,
	stitch:    vec2<f32>,
	flags:     u32,
	pad0:      u32,
	pad1:      u32,
	pad2:      u32,
	matrix:    mat4x4<f32>,
	bias:      vec4<f32>,
	selector:  array<vec4<u32>, 16>,
	gradients: array<vec4<u32>, 256>,
}

@group(0) @binding(0) var<uniform> u: Turbulence;

// One triangle over the whole target.
@vertex
fn vs_turbulence(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
	let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
	return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}

fn noise_selector(i: u32) -> vec4u {
	return u.selector[i];
}

fn noise_gradient(i: u32) -> vec4u {
	return u.gradients[i];
}

fn unpremultiply(c: vec4<f32>) -> vec4<f32> {
	if c.a == 0.0 {
		return vec4<f32>(0.0);
	}
	return vec4<f32>(c.rgb / c.a, c.a);
}

fn to_srgb(c: vec3<f32>) -> vec3<f32> {
	let x = saturate(c);
	return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, x * 12.92, x <= vec3<f32>(0.0031308));
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
	let x = saturate(c);
	return select(pow((x + 0.055) / 1.055, vec3<f32>(2.4)), x / 12.92, x <= vec3<f32>(0.04045));
}

@fragment
fn fs_turbulence(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
	let p = ((u.offset + pos.xy) / u.scale + 0.5) * u.freq;
	let c0 = noise(p, u.stitch, u.octaves, (u.flags & STITCH) != 0u, (u.flags & FRACTAL) != 0u);
	let stored = floor(vec4f(c0.rgb * c0.a, c0.a) * 255.0 + 0.5) / 255.0;
	// With neither filter, the premultiplied bytes go straight to the RGBA8 target.
	if (u.flags & (LINEAR | MATRIX)) == 0u {
		return stored;
	}
	var c = unpremultiply(stored);
	var linear = (u.flags & LINEAR) != 0u;
	if (u.flags & MATRIX) != 0u {
		let to = (u.flags & MATRIX_LINEAR) != 0u;
		if linear && !to {
			c = vec4<f32>(to_srgb(c.rgb), c.a);
		} else if !linear && to {
			c = vec4<f32>(to_linear(c.rgb), c.a);
		}
		c = saturate(u.matrix * c + u.bias);
		linear = to;
	}
	if linear {
		c = vec4<f32>(to_srgb(c.rgb), c.a);
	}
	return vec4<f32>(c.rgb * c.a, c.a);
}
