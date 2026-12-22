// `ripple()` pass (ripple.rs), a spatial registered filter: v4 = center,
// time, amplitude; v7 = angular frequency, decay, speed.

fn ripple(device: vec2f) -> vec4f {
	let original = textureLoad(src, vec2i(device), 0);
	let speed = fp.v[7].z;
	if speed <= 0.0 || fp.v[4].z <= 0.0 || fp.v[4].w == 0.0 {
		return original;
	}
	let local = spatial_local(device);
	if local.z <= 1e-6 {
		return original;
	}
	let delta = local.xy - fp.v[4].xy;
	let distance = length(delta);
	let age = fp.v[4].z - distance / speed;
	if age <= 0.0 || distance <= 1e-6 {
		return original;
	}
	// Finite propagation and temporal decay from Apple's public WWDC24
	// ripple sample; no private filter behavior is assumed.
	let amount = fp.v[4].w * sin(fp.v[7].x * age) * exp(-max(fp.v[7].y, 0.0) * age);
	return spatial_sample_local(local.xy + delta * (amount / distance));
}

fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	return ripple(pos.xy);
}
