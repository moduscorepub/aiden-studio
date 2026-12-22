//! D3D11 throughput with and without CPU pixel transfers. Set
//! `$env:AIDEN_GPU_API = "d3d11"` in PowerShell, then run
//! `cargo test -p aiden-gfx --release --lib d3d11_offscreen_throughput --
//! --ignored --nocapture`.

use std::{hash::Hasher, hint::black_box, path::PathBuf, time::Instant};

use aiden_color::Rgba;
use aiden_hash::StableHasher;

use super::Renderer;
use crate::{Filter, GlyphImage, GlyphKey, GlyphSource, Gpu, Layer, Paint, Radii, Rect, Scene};

const SIZE: [u32; 2] = [480, 240];
const SCALE: f32 = 2.0;
/// Bound the queue without synchronizing or reading back every frame.
const BATCH: usize = 32;
const FRAMES: usize = 8 * BATCH;
const SAMPLES: usize = 3;

struct NoGlyphs;

impl GlyphSource for NoGlyphs {
	fn rasterize(&mut self, _: GlyphKey) -> Option<GlyphImage> {
		None
	}
}

/// One retained window scene, with a changing tile beneath the first pane.
fn scene(tint: Rgba, glass: bool) -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	for x in (0..240).step_by(12) {
		scene.fill(
			Rect::new(x as f32, 0.0, 4.0, 120.0),
			Radii::ZERO,
			&Paint::Solid(Rgba::from_u32(0x173055)),
		);
	}
	for (i, area) in [
		Rect::new(20.0, 20.0, 60.0, 40.0),
		Rect::new(84.0, 24.0, 50.0, 60.0),
		Rect::new(150.0, 70.0, 70.0, 45.0),
		Rect::new(0.0, 90.0, 40.0, 30.0),
	]
	.into_iter()
	.enumerate()
	{
		let color = if i == 0 {
			tint
		} else {
			Rgba::from_u32(0x3b6cff)
		};
		let tile = area.translate(10.0, 8.0).intersect(&area);
		scene.fill(tile, Radii::all(4.0), &Paint::Solid(color));
		if glass {
			let mut pane = Layer::new(area);
			pane.backdrop = vec![Filter::Blur(9.0), Filter::Saturate(1.6)];
			pane.backdrop_shape = Some((area, Radii::all(8.0)));
			scene.push_layer(pane);
			scene.fill(area, Radii::all(8.0), &Paint::Solid(Rgba::new(1.0, 1.0, 1.0, 0.2)));
			scene.pop_layer();
		}
	}
	scene
}

fn draw(renderer: &mut Renderer, gpu: &Gpu, scene: &Scene) {
	renderer.render_offscreen(gpu, scene, &mut NoGlyphs, SIZE[0], SIZE[1], SCALE, Rgba::WHITE);
}

fn checksum(pixels: &[u8]) -> u64 {
	assert_eq!(pixels.len(), (SIZE[0] * SIZE[1] * 4) as usize);
	let mut hash = StableHasher::with_seed(0);
	hash.write(pixels);
	hash.finish()
}

#[test]
#[ignore = "manual benchmark; requires a D3D11 adapter"]
fn d3d11_offscreen_throughput() {
	if let Some(dir) = std::env::var_os("AIDEN_BENCH_SHADER_CACHE") {
		crate::set_shader_cache(PathBuf::from(dir));
	}
	let gpu = Gpu::new().expect("D3D11 device");
	assert_eq!(gpu.info.backend, "Direct3D 11", "set AIDEN_GPU_API=d3d11");
	println!("ADAPTER {}", gpu.device.info().name);
	let faults = gpu.device.faults().mark();
	let tints = [Rgba::from_u32(0xf02030), Rgba::from_u32(0x1070e0)];
	for (name, glass) in [("flat", false), ("glass", true)] {
		let scenes = tints.map(|tint| scene(tint, glass));
		let mut renderer = Renderer::new(&gpu);
		let hashes = scenes.each_ref().map(|scene| {
			draw(&mut renderer, &gpu, scene);
			checksum(&renderer.offscreen_texels(&gpu))
		});
		assert_ne!(hashes[0], hashes[1], "the alternating frames must differ");
		for i in 0..BATCH {
			draw(&mut renderer, &gpu, &scenes[i % 2]);
		}
		gpu.device.wait();
		for sample in 0..SAMPLES {
			let mut passes = 0;
			let mut draws = 0;
			let mut plan_ms = 0.0;
			let mut encode_ms = 0.0;
			let start = Instant::now();
			for i in 0..FRAMES {
				draw(&mut renderer, &gpu, &scenes[i % 2]);
				let timing = renderer.frame_timings();
				passes += timing.passes;
				draws += timing.draws;
				plan_ms += timing.plan_ms;
				encode_ms += timing.encode_ms;
				if (i + 1).is_multiple_of(BATCH) {
					gpu.device.wait();
				}
			}
			let us = start.elapsed().as_secs_f64() * 1e6 / FRAMES as f64;
			assert_eq!(checksum(&renderer.offscreen_texels(&gpu)), hashes[1]);
			assert!(passes >= FRAMES as u32 && draws > 0);
			let plan = plan_ms * 1000.0 / FRAMES as f64;
			let encode = encode_ms * 1000.0 / FRAMES as f64;
			println!(
				"BENCH {name} {sample} {us:.6} {plan:.6} {encode:.6} {passes} {draws} {hashes:?}"
			);
		}
		if glass {
			for sample in 0..SAMPLES {
				let start = Instant::now();
				for _ in 0..FRAMES {
					black_box(renderer.offscreen_texels(&gpu));
				}
				let us = start.elapsed().as_secs_f64() * 1e6 / FRAMES as f64;
				assert_eq!(checksum(&renderer.offscreen_texels(&gpu)), hashes[1]);
				let hash = hashes[1];
				println!("BENCH readback {sample} {us:.6} 0 0 {hash}");
			}
		}
	}
	assert_eq!(gpu.device.faults().take_since(faults), None);
}
