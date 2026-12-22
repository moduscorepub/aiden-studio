// The built-in gradients and meshes of the primitive pipelines; appended to prim.wgsl.

fn paint_main(pr: Prim, p: vec2f, fp: vec2f) -> vec4f {
	let header = data[pr.paint];
	if header.x == 3.0 {
		return paint_dither(mesh_paint(pr.paint, p), fp);
	}
	return gradient(pr.paint, header, p, fp);
}
