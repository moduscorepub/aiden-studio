//! Screenshot (palette): the window framed on a backdrop of the theme's
//! colors, copied and saved.
//!
//! The window renders offscreen ([`aiden_ui::screenshot`]) framed
//! ([`Framing`]) with rounded corners, a layered drop shadow and a hairline
//! edge, over a gradient of the theme's two wash hues lit for its
//! appearance: deep and saturated behind a dark theme, pastel behind a
//! light one. The PNG goes to the clipboard and the Desktop (headless
//! sessions only copy it).

use std::path::PathBuf;

use aiden_color::{Oklch, Rgb8};
use aiden_i18n::tr;
use aiden_kit::Theme;
use aiden_math::{Size, Vec2};
use aiden_platform::{ClipboardData, Image};
use aiden_ui::{color::Rgba, gfx};

use super::{Aiden, framing::Framing};

/// The backdrop's hue before a theme is applied (a calm blue).
const FALLBACK: Oklch = Oklch([0.6, 0.12, 255.0]);

/// The least hue turn (degrees) across the gradient: a theme whose two wash
/// hues are closer gets its second one turned this far from the first.
const TURN: f64 = 50.0;

/// The window's corner radius (CSS px), macOS-like.
const RADIUS: f32 = 12.0;

/// One backdrop color, in a wash hue: Oklch lightness, the most chroma
/// (less for a grayish hue) and opacity.
#[derive(Clone, Copy)]
struct Tone {
	l:     f64,
	c:     f64,
	alpha: f32,
}

/// The frame of one appearance.
struct Looks {
	/// The gradient's ends, top-left to bottom-right, in the two wash hues.
	ends:   [Tone; 2],
	/// The glows in those corners, in the same hues.
	glows:  [Tone; 2],
	/// Shadow strength (its layers' opacities scale by it).
	shadow: f32,
	/// The hairline just inside the window's edge (white's opacity).
	rim:    Option<f32>,
}

/// Behind a dark theme: deep and saturated, a light edge.
const DARK: Looks = Looks {
	ends:   [Tone { l: 0.46, c: 0.13, alpha: 1.0 }, Tone { l: 0.28, c: 0.11, alpha: 1.0 }],
	glows:  [Tone { l: 0.72, c: 0.14, alpha: 0.55 }, Tone { l: 0.60, c: 0.13, alpha: 0.45 }],
	shadow: 1.0,
	rim:    Some(0.1),
};

/// Behind a light theme: pastel, a softer shadow.
const LIGHT: Looks = Looks {
	ends:   [Tone { l: 0.91, c: 0.07, alpha: 1.0 }, Tone { l: 0.80, c: 0.09, alpha: 1.0 }],
	glows:  [Tone { l: 0.98, c: 0.03, alpha: 0.75 }, Tone { l: 0.72, c: 0.11, alpha: 0.40 }],
	shadow: 0.5,
	rim:    None,
};

/// Takes the screenshot at the next paint, then copies and saves it.
pub fn take(app: &mut Aiden) {
	let framing = framing(app);
	app.ui.screenshot(
		move |capture| framing.compose(capture),
		|doc, image| super::defer(doc, move |app| taken(app, image)),
	);
}

