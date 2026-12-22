// CSS Compositing and Blending. The inputs and output are premultiplied;
// only the blend function B sees straight colors in the working color space.

fn blend_lum(c: vec3f) -> f32 {
	return dot(c, vec3f(0.3, 0.59, 0.11));
}

fn blend_sat(c: vec3f) -> f32 {
	return max(max(c.r, c.g), c.b) - min(min(c.r, c.g), c.b);
}

fn blend_set_sat(c: vec3f, s: f32) -> vec3f {
	let lo = min(min(c.r, c.g), c.b);
	let range = blend_sat(c);
	if range == 0.0 {
		return vec3f(0.0);
	}
	return (c - lo) * (s / range);
}

fn blend_set_lum(c: vec3f, l: f32) -> vec3f {
	var result = c + (l - blend_lum(c));
	let lo = min(min(result.r, result.g), result.b);
	let hi = max(max(result.r, result.g), result.b);
	if lo < 0.0 {
		result = l + (result - l) * (l / (l - lo));
	}
	if hi > 1.0 {
		result = l + (result - l) * ((1.0 - l) / (hi - l));
	}
	return clamp(result, vec3f(0.0), vec3f(1.0));
}

fn blend_hard_light(d: vec3f, s: vec3f) -> vec3f {
	return select(1.0 - 2.0 * (1.0 - d) * (1.0 - s), 2.0 * d * s, s <= vec3f(0.5));
}

fn blend_dodge(d: f32, s: f32) -> f32 {
	if d == 0.0 { return 0.0; }
	if s == 1.0 { return 1.0; }
	return min(1.0, d / (1.0 - s));
}

fn blend_burn(d: f32, s: f32) -> f32 {
	if d == 1.0 { return 1.0; }
	if s == 0.0 { return 0.0; }
	return 1.0 - min(1.0, (1.0 - d) / s);
}

fn blend_color(mode: u32, d: vec3f, s: vec3f) -> vec3f {
	switch mode {
		case 1u: { return d * s; } // multiply
		case 2u: { return d + s - d * s; } // screen
		case 3u: { return blend_hard_light(s, d); } // overlay
		case 4u: { return min(d, s); } // darken
		case 5u: { return max(d, s); } // lighten
		case 6u: { return vec3f(blend_dodge(d.r, s.r), blend_dodge(d.g, s.g), blend_dodge(d.b, s.b)); }
		case 7u: { return vec3f(blend_burn(d.r, s.r), blend_burn(d.g, s.g), blend_burn(d.b, s.b)); }
		case 8u: { return blend_hard_light(d, s); }
		case 9u: { // soft-light
			let curve = select(sqrt(d), ((16.0 * d - 12.0) * d + 4.0) * d, d <= vec3f(0.25));
			return select(d + (2.0 * s - 1.0) * (curve - d), d - (1.0 - 2.0 * s) * d * (1.0 - d), s <= vec3f(0.5));
		}
		case 10u: { return abs(d - s); } // difference
		case 11u: { return d + s - 2.0 * d * s; } // exclusion
		case 12u: { return blend_set_lum(blend_set_sat(s, blend_sat(d)), blend_lum(d)); } // hue
		case 13u: { return blend_set_lum(blend_set_sat(d, blend_sat(s)), blend_lum(d)); } // saturation
		case 14u: { return blend_set_lum(s, blend_lum(d)); } // color
		case 15u: { return blend_set_lum(d, blend_lum(s)); } // luminosity
		default: { return s; } // normal
	}
}

// The source term of (1 - Ad) Cs + As Ad B(Cd/Ad, Cs/As) + (1 - As) Cd.
// A layer uses ordinary OVER for the last term and alpha, preserving the
// destination's coverage per sample when its backdrop was read resolved.
fn css_blend_source(mode: u32, src: vec4f, dst: vec4f) -> vec4f {
	if src.a == 0.0 || dst.a == 0.0 || mode == 0u {
		return src;
	}
	if mode == 1u {
		return vec4f(src.rgb * (vec3f(1.0 - dst.a) + dst.rgb), src.a);
	}
	let s = clamp(src.rgb / src.a, vec3f(0.0), vec3f(1.0));
	let d = clamp(dst.rgb / dst.a, vec3f(0.0), vec3f(1.0));
	return vec4f(src.rgb * (1.0 - dst.a) + (src.a * dst.a) * blend_color(mode, d, s), src.a);
}

fn css_blend(mode: u32, src: vec4f, dst: vec4f) -> vec4f {
	if mode == 16u {
		return min(src + dst, vec4f(1.0));
	}
	return css_blend_source(mode, src, dst) + (1.0 - src.a) * dst;
}
