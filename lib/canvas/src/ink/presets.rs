//! Per-input ink presets, the pen types and the pen's pressure feel.

use std::sync::Arc;

use super::freehand::Opts;
use crate::model::{Color, Easing, FillStyle, Ink, InkPoint, Pen, Pressure};

/// The highlighter is this many times wider than the chosen size.
pub const HIGHLIGHTER_SCALE: f32 = 3.0;
/// The pen's thinning: ordinary writing reads even, 1.47× wider at 0.35
/// than at 0.1 and 1.73× at a firm 0.6, 2.5× from a feather touch to full
/// force (the old full thinning spanned 2.7–4×, tldraw's pen ~2.3×); an
/// average touch keeps 1.16× the nominal size.
pub const PEN_THINNING: f32 = 0.55;
/// The fountain pen's thinning: pressure only nudges its nib's size.
pub const FOUNTAIN_THINNING: f32 = 0.25;
/// The fountain pen's nib angle (see [`Ink::nib`]): its broad edge runs up
/// and to the right at 45°, as a right-handed calligrapher holds it.
pub const FOUNTAIN_NIB: f32 = -std::f32::consts::FRAC_PI_4;

/// The kind of pen the Draw tool draws with (Freeform's pens that vector
/// ink renders well; the highlighter is its own tool, Freeform's marker).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Brush {
	/// Pressure-sensitive ink that reads even.
	#[default]
	Pen,
	/// One even width whatever the pressure.
	Monoline,
	/// A flat nib at a fixed angle: broad across it, a hairline along it.
	Fountain,
}

impl Brush {
	/// Every brush, in menu order.
	pub const ALL: [Self; 3] = [Self::Pen, Self::Monoline, Self::Fountain];

	/// The brush `ink` was drawn with; `None` for a highlighter stroke.
	#[must_use]
	pub const fn of(ink: &Ink) -> Option<Self> {
		match ink.pen {
			Pen::Highlighter => None,
			Pen::Ink if ink.nib.is_some() => Some(Self::Fountain),
			Pen::Ink if ink.thinning == 0.0 => Some(Self::Monoline),
			Pen::Ink => Some(Self::Pen),
		}
	}
}

/// Redraws pen stroke `ink` with `brush`.
///
/// Its thinning, easing and nib become the brush's for the input it was
/// drawn with (its points and
/// their pressure stay). Highlighter strokes and strokes already of
/// `brush` stay as they are.
pub fn rebrush(ink: &mut Ink, brush: Brush) {
	if Brush::of(ink).is_none_or(|b| b == brush) {
		return;
	}
	let input = match ink.pressure {
		Pressure::Real => Input::Pen,
		Pressure::Simulated => Input::Mouse,
	};
	let p = params(input, Pen::Ink, brush, ink.size);
	ink.thinning = p.thinning;
	ink.easing = p.easing;
	ink.nib = p.nib;
}

/// What a stroke is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Input {
	/// A mouse or trackpad.
	Mouse,
	/// A pressure-sensitive pen.
	Pen,
	/// A finger.
	Touch,
}

/// The outline options a new stroke gets.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
	/// Nominal diameter in page units.
	pub size:       f32,
	/// How much pressure thins the stroke.
	pub thinning:   f32,
	/// Outline smoothing.
	pub smoothing:  f32,
	/// Input streamlining.
	pub streamline: f32,
	/// Pressure-to-width easing.
	pub easing:     Easing,
	/// Where the width comes from.
	pub pressure:   Pressure,
	/// The fountain pen's nib angle; `None` for a round tip.
	pub nib:        Option<f32>,
}

impl Params {
	/// An ink shape's properties with these options.
	#[must_use]
	pub const fn ink(&self, pen: Pen, color: Color, points: Arc<[InkPoint]>) -> Ink {
		Ink {
			pen,
			color,
			size: self.size,
			points,
			pressure: self.pressure,
			thinning: self.thinning,
			smoothing: self.smoothing,
			streamline: self.streamline,
			easing: self.easing,
			nib: self.nib,
			closed: false,
			fill: None,
			fill_style: FillStyle::Solid,
		}
	}

	/// The half width of a mark at an ordinary pressure (an average pen
	/// touch, or half pressure when simulated), page units: what a hovering
	/// tip previews.
	#[must_use]
	pub fn tip_radius(&self) -> f64 {
		Opts::new(
			self.size,
			self.thinning,
			self.smoothing,
			self.streamline,
			self.pressure,
			self.easing,
			self.nib,
		)
		.radius_at(f64::from(nominal(self.pressure)))
	}
}

