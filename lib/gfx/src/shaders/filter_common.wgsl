// The filter bind group and full-target vertex stage every filter pipeline
// shares: built-in passes (`filter.wgsl`), graph primitives (`filter_graph.wgsl`),
// and registered filters (`filter_custom.wgsl`, with `filter_spatial.wgsl` for spatial ones).

struct FParams {
	mode: u32,
	n: i32,
	flags: u32,
	row: u32,
	v: array<vec4f, 15>,
};

@group(0) @binding(0) var<uniform> fp: FParams;
@group(0) @binding(1) var lin: sampler;
@group(0) @binding(5) var<storage, read> data: array<vec4f>;
@group(1) @binding(0) var src: texture_2d<f32>;
@group(2) @binding(0) var aux: texture_2d<f32>;
fn filter_unpremul(c: vec4f) -> vec4f {
	if c.a <= 0.0 {
		return vec4f(0.0);
	}
	return vec4f(c.rgb / c.a, c.a);
}

@vertex
fn vs_full(@builtin(vertex_index) v: u32) -> @builtin(position) vec4f {
	let x = f32((v << 1u) & 2u);
	let y = f32(v & 2u);
	return vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}
