// `path_row` of common.wgsl on a device whose fragment stages read four
// storage arrays: the rows of the paths the renderer keeps across frames
// (its path store) are the last binding of group 0; a path encoded for one
// frame has its rows in `data` instead. Ends every module built on
// common.wgsl there; path_inline.wgsl does elsewhere.
@group(0) @binding(7) var<storage, read> stored_path_rows: array<vec4f>;

fn path_row(at: u32, stored: bool) -> vec4f {
	if stored {
		return stored_path_rows[at];
	}
	return data[at];
}
