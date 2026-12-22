//! Harness self-checks and templates: a scene case (rounded fills and
//! shadows) and a raw case (one clear pass). Compared against an unchanged
//! checkout they show the timing noise floor.

use aiden_color::{PremulRgba, Rgba};
use aiden_gfx::{
	Gpu, Paint, Radii, Rect, Scene, Shadow,
	gpu::{self, Format, Load, PassDesc, TextureDesc, Uses},
};
use aiden_math::Vec2;

use crate::harness::{Case, Frame, RawFrame, Stamps, read_texture};

/// This module's cases.
pub fn cases() -> Vec<Case> {
	vec![
		Case::scene("smoke.cards", [1600, 1000], |_, _| cards()),
		Case::raw("smoke.clear", Clear::boxed),
	]
}

/// A grid of shadowed rounded cards.
fn cards() -> Scene {
	let mut scene = Scene::new(aiden_color::Rgba8::TRANSPARENT);
	let shadow = Shadow {
		offset: Vec2::new(0.0, 4.0),
		blur:   12.0,
		spread: 0.0,
		color:  Rgba::new(0.0, 0.0, 0.0, 0.4),
		inset:  false,
	};
	for row in 0..12u8 {
		for col in 0..20u8 {
			let rect = Rect::new(f32::from(col) * 80.0 + 8.0, f32::from(row) * 80.0 + 8.0, 64.0, 64.0);
			let shade = f32::from(row * 20 + col) / 240.0;
			scene.shadow(rect, Radii::all(10.0), &shadow);
			scene.fill(rect, Radii::all(10.0), &Paint::Solid(Rgba::new(shade, 0.5, 1.0 - shade, 1.0)));
		}
	}
	scene
}

/// One pass clearing a 2048x2048 target.
struct Clear {
	target: gpu::Texture,
}

impl Clear {
	fn boxed(gpu: &Gpu) -> Box<dyn RawFrame> {
		let target = gpu.device.texture(&TextureDesc::new(
			"smoke clear",
			Format::Rgba8,
			[2048, 2048],
			Uses::TARGET | Uses::COPY_SRC,
		));
		Box::new(Self { target })
	}
}

impl RawFrame for Clear {
	fn encode(&mut self, _: &Gpu, commands: &mut gpu::Commands, stamps: &Stamps) {
		drop(commands.pass(&PassDesc {
			stamp: stamps.only(),
			..PassDesc::new(
				"smoke clear",
				&self.target,
				Load::Clear(PremulRgba([0.25, 0.5, 0.75, 1.0])),
			)
		}));
	}

	fn readback(&mut self, gpu: &Gpu) -> Frame {
		read_texture(gpu, &self.target)
	}
}
