//! SVG: parsed once on a worker and retained as vector drawing operations.
//!
//! The stage samples an overview and visible detail tiles drawn from this
//! source on the GPU. Separate readbacks ([`Document::picture_for`])
//! measure its backdrop before it shows ([`Measure`]) and answer the pixel
//! readout: a [`BLOCK`]-px block of the grid around the pointer read back
//! once the view settles, the pixels near it looked up in that copy.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use aiden_code::work::{Budget, Task};
use aiden_color::Rgba8;
use aiden_math::{Size, Vec2};
use aiden_media::{Backdrop, Svg, SvgFonts};
use aiden_thread::Wake;
use aiden_ui::{
	Document, NodeId,
	picture::{Picture, PixelRect, PremulBitmap},
};

/// Side (px) of the grid-aligned blocks the pixel readout reads back.
const BLOCK: u32 = 64;

/// Parses SVG source and retains its drawing on a worker, with the
/// document's SVG fonts (the installed fonts and the registered faces) so
/// its text draws.
pub struct Parse {
	/// The source.
	pub bytes: Arc<[u8]>,
	/// The fonts used to draw text on the worker.
	pub fonts: SvgFonts,
}

/// A drawing and the exact source revision it parsed successfully.
#[derive(Clone)]
pub struct Parsed {
	/// The resolved drawing.
	pub svg: Svg,
	/// Original bytes, possibly SVGZ.
	source:  Arc<[u8]>,
}

impl Parsed {
	/// Uncompressed XML for a vector paste, even while a newer edit fails to
	/// parse.
	pub fn clipboard_bytes(&self) -> Vec<u8> {
		aiden_media::source_bytes(&self.source)
			.expect("a shown SVG has already decompressed successfully")
			.into_owned()
	}
}

impl Task for Parse {
	type Out = Result<Parsed, String>;

	fn run(&mut self, _budget: &Budget, out: &mut Vec<Self::Out>) -> bool {
		let _span = tracing::debug_span!("svg_parse", bytes = self.bytes.len()).entered();
		out.push(
			Svg::parse(&self.bytes, Some(&self.fonts))
				.map(|svg| {
					svg.drawing();
					Parsed { svg, source: Arc::clone(&self.bytes) }
				})
				.map_err(|err| err.to_string()),
		);
		true
	}
}

/// A picture's answer as the view polls it.
#[derive(Default)]
enum Slot {
	/// Not drawn yet.
	#[default]
	Waiting,
	/// Drawn: its pixels, or `None` when they could not be drawn.
	Done(Option<PremulBitmap>),
}

/// A picture asked of the UI ([`Document::picture_for`]), answered at a later
/// paint.
struct Asked {
	/// The answer once it lands.
	slot: Rc<RefCell<Slot>>,
}

impl Asked {
	/// Asks for `picture` owned by `owner`; `wake` runs the view's tick when it
	/// lands.
	fn new(doc: &mut Document, owner: NodeId, picture: Picture, wake: &Wake) -> Self {
		let slot = Rc::new(RefCell::new(Slot::Waiting));
		let (answer, wake) = (Rc::clone(&slot), wake.clone());
		doc.picture_for(owner, picture, move |_, pixels| {
			*answer.borrow_mut() = Slot::Done(pixels);
			wake.wake();
		});
		Self { slot }
	}

	/// The answer, once.
	fn take(&self) -> Slot {
		self.slot.take()
	}
}

/// A parsed SVG waiting for its backdrop: what it reads on is measured
/// ([`Backdrop::of_svg`]) before it shows, so no frame shows it on the wrong
/// backdrop.
pub struct Measure {
	/// The parsed source.
	parsed: Parsed,
	/// The measuring picture and its px per SVG px; `None` when the SVG has
	/// no drawable size.
	asked:  Option<(Asked, f32)>,
}

impl Measure {
	/// Asks for `svg`'s measuring picture owned by `owner`; `wake` runs the
	/// view's tick when it lands.
	pub fn new(doc: &mut Document, owner: NodeId, parsed: Parsed, wake: &Wake) -> Self {
		let scale = Backdrop::measure_scale(&parsed.svg);
		let asked = Picture::at_scale(parsed.svg.clone(), scale)
			.map(|picture| (Asked::new(doc, owner, picture, wake), scale));
		Self { parsed, asked }
	}

