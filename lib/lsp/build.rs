//! Build script emitting target-class cfg aliases (`native`, `wasm`, `desktop`,
//! `hosts`).

fn main() {
	aiden_cfg::emit();
}