/// The frame for the shown theme: a margin scaled to the window, the theme's
/// wash hues as a diagonal gradient under two glows, a shadow in three
/// layers (outline, contact, ambient) and the [`Looks`] of its appearance.
fn framing(app: &Aiden) -> Framing {
	let looks = if app.theme == Theme::Dark {
		&DARK
	} else {
		&LIGHT
	};
	let viewport = app.ui.viewport;
	let padding = (viewport.w.min(viewport.h) * 0.08).clamp(40.0, 112.0);
	let size = viewport + Size::new(padding, padding) * 2.0;
	let hues = spread(
		app.tint
			.map_or([FALLBACK; 2], |v| v.chrome.wash.map(Rgb8::to_oklch)),
	);
	let linear = gfx::Paint::Gradient(gfx::Gradient::new(
		gfx::GradientGeometry::Linear { start: Vec2::ZERO, end: Vec2::from(size) },
		[gfx::Stop { offset: 0.0, color: shade(hues[0], looks.ends[0]) }, gfx::Stop {
			offset: 1.0,
			color:  shade(hues[1], looks.ends[1]),
		}],
	));
	let glow = |i: usize, center: Vec2| {
		let color = shade(hues[i], looks.glows[i]);
		gfx::Paint::Gradient(gfx::Gradient::new(
			gfx::GradientGeometry::Elliptical {
				center,
				radius: Vec2::new(size.w * 0.8, size.h * 0.9),
			},
			[gfx::Stop { offset: 0.0, color }, gfx::Stop {
				offset: 1.0,
				color:  color.with_alpha(0.0),
			}],
		))
	};
	let shadow = |offset_y: f32, blur: f32, spread: f32, alpha: f32| gfx::Shadow {
		offset: Vec2::new(0.0, offset_y),
		blur,
		spread,
		color: Rgba::new(0.0, 0.0, 0.0, alpha * looks.shadow),
		inset: false,
	};
	Framing {
		backdrop: vec![linear, glow(0, Vec2::ZERO), glow(1, Vec2::from(size))],
		padding,
		radius: RADIUS,
		shadows: vec![
			shadow(0.0, 0.0, 0.5, 0.45),
			shadow(2.0, 6.0, 0.0, 0.25),
			shadow(28.0, 80.0, -6.0, 0.55),
		],
		rim: looks
			.rim
			.map(|alpha| (1.0, gfx::Paint::Solid(Rgba::new(1.0, 1.0, 1.0, alpha)))),
	}
}

/// `hues` at least [`TURN`] apart, so a gradient between two near accents
/// (most themes' pair) still travels.
fn spread([a, b]: [Oklch; 2]) -> [Oklch; 2] {
	let (Oklch([_, _, ha]), Oklch([l, c, hb])) = (a, b);
	let gap = (ha - hb).rem_euclid(360.0);
	if gap.min(360.0 - gap) >= TURN {
		return [a, b];
	}
	[a, Oklch([l, c, (ha + TURN).rem_euclid(360.0)])]
}

/// `tone` in `hue`'s hue, its chroma cut for a grayish hue so a monochrome
/// theme keeps a gray backdrop.
fn shade(hue: Oklch, tone: Tone) -> Rgba {
	let Oklch([_, chroma, h]) = hue;
	let c = tone.c * (chroma / 0.08).min(1.0);
	Rgba::from(Rgb8::from_oklch(Oklch([tone.l, c, h]))).with_alpha(tone.alpha)
}

/// Saves `image` (not headless), copies it to the clipboard and says where.
fn taken(app: &mut Aiden, image: gfx::Image) {
	let _span = tracing::debug_span!("screenshot_store").entered();
	let saved = (!app.session.ephemeral()).then(|| {
		let path = folder().join(file_name());
		aiden_image::write_png(&path, image.width, image.height, &image.pixels).map(|()| path)
	});
	let clip = Image {
		width:    image.width,
		height:   image.height,
		scale:    f64::from(app.ui.scale),
		pixels:   image.pixels.into(),
		template: false,
	};
	app.system
		.set_clipboard(ClipboardData { image: Some(clip), ..ClipboardData::default() });
	match saved {
		None => aiden_kit::toast(&mut app.ui, &tr!("stage.screenshot.screenshot_copied"), ""),
		Some(Ok(path)) => {
			let name = path
				.file_name()
				.unwrap_or_default()
				.to_string_lossy()
				.into_owned();
			aiden_kit::toast(
				&mut app.ui,
				&tr!("stage.screenshot.screenshot_copied_and_saved"),
				&name,
			);
		},
		Some(Err(error)) => {
			tracing::warn!(error = %error, "cannot save screenshot");
			aiden_kit::toast_level(
				&mut app.ui,
				aiden_kit::ToastLevel::Error,
				&tr!("stage.screenshot.screenshot_copied_but_not_saved"),
				&error.to_string(),
			);
		},
	}
}

/// The Desktop, else the home folder, else the temporary folder.
fn folder() -> PathBuf {
	let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
		.filter(|home| !home.is_empty())
		.map(PathBuf::from);
	let Some(home) = home else {
		return std::env::temp_dir();
	};
	let desktop = home.join("Desktop");
	if desktop.is_dir() { desktop } else { home }
}

/// `Aiden 2026-09-29 at 08.15.02.png`, in local time like macOS
/// screenshots.
fn file_name() -> String {
	let now = jiff::Zoned::now();
	format!("Aiden {}.png", now.strftime("%Y-%m-%d at %H.%M.%S"))
}