/// The stored pressure of an ordinary mark: an average pen touch curved, or
/// half pressure when simulated (what dots and scribbles are drawn with).
pub(super) fn nominal(pressure: Pressure) -> f32 {
	match pressure {
		Pressure::Real => curve(AVERAGE_TOUCH),
		Pressure::Simulated => 0.5,
	}
}

/// The options for a stroke drawn with `input` and `pen` (with `brush`, for
/// the pen) at the chosen `size`.
///
/// Pens get real pressure through [`curve`] (smoothed by [`PenPressure`])
/// with [`PEN_THINNING`]; mice and fingers simulate pressure from speed.
/// A monoline never thins; a fountain pen gets the [`FOUNTAIN_NIB`] and
/// [`FOUNTAIN_THINNING`]. Every brush records the pen's pressure, so a
/// stroke can change brush later. The highlighter is three times wider and
/// never thins.
#[must_use]
pub fn params(input: Input, pen: Pen, brush: Brush, size: f32) -> Params {
	let mut params = match (pen, input) {
		(Pen::Highlighter, _) => {
			return Params {
				size:       size * HIGHLIGHTER_SCALE,
				thinning:   0.0,
				smoothing:  0.5,
				streamline: streamline_for(size),
				easing:     Easing::Sine,
				pressure:   Pressure::Simulated,
				nib:        None,
			};
		},
		(Pen::Ink, Input::Pen) => Params {
			size,
			thinning: PEN_THINNING,
			smoothing: 0.62,
			streamline: 0.28,
			easing: Easing::Pen,
			pressure: Pressure::Real,
			nib: None,
		},
		(Pen::Ink, Input::Mouse | Input::Touch) => Params {
			size,
			thinning: 0.5,
			smoothing: 0.5,
			streamline: streamline_for(size),
			easing: Easing::Sine,
			pressure: Pressure::Simulated,
			nib: None,
		},
	};
	match brush {
		Brush::Pen => {},
		Brush::Monoline => params.thinning = 0.0,
		Brush::Fountain => {
			params.thinning = FOUNTAIN_THINNING;
			params.nib = Some(FOUNTAIN_NIB);
		},
	}
	params
}

/// Streamlining for simulated-pressure strokes: 0.38 up to size 9, ramping
/// to 0.46 at size 16 and above (wider strokes chase the pointer more
/// lazily).
#[must_use]
pub fn streamline_for(size: f32) -> f32 {
	let t = (size - 9.0) / (16.0 - 9.0);
	(0.38 + t * (0.46 - 0.38)).clamp(0.38, 0.46)
}

/// Reported pressure in `0..=1` (0.5 when the input reported nonsense).
const fn normalized(raw: f32) -> f32 {
	if raw.is_finite() {
		raw.clamp(0.0, 1.0)
	} else {
		0.5
	}
}

/// The raw pressure of an average pen touch (iPad reports force over the
/// maximum force, so ordinary writing reads ~0.1–0.35): what a stroke
/// starts from and what a dot is drawn with.
pub const AVERAGE_TOUCH: f32 = 0.24;
/// The curve's floor: a feather touch still draws a hairline.
const CURVE_FLOOR: f32 = 0.1;
/// The curve's ease-out power: how quickly it rises out of light touches.
const CURVE_POWER: f32 = 2.25;

/// The pen's pressure curve, `floor + (1 − floor)·(1 − (1 − raw)^2.25)`.
///
/// Steep through ordinary writing (0.29 at 0.1, 0.66 at 0.35), flat near
/// full force, with a floor so a feather touch still draws.
#[must_use]
pub fn curve(raw: f32) -> f32 {
	let eased = 1.0 - (1.0 - normalized(raw)).powf(CURVE_POWER);
	(CURVE_FLOOR + (1.0 - CURVE_FLOOR) * eased).clamp(0.0, 1.0)
}

/// Smooths a pen's curved pressure along the stroke, so it reads even.
///
/// An exponential moving average against sensor noise, a slew limit by
/// distance (the pressure changes at most [`SLEW`](Self::SLEW) per stroke
/// size travelled, so a slow hook or a press at a stroke's end cannot
/// balloon into a blob) and a ramp-in (a stroke starts at an average touch
/// and takes the reported pressure in over its first
/// [`RAMP`](Self::RAMP) sizes: a Pencil's first forces are estimates).
#[derive(Clone, Copy, Debug, Default)]
pub struct PenPressure {
	ema: Option<f32>,
	/// Distance travelled since the first sample, stroke sizes.
	run: f32,
}

