//! SVG `feTurbulence` noise (`gfx/src/shaders/turbulence.wgsl`): the real
//! shader with the pipeline `turbulence_render.rs` builds (crate-private, so
//! rebuilt here), filling a full-window target with Skia-style lattice tables.

use aiden_color::PremulRgba;
use aiden_gfx::{
	Gpu,
	gpu::{
		self, Bind, Cull, Entry, EntryKind, Format, LayoutDesc, Load, PassDesc, PipelineDesc, Stages,
		TextureDesc, Topology, Uses,
	},
};
use aiden_math::{Mat4, Vec2, Vec4};

use crate::harness::{Case, Frame, RawFrame, Stamps, read_texture, uniform_buffer};

const FRACTAL: u32 = 1;
const STITCH: u32 = 2;
const LINEAR: u32 = 4;
const MATRIX: u32 = 8;
const MATRIX_LINEAR: u32 = 16;

const SIZE: [u32; 2] = [2560, 1600];

/// Matches `TurbulenceParams` (`gpu_types.rs`).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
	offset:    Vec2,
	scale:     f32,
	octaves:   u32,
	freq:      Vec2,
	stitch:    Vec2,
	flags:     u32,
	pad:       [u32; 3],
	matrix:    Mat4,
	bias:      Vec4,
	selector:  [u32; 64],
	gradients: [u32; 1024],
}

/// This module's cases.
pub fn cases() -> Vec<Case> {
	let case = |name: &str, octaves: u32, flags: u32, freq: f32, stitch: bool| {
		Case::raw(&format!("gfx_turbulence.{name}"), move |gpu| {
			Noise::boxed(gpu, octaves, flags, freq, stitch)
		})
	};
	vec![
		// The page grain idiom: fractalNoise, high frequency, stitched,
		// linearRGB noise through a linearRGB color matrix (SVG defaults).
		case("grain4_stitch", 4, FRACTAL | LINEAR | MATRIX | MATRIX_LINEAR, 0.8, true),
		case("fractal1", 1, FRACTAL, 0.01, false),
		case("fractal4", 4, FRACTAL, 0.02, false),
		case("fractal9_linear", 9, FRACTAL | LINEAR, 0.65, false),
		case("turb3", 3, 0, 0.015, false),
		case("turb8_stitch", 8, STITCH, 0.03, true),
		case("fractal6_linear_matrix", 6, FRACTAL | LINEAR | MATRIX, 0.05, false),
		case("turb2_matrix_linear", 2, MATRIX | MATRIX_LINEAR, 0.008, false),
	]
}

/// Deterministic xorshift.
struct Rng(u32);

impl Rng {
	const fn next(&mut self) -> u32 {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 17;
		self.0 ^= self.0 << 5;
		self.0
	}
}

fn params(octaves: u32, flags: u32, freq: f32, stitch: bool) -> Params {
	let mut rng = Rng(0x1234_5678);
	let mut perm: Vec<u8> = (0..=255).collect();
	for i in (1..256).rev() {
		perm.swap(i, rng.next() as usize % (i + 1));
	}
	let mut selector = [0u32; 64];
	for (k, &p) in perm.iter().enumerate() {
		selector[k / 4] |= u32::from(p) << ((k % 4) * 8);
	}
	let mut gradients = [0u32; 1024];
	for g in &mut gradients {
		*g = rng.next();
	}
	let matrix = Mat4::from_cols_array(&[
		0.3, 0.6, 0.1, 0.0, 0.2, 0.5, 0.3, 0.0, 0.1, 0.2, 0.7, 0.0, 0.0, 0.0, 0.0, 1.0,
	]);
	let stitch_size = if stitch {
		Vec2::new(37.0, 23.0)
	} else {
		Vec2::ZERO
	};
	Params {
		offset: Vec2::new(13.0, 7.0),
		scale: 2.0,
		octaves,
		freq: Vec2::new(freq, freq * 1.3),
		stitch: stitch_size,
		flags: flags | if stitch { STITCH } else { 0 },
		pad: [0; 3],
		matrix,
		bias: Vec4::new(0.05, 0.0, -0.02, 0.0),
		selector,
		gradients,
	}
}

struct Noise {
	target:   gpu::Texture,
	pipeline: gpu::Pipeline,
	bind:     gpu::Bindings,
}

impl Noise {
	fn boxed(gpu: &Gpu, octaves: u32, flags: u32, freq: f32, stitch: bool) -> Box<dyn RawFrame> {
		let device = &gpu.device;
		let block = size_of::<Params>() as u64;
		let layout = device.layout(&LayoutDesc {
			label:  "turbulence",
			groups: &[&[Entry {
				binding: 0,
				stages:  Stages::Fragment,
				kind:    EntryKind::Uniform { size: block, dynamic: false },
			}]],
		});
		let shader = device.shader(
			"turbulence",
			&aiden_gfx::patch_wgsl(include_str!("../../../gfx/src/shaders/turbulence.wgsl")),
		);
		let pipeline = device.pipeline(&PipelineDesc {
			label:             "turbulence",
			layout:            &layout,
			shader:            &shader,
			vertex:            "vs_turbulence",
			fragment:          "fs_turbulence",
			constants:         &[],
			buffers:           &[],
			topology:          Topology::Triangles,
			cull:              Cull::None,
			format:            Format::Rgba8,
			blend:             None,
			depth:             None,
			samples:           1,
			alpha_to_coverage: false,
		});
		let params = params(octaves, flags, freq, stitch);
		let buffer = uniform_buffer(gpu, "turbulence", bytemuck::bytes_of(&params));
		let bind = device.bindings(&layout, 0, &[Bind::buffer(&buffer, 0, block)]);
		let target = device.texture(&TextureDesc::new(
			"turbulence",
			Format::Rgba8,
			SIZE,
			Uses::TARGET | Uses::COPY_SRC,
		));
		Box::new(Self { target, pipeline, bind })
	}
}

impl RawFrame for Noise {
	fn encode(&mut self, _gpu: &Gpu, commands: &mut gpu::Commands, stamps: &Stamps) {
		let mut pass = commands.pass(&PassDesc {
			stamp: stamps.only(),
			..PassDesc::new("turbulence", &self.target, Load::Clear(PremulRgba([0.0; 4])))
		});
		pass.pipeline(&self.pipeline);
		pass.bind(0, &self.bind, &[]);
		pass.draw(0..3, 0..1);
	}

	fn readback(&mut self, gpu: &Gpu) -> Frame {
		read_texture(gpu, &self.target)
	}
}
