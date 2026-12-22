// `dissolve()` pass (dissolve.rs), a spatial registered filter: v4 =
// progress, then the seed's low and high 16 bits.

// PCG hash.
fn pcg_hash(x: u32) -> u32 {
	let s = x * 747796405u + 2891336453u;
	let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;
	return (w >> 22u) ^ w;
}

// `pcg_hash` as a fraction in [0, 1) (24 bits).
fn hash_unit(x: u32) -> f32 {
	return f32(pcg_hash(x) >> 8u) / 16777216.0;
}

fn snapshot_dissolve(device: vec2f) -> vec4f {
	let progress = clamp(fp.v[4].x, 0.0, 1.0);
	let original = textureLoad(src, vec2i(device), 0);
	// Seeded two-local-pixel grains stay attached to the snapshot under
	// scrolling, transforms and high-DPI rasterization.
	let local = spatial_local(device);
	let seed = u32(fp.v[4].y) | (u32(fp.v[4].z) << 16u);
	let cell = vec2i(floor(local.xy * 0.5));
	let key = bitcast<u32>(cell.x) ^ pcg_hash(bitcast<u32>(cell.y)) ^ seed;
	let noise = 0.035 + 0.93 * hash_unit(key);
	// Branchless: progress 0 and an invalid plane keep the source, progress
	// 1 clears it (the grain math above is then unused).
	let keep = select(smoothstep(progress - 0.035, progress + 0.035, noise), 1.0, progress <= 0.0 || local.z <= 1e-6);
	return original * select(keep, 0.0, progress >= 1.0);
}

fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	return snapshot_dissolve(pos.xy);
}