impl PenPressure {
	/// Weight of a new committed sample (the steep curve amplifies sensor
	/// noise, so samples lean on the average: ~3 samples to settle).
	const ALPHA: f32 = 0.35;
	/// Weight of a predicted sample (it does not advance the average).
	const PREDICTED_ALPHA: f32 = 0.5;
	/// Stroke sizes over which the reported pressure fades in from an
	/// average touch.
	pub const RAMP: f32 = 1.5;
	/// The most the curved pressure changes per stroke size travelled (the
	/// stroke's edge leans at most ~3°: light to heavy takes ~8 sizes).
	pub const SLEW: f32 = 0.08;

	/// The stored pressure of a real sample reporting `raw`, `step` stroke
	/// sizes from the previous sample. The first sample is an average touch.
	pub fn commit(&mut self, raw: f32, step: f32) -> f32 {
		let next = match self.ema {
			None => curve(AVERAGE_TOUCH),
			Some(ema) => {
				self.run += step.max(0.0);
				Self::toward(ema, raw, step, Self::ALPHA, self.run)
			},
		};
		self.ema = Some(next);
		next
	}

	/// The pressure of a predicted sample reporting `raw`, `step` stroke
	/// sizes past the last real one.
	#[must_use]
	pub fn predict(&self, raw: f32, step: f32) -> f32 {
		self.ema.map_or_else(
			|| curve(AVERAGE_TOUCH),
			|ema| Self::toward(ema, raw, step, Self::PREDICTED_ALPHA, self.run + step.max(0.0)),
		)
	}

