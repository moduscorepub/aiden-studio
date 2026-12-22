// One pass on straight sRGB; the compositor owns coverage, including window glass.
// v0 = contrast gain, combined brightness/contrast bias, inverse gamma, luma lift.
// v1 = saturation gain, vibrance, warmth.
fn filter_main(q: vec2i, pos: vec4f) -> vec4f {
	let pixel = textureLoad(src, q, 0);
	if pixel.a == 0.0 {
		return pixel;
	}
	let tone = fp.v[0];
	let color = fp.v[1];
	var rgb = pixel.rgb / pixel.a;
	if tone.z != 1.0 {
		rgb = pow(rgb, vec3f(tone.z));
	}
	if tone.w != 0.0 || color.x != 1.0 || color.y != 0.0 {
		let y = dot(rgb, vec3f(0.2126, 0.7152, 0.0722));
		var gain = color.x;
		if color.y != 0.0 {
			// Fully saturated colors already have no headroom.
			let chroma = max(rgb.r, max(rgb.g, rgb.b)) - min(rgb.r, min(rgb.g, rgb.b));
			gain *= 1.0 + color.y * (1.0 - chroma);
		}
		// A parabolic lift changes midtones without shifting black or white.
		rgb = vec3f(y + tone.w * y * (1.0 - y)) + (rgb - y) * gain;
	}
	if tone.x != 1.0 || tone.y != 0.0 {
		rgb = rgb * tone.x + tone.y;
	}
	if color.z != 0.0 {
		rgb *= vec3f(1.0 + color.z, 1.0, 1.0 - color.z);
	}
	return vec4f(clamp(rgb, vec3f(0.0), vec3f(1.0)) * pixel.a, pixel.a);
}
