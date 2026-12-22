//! The `ⓘ` metadata popover: what the file is, read from its headers.
//!
//! A glass card (`.ed-info`) anchored under the toolbar's right edge,
//! `role=dialog`, listing dimensions, format, bit depth and color type,
//! file size, density, frames and duration, the ICC profile's name (not
//! applied), the EXIF orientation (applied) and the camera fields. Mono
//! values are selectable. `i`, the button, Esc or a press on the image
//! close it.

use std::borrow::Cow;

use aiden_image::{Info, Orientation};
use aiden_math::Size;
use aiden_ui::{Document, NodeId, Tag, ui};

use crate::human_size;

/// What the popover describes.
pub enum Subject<'a> {
	/// A raster image.
	Raster {
		/// Its headers.
		info:    &'a Info,
		/// Image px per point (2 for `@2x` or 144 dpi).
		density: f32,
	},
	/// An SVG drawing.
	Vector {
		/// Its intrinsic size (CSS px).
		size: Size,
	},
}

/// The popover's rows: label and value.
pub fn rows(subject: &Subject<'_>, bytes: u64) -> Vec<(Cow<'static, str>, String)> {
	let mut rows = Vec::with_capacity(12);
	match *subject {
		Subject::Raster { info, density } => {
			let dims = if density > 1.0 {
				let pt = |v: u32| (v as f32 / density).round() as u32;
				aiden_i18n::tr!(
					"media_image.dense_dimensions",
					width = info.width,
					height = info.height,
					points_w = pt(info.width),
					points_h = pt(info.height)
				)
			} else {
				aiden_i18n::tr!(
					"media_image.pixel_dimensions",
					width = info.width,
					height = info.height
				)
			};
			rows.push((aiden_i18n::tr!("media_image.dimensions_label"), dims));
			rows.push((aiden_i18n::tr!("media_common.format"), info.format.label().to_owned()));
			rows.push((
				aiden_i18n::tr!("media_image.color"),
				aiden_i18n::tr!(
					"media_image.depth_color",
					depth = info.depth,
					color = color_label(info.color.label())
				),
			));
			rows.push((aiden_i18n::tr!("media_common.file_size"), human_size(bytes)));
			if let Some(dpi) = info.density {
				let value = if density > 1.0 {
					aiden_i18n::tr!(
						"media_image.dpi_scale",
						dpi = dpi.round().to_string(),
						density = density.to_string(),
					)
				} else {
					aiden_i18n::tr!("media_image.dpi", dpi = dpi.round().to_string())
				};
				rows.push((aiden_i18n::tr!("media_image.density"), value));
			} else if density > 1.0 {
				rows.push((
					aiden_i18n::tr!("media_image.density"),
					aiden_i18n::tr!("media_image.named_density", density = density.to_string()),
				));
			}
			if info.pages > 1 {
				rows.push((aiden_i18n::tr!("media_image.pages"), info.pages.to_string()));
			}
			if info.frames > 1 {
				let plays = match info.plays {
					0 => aiden_i18n::tr!("media_image.loops_forever"),
					1 => aiden_i18n::tr!("media_image.plays_once"),
					n => Cow::Owned(aiden_i18n::tr!("media_image.plays", count = n, number = n)),
				};
				rows.push((
					aiden_i18n::tr!("media_image.animation"),
					aiden_i18n::tr!(
						"media_image.animation_summary",
						frames = info.frames,
						number = info.frames,
						seconds = format!("{:.1}", f64::from(info.duration_ms) / 1000.0),
						plays = plays,
					),
				));
			}
			match &info.icc {
				Some(name) if !name.is_empty() => {
					rows.push((
						aiden_i18n::tr!("media_image.profile"),
						aiden_i18n::tr!("media_image.profile_not_applied", name = name),
					));
				},
				Some(_) => rows.push((
					aiden_i18n::tr!("media_image.profile"),
					aiden_i18n::tr!("media_image.embedded_profile").into_owned(),
				)),
				None => {},
			}
			if info.orientation != Orientation::Normal {
				rows.push((
					aiden_i18n::tr!("media_image.orientation"),
					aiden_i18n::tr!(
						"media_image.orientation_applied",
						orientation = orientation_label(info.orientation)
					),
				));
			}
			for (label, value) in &info.exif {
				rows.push((exif_label(label), value.clone()));
			}
		},
		Subject::Vector { size } => {
			rows.push((
				aiden_i18n::tr!("media_common.size"),
				aiden_i18n::tr!(
					"media_image.point_dimensions",
					width = fmt_len(size.w),
					height = fmt_len(size.h)
				),
			));
			rows.push((aiden_i18n::tr!("media_common.format"), String::from("SVG")));
			rows.push((aiden_i18n::tr!("media_common.file_size"), human_size(bytes)));
		},
	}
	rows
}

