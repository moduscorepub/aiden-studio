//! [`FrameStats`]: a drawn frame of the inspected document as the agent
//! keeps it, from the timing its driver hands the extension
//! ([`FrameTiming`]).

use aiden_window::FrameTiming;

/// One frame of the inspected window, in ms of wall time per phase unless
/// noted: what `aiden-window`'s frame timing records, handed to
/// [`Inspector::frame`](crate::Inspector::frame) while the devtools are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FrameStats {
	/// When the frame ran, on [`Driver::now`](aiden_window::Driver::now)'s
	/// clock.
	pub at:       f64,
	/// Input handling since the previous frame.
	pub input:    f64,
	/// The app's tick.
	pub tick:     f64,
	/// Document update (animations, callbacks, style, layout).
	pub update:   f64,
	/// Restyle time inside tick + update.
	pub style:    f64,
	/// Layout time inside tick + update.
	pub layout:   f64,
	/// Display-list build.
	pub paint:    f64,
	/// Renderer CPU time (plan, encode, acquire, present).
	pub render:   f64,
	/// GPU time, when the device has timestamps.
	pub gpu:      Option<f64>,
	/// Thread CPU time of the frame's main-thread work.
	pub thread:   f64,
	/// Elements restyled.
	pub restyled: u32,
	/// Boxes laid out.
	pub laid_out: u32,
	/// Boxes whose layout was written.
	pub emitted:  u32,
	/// Style and layout passes.
	pub flushes:  u32,
	/// Input events since the previous frame.
	pub events:   u32,
	/// Wakes since the previous frame.
	pub wakes:    u32,
	/// Running animations asked for the next frame.
	pub animated: bool,
	/// The app's tick asked for the next frame.
	pub ticked:   bool,
}

impl From<&FrameTiming<'_>> for FrameStats {
	/// The Performance panel's view of a drawn frame: the driver's sample
	/// with the GPU time that came in with it and the input events and
	/// wakes since the previous frame.
	fn from(timing: &FrameTiming<'_>) -> Self {
		let sample = timing.sample;
		let gfx = &sample.gfx;
		Self {
			at:       timing.at,
			input:    sample.input,
			tick:     sample.tick,
			update:   sample.update,
			style:    sample.style,
			layout:   sample.layout,
			paint:    sample.paint,
			render:   gfx.acquire_ms + gfx.plan_ms + gfx.fragments_ms + gfx.encode_ms + gfx.present_ms,
			gpu:      timing.gpu,
			thread:   sample.thread,
			restyled: sample.restyled,
			laid_out: sample.laid_out,
			emitted:  sample.emitted,
			flushes:  sample.flushes,
			events:   timing.events,
			wakes:    timing.wakes,
			animated: sample.why.anim,
			ticked:   sample.why.tick,
		}
	}
}
