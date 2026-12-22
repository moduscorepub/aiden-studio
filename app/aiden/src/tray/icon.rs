//! The tray's icon: Aiden's mark (the `aiden` icon, `assets/tray.png`, which
//! `just aiden-studio-icons` renders) as a template image the system tints like its
//! own status icons, plain and with the dot that says a pane waits on its
//! user.

use std::sync::Arc;

use aiden_color::{Rgb8, Rgba8};
use aiden_image::{Format, Limits};
use aiden_math::Vec2;
use aiden_platform::Image;

/// The mark, [`SIZE`] pixels square: black, its coverage in alpha.
const MARK: &[u8] = include_bytes!("../../assets/tray.png");

/// The icon's side in pixels: 18 pt, what a menu bar item and a tray slot
/// give an icon, at [`SCALE`].
const SIZE: u32 = 36;

/// Pixels per point the icon is drawn at; hosts scale it down for 1x
/// displays.
const SCALE: f64 = 2.0;

/// The dot's center, from the icon's top-left corner, in pixels: the corner
/// the mark leaves free above its right wing.
const DOT_CENTER: Vec2 = Vec2::new(31.0, 5.0);

/// The dot's radius in pixels.
const DOT_RADIUS: f32 = 4.0;

/// How far around the dot the mark is cleared, in pixels, so the dot stays
/// a dot where it comes close to the wing.
const DOT_GAP: f32 = 1.5;

/// The two icons the tray switches between.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Icons {
	/// Aiden's mark.
	pub plain:   Image,
	/// The mark with the dot: a pane waits on its user.
	pub waiting: Image,
}

impl Icons {
	/// Decodes both from the mark, once: the tray shows clones of them.
	pub(super) fn new() -> Self {
		let mut mark = aiden_image::decode(Format::Png, MARK, Limits::NONE)
			.ok()
			.filter(|mark| [mark.width, mark.height] == [SIZE, SIZE])
			.map_or_else(Vec::new, |mark| mark.pixels);
		// A mark that could not be decoded leaves an empty icon, not a panic
		// in the host.
		mark.resize((SIZE * SIZE) as usize, Rgba8::TRANSPARENT);
		let dotted = dotted(&mark);
		Self { plain: template(mark), waiting: template(dotted) }
	}
}

/// `pixels` ([`SIZE`] squared) as a template image.
fn template(pixels: Vec<Rgba8>) -> Image {
	Image {
		width:    SIZE,
		height:   SIZE,
		scale:    SCALE,
		pixels:   Arc::from(pixels),
		template: true,
	}
}

/// The mask `mark` with the dot over it: the mark cleared around the dot
/// ([`DOT_GAP`]), then the dot, both with a pixel of falloff at their edge.
fn dotted(mark: &[Rgba8]) -> Vec<Rgba8> {
	(0..SIZE * SIZE)
		.zip(mark)
		.map(|(at, pixel)| {
			let (x, y) = ((at % SIZE) as f32 + 0.5, (at / SIZE) as f32 + 0.5);
			let distance = Vec2::new(x, y).distance(DOT_CENTER);
			let dot = (DOT_RADIUS + 0.5 - distance).clamp(0.0, 1.0);
			let cleared = (DOT_RADIUS + DOT_GAP + 0.5 - distance).clamp(0.0, 1.0);
			let alpha = (f32::from(pixel.a()) * (1.0 - cleared)).max(dot * 255.0);
			Rgb8::BLACK.with_alpha(alpha.round() as u8)
		})
		.collect()
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The alpha of `image` at pixel (`x`, `y`).
	fn alpha(image: &Image, x: u32, y: u32) -> u8 {
		image.pixels[(y * SIZE + x) as usize].a()
	}

	#[test]
	fn the_dot_is_added_to_the_mark_and_keeps_clear_of_it() {
		let icons = Icons::new();
		assert!(icons.plain.pixels.iter().any(|p| p.a() == 255), "the mark is drawn");
		// Nothing of the mark is where the dot goes.
		assert_eq!(alpha(&icons.plain, 30, 4), 0);
		assert_eq!(alpha(&icons.waiting, 30, 4), 255);
		// The ring around the dot is clear.
		for y in 0..SIZE {
			for x in 0..SIZE {
				let distance = Vec2::new(x as f32 + 0.5, y as f32 + 0.5).distance(DOT_CENTER);
				if (DOT_RADIUS + 0.6..=DOT_RADIUS + 1.0).contains(&distance) {
					assert_eq!(alpha(&icons.waiting, x, y), 0, "at {x},{y}");
				}
			}
		}
		// Away from the dot the two are the same picture.
		for y in 18..SIZE {
			for x in 0..SIZE {
				assert_eq!(alpha(&icons.plain, x, y), alpha(&icons.waiting, x, y));
			}
		}
	}
}