/// A length without a pointless fraction (`512`, `12.5`).
fn fmt_len(v: f32) -> String {
	if (v - v.round()).abs() < 0.01 {
		format!("{}", v.round())
	} else {
		format!("{v:.1}")
	}
}

/// Mounts the popover titled `name` with `rows` into `parent`.
pub fn mount(
	doc: &mut Document,
	parent: NodeId,
	name: &str,
	rows: &[(Cow<'static, str>, String)],
) -> NodeId {
	let mut dl = NodeId::default();
	let root = doc.create(Tag::Div);
	doc.append(parent, root);
	ui!(patch doc, root =>
		<div class="ed-info" role="dialog" aria-label={aiden_i18n::tr!("media_image.info_dialog")}>
			<div class="ed-info-t">{name.to_owned()}</div>
			<dl ref={&mut dl} class="ed-info-dl"/>
		</div>
	);
	for (label, value) in rows {
		let dt = doc.create(Tag::Dt);
		doc.append(dl, dt);
		doc.set_text(dt, label);
		let dd = doc.create(Tag::Dd);
		doc.append(dl, dd);
		doc.set_text(dd, value);
	}
	root
}

pub(super) fn color_label(label: &'static str) -> Cow<'static, str> {
	match label {
		"Grayscale" => aiden_i18n::tr!("media_image.grayscale"),
		"Grayscale + alpha" => aiden_i18n::tr!("media_image.grayscale_alpha"),
		"Indexed" => aiden_i18n::tr!("media_image.indexed"),
		_ => Cow::Borrowed(label),
	}
}

fn exif_label(label: &'static str) -> Cow<'static, str> {
	match label {
		"Camera" => aiden_i18n::tr!("media_image.camera"),
		"Lens" => aiden_i18n::tr!("media_image.lens"),
		"Taken" => aiden_i18n::tr!("media_image.taken"),
		"Date" => aiden_i18n::tr!("media_image.date"),
		"Exposure" => aiden_i18n::tr!("media_image.exposure"),
		"Aperture" => aiden_i18n::tr!("media_image.aperture"),
		"ISO" => aiden_i18n::tr!("media_image.iso"),
		"Focal length" => aiden_i18n::tr!("media_image.focal_length"),
		_ => Cow::Borrowed(label),
	}
}

fn orientation_label(orientation: Orientation) -> Cow<'static, str> {
	match orientation {
		Orientation::Normal => aiden_i18n::tr!("media_image.orientation_normal"),
		Orientation::FlipHorizontal => aiden_i18n::tr!("media_image.orientation_fliphorizontal"),
		Orientation::Rotate180 => aiden_i18n::tr!("media_image.orientation_rotate180"),
		Orientation::FlipVertical => aiden_i18n::tr!("media_image.orientation_flipvertical"),
		Orientation::Transpose => aiden_i18n::tr!("media_image.orientation_transpose"),
		Orientation::Rotate90 => aiden_i18n::tr!("media_image.orientation_rotate90"),
		Orientation::Transverse => aiden_i18n::tr!("media_image.orientation_transverse"),
		Orientation::Rotate270 => aiden_i18n::tr!("media_image.orientation_rotate270"),
	}
}

#[cfg(test)]
mod tests {
	use aiden_image::{ColorType, Format};

	use super::*;

	#[test]
	fn rows_describe_the_file_and_say_what_is_applied() {
		let info = Info {
			format:      Format::Png,
			width:       1920,
			height:      1080,
			depth:       8,
			color:       ColorType::Rgba,
			density:     Some(144.0),
			frames:      48,
			duration_ms: 2400,
			plays:       0,
			icc:         Some(String::from("Display P3")),
			orientation: Orientation::Normal,
			pages:       1,
			exif:        vec![("Camera", String::from("Canon EOS R5"))],
		};
		let rows = rows(&Subject::Raster { info: &info, density: 2.0 }, 2_400_000);
		let get = |l: &str| rows.iter().find(|(k, _)| *k == l).map(|(_, v)| v.as_str());
		assert_eq!(get("Dimensions"), Some("1920 × 1080 px · 960 × 540 pt"));
		assert_eq!(get("Color"), Some("8-bit RGBA"));
		assert_eq!(get("Density"), Some("144 dpi · 2×"));
		assert_eq!(get("Animation"), Some("48 frames · 2.4 s · loops forever"));
		assert_eq!(get("Color profile"), Some("Display P3 (not applied)"));
		assert_eq!(get("Orientation"), None);
		assert_eq!(get("Camera"), Some("Canon EOS R5"));
	}
}