	/// The vector to show once its backdrop is measured (the checkerboard
	/// when the picture could not be drawn); `None` while it is drawn.
	pub fn landed(&mut self) -> Option<Vector> {
		let drawn = match &self.asked {
			Some((asked, scale)) => match asked.take() {
				Slot::Waiting => return None,
				Slot::Done(pixels) => pixels.map(|pixels| (pixels, *scale)),
			},
			None => None,
		};
		let backdrop = drawn.map_or(Backdrop::Checker, |(pixels, scale)| {
			Backdrop::of_svg(&self.parsed.svg, &pixels, scale)
		});
		Some(Vector { parsed: self.parsed.clone(), backdrop, shown: None, asked: None })
	}
}

/// A block of the SVG drawn at one device scale.
#[derive(Clone, Copy, PartialEq)]
struct View {
	/// Device px per SVG px.
	scale:  f32,
	/// The part, in px of the whole SVG's grid at `scale`.
	region: PixelRect,
}

impl View {
	/// Whether this view holds pixel `(x, y)` of the grid at `scale`.
	fn holds(&self, scale: f32, (x, y): (u32, u32)) -> bool {
		let PixelRect { x: left, y: top, width, height } = self.region;
		self.scale == scale && (left..left + width).contains(&x) && (top..top + height).contains(&y)
	}
}

/// A shown SVG, ready to draw as soon as parsing finishes.
pub struct Vector {
	/// The parsed source for vector drawing, pixel readout and bitmap export.
	pub parsed:   Parsed,
	/// What shows under its transparent pixels.
	pub backdrop: Backdrop,
	/// The block read back for the readout, or `None` when it could not be
	/// drawn.
	shown:        Option<(View, Option<PremulBitmap>)>,
	/// The readback in flight.
	asked:        Option<(View, Asked)>,
}

impl Vector {
	/// The intrinsic size (CSS px).
	pub fn size(&self) -> Size {
		self.parsed.svg.size()
	}

	/// Returns the color under SVG point `at` at the shown scale from the
	/// block read back around it, or asks for that block when the view is
	/// `settled`: `None` until [`Self::probed`] lands it. A new block only
	/// once the pointer leaves the last or the scale changes, none while the
	/// camera moves.
	pub fn probe(
		&mut self,
		doc: &mut Document,
		owner: NodeId,
		at: Vec2,
		scale: f32,
		settled: bool,
		wake: &Wake,
	) -> Option<Rgba8> {
		let size = self.size();
		let [w, h] = self.parsed.svg.pixel_size(scale)?;
		let px = ((at.x / size.w * w as f32).max(0.0) as u32).min(w - 1);
		let py = ((at.y / size.h * h as f32).max(0.0) as u32).min(h - 1);
		if let Some((view, pixels)) = &self.shown
			&& view.holds(scale, (px, py))
		{
			let pixels = pixels.as_ref()?;
			let (x, y) = (px - view.region.x, py - view.region.y);
			return Some(pixels.pixel(x, y).unpremultiply());
		}
		if !settled
			|| self
				.asked
				.as_ref()
				.is_some_and(|(view, _)| view.holds(scale, (px, py)))
		{
			return None;
		}
		let (x, y) = (px / BLOCK * BLOCK, py / BLOCK * BLOCK);
		let region = PixelRect::new(x, y, BLOCK.min(w - x), BLOCK.min(h - y));
		let picture =
			Picture { region: Some(region), ..Picture::new(self.parsed.svg.clone(), [w, h]) };
		self.asked = Some((View { scale, region }, Asked::new(doc, owner, picture, wake)));
		None
	}

	/// Lands the block read back (true when it did).
	pub fn probed(&mut self) -> bool {
		let Some((view, asked)) = &self.asked else {
			return false;
		};
		let Slot::Done(pixels) = asked.take() else {
			return false;
		};
		self.shown = Some((*view, pixels));
		self.asked = None;
		true
	}
}
