// Entry point of a registered filter pass's pipeline: filter_common.wgsl,
// then the registered `filter_main`, then this.

@fragment
fn fs_custom(@builtin(position) pos: vec4f) -> @location(0) vec4f {
	return filter_main(vec2i(pos.xy), pos);
}