	/// `ema` moved by `alpha` toward `raw` curved (faded in from an average
	/// touch over the first [`RAMP`](Self::RAMP) of `run`), by at most
	/// [`SLEW`](Self::SLEW) per size of `step`.
	fn toward(ema: f32, raw: f32, step: f32, alpha: f32, run: f32) -> f32 {
		let average = curve(AVERAGE_TOUCH);
		let target = average + (curve(raw) - average) * (run / Self::RAMP).min(1.0);
		let limit = Self::SLEW * step.max(0.0);
		ema + ((target - ema) * alpha).clamp(-limit, limit)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn presets_follow_the_input() {
		let pen = params(Input::Pen, Pen::Ink, Brush::Pen, 4.0);
		assert_eq!((pen.thinning, pen.smoothing, pen.streamline), (PEN_THINNING, 0.62, 0.28));
		assert_eq!((pen.easing, pen.pressure, pen.nib), (Easing::Pen, Pressure::Real, None));

		for input in [Input::Mouse, Input::Touch] {
			let p = params(input, Pen::Ink, Brush::Pen, 8.0);
			assert_eq!((p.thinning, p.smoothing, p.streamline), (0.5, 0.5, 0.38));
			assert_eq!((p.easing, p.pressure), (Easing::Sine, Pressure::Simulated));
			assert_eq!(p.size, 8.0);
		}

		for input in [Input::Mouse, Input::Pen, Input::Touch] {
			let h = params(input, Pen::Highlighter, Brush::Fountain, 8.0);
			assert_eq!(h.size, 24.0, "highlighter is three times wider");
			assert_eq!((h.thinning, h.smoothing, h.nib), (0.0, 0.5, None));
			assert_eq!((h.easing, h.pressure), (Easing::Sine, Pressure::Simulated));
		}
	}

	#[test]
	fn brushes_keep_the_input_and_set_thinning_and_nib() {
		for input in [Input::Pen, Input::Mouse] {
			let pen = params(input, Pen::Ink, Brush::Pen, 6.0);
			let mono = params(input, Pen::Ink, Brush::Monoline, 6.0);
			let fountain = params(input, Pen::Ink, Brush::Fountain, 6.0);
			assert_eq!((mono.thinning, mono.nib), (0.0, None));
			assert_eq!((fountain.thinning, fountain.nib), (FOUNTAIN_THINNING, Some(FOUNTAIN_NIB)));
			for p in [mono, fountain] {
				assert_eq!((p.size, p.pressure, p.streamline), (6.0, pen.pressure, pen.streamline));
			}
		}
	}

	#[test]
	fn a_stroke_changes_brush_and_back() {
		let points: Arc<[InkPoint]> =
			Arc::from([InkPoint { x: 0.0, y: 0.0, pressure: 0.4 }]);
		let pen =
			params(Input::Pen, Pen::Ink, Brush::Pen, 4.0).ink(Pen::Ink, Color::default(), points);
		assert_eq!(Brush::of(&pen), Some(Brush::Pen));
		for brush in [Brush::Fountain, Brush::Monoline, Brush::Pen] {
			let mut ink = pen.clone();
			rebrush(&mut ink, brush);
			assert_eq!(Brush::of(&ink), Some(brush));
			rebrush(&mut ink, Brush::Pen);
			assert_eq!(ink, pen, "back to the pen as drawn");
		}
		let mut old = Ink { thinning: 1.0, ..pen };
		rebrush(&mut old, Brush::Pen);
		assert_eq!(old.thinning, 1.0, "a stroke of the brush already stays as it is");
		let mut marker = params(Input::Pen, Pen::Highlighter, Brush::Pen, 4.0).ink(
			Pen::Highlighter,
			Color::default(),
			old.points.clone(),
		);
		let before = marker.clone();
		rebrush(&mut marker, Brush::Fountain);
		assert_eq!((Brush::of(&marker), marker), (None, before), "the highlighter has no brush");
	}

	#[test]
	fn streamline_ramps_between_sizes_nine_and_sixteen() {
		assert_eq!(streamline_for(2.0), 0.38);
		assert_eq!(streamline_for(9.0), 0.38);
		assert!((streamline_for(12.5) - 0.42).abs() < 1e-6);
		assert_eq!(streamline_for(16.0), 0.46);
		assert_eq!(streamline_for(40.0), 0.46);
	}

	#[test]
	fn pen_pressure_curve_rises_from_a_floor_and_saturates() {
		assert_eq!(curve(0.0), CURVE_FLOOR, "a feather touch still draws");
		let samples: Vec<f32> = (0..=100).map(|i| curve(i as f32 / 100.0)).collect();
		assert!(samples.is_sorted_by(|a, b| a < b), "strictly rising");
		assert_eq!(curve(1.0), 1.0);
		assert_eq!(curve(f32::NAN), curve(0.5), "nonsense reads as half pressure");
		assert_eq!(curve(3.0), 1.0);
		assert_eq!(curve(-1.0), CURVE_FLOOR);
	}

	#[test]
	fn pen_pressure_starts_average_and_predictions_do_not_advance_it() {
		let average = curve(AVERAGE_TOUCH);
		for raw in [0.0, 1.0] {
			let first = PenPressure::default().commit(raw, 0.0);
			assert_eq!(first, average, "the first force is an estimate");
		}
		let mut p = PenPressure::default();
		p.commit(1.0, 0.0);
		// Far past the ramp, in one long step: neither limit holds it back.
		let predicted = p.predict(1.0, 100.0);
		assert!((predicted - (average + (1.0 - average) * 0.5)).abs() < 1e-6);
		let next = p.commit(1.0, 100.0);
		assert!(
			(next - (average + (1.0 - average) * PenPressure::ALPHA)).abs() < 1e-6,
			"prediction left the average alone"
		);
		let after = p.commit(1.0, 1.0);
		assert!(after > next && after < 1.0);
	}

	#[test]
	fn pen_pressure_changes_at_most_its_slew_per_size_travelled() {
		// A slow hook pressed hard: many samples over half a size.
		let mut p = PenPressure::default();
		let mut last = p.commit(0.2, 0.0);
		for _ in 0..40 {
			last = p.commit(0.2, 0.25);
		}
		let start = last;
		for _ in 0..50 {
			let next = p.commit(1.0, 0.01);
			assert!(next - last <= PenPressure::SLEW * 0.01 + 1e-6);
			last = next;
		}
		assert!(last - start <= PenPressure::SLEW * 0.5 + 1e-5, "{start} → {last}");
		// And it still gets there over a longer stretch.
		for _ in 0..200 {
			last = p.commit(1.0, 0.25);
		}
		assert!(last > 0.98, "{last}");
	}

	#[test]
	fn pen_pressure_ramps_in_from_an_average_touch() {
		let average = curve(AVERAGE_TOUCH);
		let settle = |steps: usize, step: f32| {
			let mut p = PenPressure::default();
			let mut last = p.commit(1.0, 0.0);
			for _ in 0..steps {
				last = p.commit(1.0, step);
			}
			last
		};
		// A press a little firmer than average, so the slew does not bind.
		let raw = 0.3;
		let full = (curve(raw) - average) * PenPressure::ALPHA;
		assert!(full > 0.0 && full < PenPressure::SLEW * PenPressure::RAMP / 3.0);
		let mut p = PenPressure::default();
		p.commit(raw, 0.0);
		let early = p.commit(raw, PenPressure::RAMP / 3.0) - average;
		assert!((early - full / 3.0).abs() < 1e-6, "a third in, a third of the pressure: {early}");
		let mut q = PenPressure::default();
		q.commit(raw, 0.0);
		let late = q.commit(raw, PenPressure::RAMP) - average;
		assert!((late - full).abs() < 1e-6, "past the ramp, all of it: {late}");
		assert!(settle(4, 0.25) < settle(40, 0.25), "pressure keeps rising past the ramp");
		// Rising pressure only ever widens.
		let widths: Vec<f32> = (0..30).map(|n| settle(n, 0.25)).collect();
		assert!(widths.is_sorted());
	}
}
