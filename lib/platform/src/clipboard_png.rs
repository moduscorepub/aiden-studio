//! The PNG offered by clipboard image writers; paste decoders need not infer
//! a screen scale from an arbitrary picture's print resolution.

use crate::Image;

/// Encodes the image's straight-alpha pixels at their original point size.
pub(crate) fn encode(image: &Image) -> Option<Vec<u8>> {
	let mut png = Vec::new();
	aiden_image::encode_png_at_scale(
		image.width,
		image.height,
		&image.pixels,
		image.scale,
		&mut png,
	)
	.inspect_err(|e| tracing::warn!(error = %e, "cannot encode the clipboard PNG"))
	.ok()?;
	Some(png)
}

#[cfg(test)]
mod tests {
	use aiden_color::Rgba8;
	use aiden_image::{Format, Limits};

	use super::*;

	#[test]
	fn copied_png_preserves_pixels_and_point_size() {
		let mut image = Image {
			width:    2,
			height:   1,
			scale:    2.0,
			pixels:   [Rgba8([19, 17, 13, 1]), Rgba8([7, 5, 3, 0])].into(),
			template: false,
		};
		for (scale, dpi) in [(2.0, 144.0), (1.0, 72.0)] {
			image.scale = scale;
			let png = encode(&image).unwrap();
			assert_eq!(aiden_image::info(&png).unwrap().density.map(f32::round), Some(dpi));
			let decoded = aiden_image::decode(Format::Png, &png, Limits::NONE).unwrap();
			assert_eq!((decoded.width, decoded.height), (2, 1));
			assert_eq!(&decoded.pixels[..], &*image.pixels);
		}
	}
}
