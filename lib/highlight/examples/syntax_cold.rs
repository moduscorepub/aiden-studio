//! Measures the cold-start cost of kit's grammar set: its precompiled set
//! (bat's plus the vendored grammars) and the first use of a sample of its
//! grammars (their contexts decompress, then their regexes compile as a first
//! line is parsed).
//!
//! `cargo run -p aiden-highlight --release --example syntax_cold`

use std::time::Instant;

use aiden_highlight::{HighlightStream, lookup};

/// Milliseconds since `t`.
fn ms(t: Instant) -> f64 {
	t.elapsed().as_secs_f64() * 1e3
}

fn main() {
	let t = Instant::now();
	assert!(lookup("rs").is_some());
	println!("kit's precompiled set: {:.2} ms", ms(t));
	for (lang, line) in [
		("toml", "[a]\nk = \"v\" # c\n"),
		("dockerfile", "FROM rust:1\n"),
		("tf", "resource \"x\" \"y\" {}\n"),
		("graphql", "query Q { a }\n"),
		("ps1", "$x = 1\n"),
		("proto", "message M { int32 a = 1; }\n"),
		("cmake", "project(x)\n"),
		("ini", "[s]\nk=v\n"),
		("gitignore", "/target\n"),
		("scss", "a { b: c; }\n"),
		("sass", "a\n  b: c\n"),
		("vim", "let x = 1\n"),
		("kt", "fun f() {}\n"),
		("swift", "func f() {}\n"),
		("ex", "def f, do: 1\n"),
		("gleam", "pub fn f(x: Int) -> Int { x |> add(to: 1) }\n"),
		("zig", "pub fn main() !void { const x: u32 = 1; }\n"),
		("ts", "const x = 1;\n"),
		("jl", "f(x) = x\n"),
		("nix", "{ a = 1; }\n"),
		("wgsl", "@vertex fn f() -> @builtin(position) vec4f { return vec4f(0.0); }\n"),
		("hlsl", "float4 f(float4 p : SV_Position) : SV_Target { return p; }\n"),
		("metal", "fragment half4 f(float4 p [[position]]) { return half4(p); }\n"),
		("cuda", "__global__ void f(float *p) { p[threadIdx.x] = 0.0f; }\nf<<<1, 32>>>(p);\n"),
		("llvm", "define i32 @f(i32 %a) #0 {\n  %r = add nsw i32 %a, 1 ; c\n  ret i32 %r\n}\n"),
		("ptx", ".visible .entry f(.param .u64 p)\n{\n\tmov.u32 \t%r1, %tid.x; // c\n\tret;\n}\n"),
		("x86asm", "f:\n\tmovq\t%rdi, -8(%rbp)  # c\n\tcall\tg@PLT\n"),
		("arm64", "_f:\n\tstp\tx29, x30, [sp, #-16]!  ; c\n\tbl\t_g\n"),
	] {
		let t = Instant::now();
		let spans = HighlightStream::new(lookup(lang)).push(line);
		println!("  first {lang:<10} {:>7.2} ms ({} lines)", ms(t), spans.len());
	}
}
