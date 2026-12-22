// `path_row` of common.wgsl on a device whose fragment stages read only
// the three per-frame storage arrays: group 0 has no binding for the
// renderer's path store, nothing is kept in it, and every path's rows are
// in `data` with the frame that draws it (`stored` is never true). Ends
// every module built on common.wgsl there; path_stored.wgsl does elsewhere.
fn path_row(at: u32, stored: bool) -> vec4f {
	return data[at];
}
