//! Performance: the inspected window's frame timing.
//!
//! [`frame`] keeps the last [`RING`] frames ([`FrameStats`], fed by the
//! driver for every drawn frame). While the panel shows, [`publish`]
//! republishes at most every [`EVERY`] ms: FPS and frame time over the last
//! second, the last [`CHART`] frames by [`Phase`] for the bar chart, and the
//! performance monitor's series ([`Metric`]), sampled every [`SAMPLE`] ms.
//! A recording ([`Request::Record`]) keeps every frame until it stops, then
//! publishes them with their [`Summary`]. [`Request::Trace`] starts and stops
//! a Perfetto trace of the whole process ([`aiden_trace::profile`]).

pub mod view;

use std::{collections::VecDeque, path::PathBuf};

use aiden_i18n::tr;
use aiden_trace::profile::{self, Stopping};

use crate::{agent::Cx, link::Tab, target::FrameStats};

/// Frames the ring keeps (a minute at 60 Hz).
pub const RING: usize = 3600;
/// Frames the live chart shows.
pub const CHART: usize = 240;
/// A 60 Hz frame's budget in ms: frames costing more are dropped.
pub const BUDGET: f64 = 1000.0 / 60.0;
/// Republish interval while frames arrive, in ms (10/s).
pub const EVERY: f64 = 100.0;
/// Performance-monitor sample interval, in ms.
pub const SAMPLE: f64 = 250.0;
/// Samples each monitor series keeps (30 s).
pub const MONITOR: usize = 120;
/// Frames a recording keeps before it stops growing (10 min at 60 Hz).
const RECORD_CAP: usize = 36_000;
/// Frames the summary's worst list names.
const WORST: usize = 10;

/// Where a frame's time went, in stacking order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
	/// Input handling.
	Input,
	/// The app's tick and the document update outside style and layout
	/// (animations, callbacks).
	Tick,
	/// Restyle.
	Style,
	/// Layout.
	Layout,
	/// Display-list build.
	Paint,
	/// Renderer CPU time.
	Render,
	/// GPU time (0 without timestamps).
	Gpu,
}

impl Phase {
	/// Every phase, bottom of the stack first.
	pub const ALL: [Self; 7] =
		[Self::Input, Self::Tick, Self::Style, Self::Layout, Self::Paint, Self::Render, Self::Gpu];

	/// The phase's label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Input => tr!("perf.input"),
			Self::Tick => tr!("perf.tick"),
			Self::Style => tr!("perf.style"),
			Self::Layout => tr!("perf.layout"),
			Self::Paint => tr!("perf.paint"),
			Self::Render => tr!("perf.render"),
			Self::Gpu => tr!("perf.gpu"),
		}
	}

	/// Its CSS key: the chart's colors are `--pf-<key>`.
	pub const fn key(self) -> &'static str {
		match self {
			Self::Input => "input",
			Self::Tick => "tick",
			Self::Style => "style",
			Self::Layout => "layout",
			Self::Paint => "paint",
			Self::Render => "render",
			Self::Gpu => "gpu",
		}
	}

	/// Ms `stats` spent in this phase. Style and layout run inside the tick
	/// and the update: [`Phase::Tick`] is the rest of both.
	pub fn of(self, stats: &FrameStats) -> f64 {
		match self {
			Self::Input => stats.input,
			Self::Tick => (stats.tick + stats.update - stats.style - stats.layout).max(0.0),
			Self::Style => stats.style,
			Self::Layout => stats.layout,
			Self::Paint => stats.paint,
			Self::Render => stats.render,
			Self::Gpu => stats.gpu.unwrap_or(0.0),
		}
	}
}

/// Each [`Phase`]'s ms in `stats`, in [`Phase::ALL`] order.
#[expect(clippy::cast_possible_truncation, reason = "chart heights need no f64 precision")]
pub fn phases(stats: &FrameStats) -> [f32; 7] {
	Phase::ALL.map(|p| p.of(stats) as f32)
}

/// A frame's cost: its phases' sum in ms (the height of its bar).
pub fn cost(stats: &FrameStats) -> f64 {
	Phase::ALL.iter().map(|p| p.of(stats)).sum()
}

/// Why frames ran: how many had each cause (a frame may have several).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Why {
	/// Input events arrived.
	pub input:     usize,
	/// Running animations asked for it.
	pub animation: usize,
	/// The app's tick asked for it.
	pub tick:      usize,
	/// A wake (a background result) arrived.
	pub wake:      usize,
	/// None of these (a resize, a timer, a paint request).
	pub other:     usize,
}

impl Why {
	/// Counts `stats`' causes.
	pub fn add(&mut self, stats: &FrameStats) {
		let mut any = false;
		for (on, count) in [
			(stats.events > 0, &mut self.input),
			(stats.animated, &mut self.animation),
			(stats.ticked, &mut self.tick),
			(stats.wakes > 0, &mut self.wake),
		] {
			if on {
				*count += 1;
				any = true;
			}
		}
		if !any {
			self.other += 1;
		}
	}

	/// `stats`' causes as a short label (`input, animation`).
	pub fn label(stats: &FrameStats) -> String {
		let mut out = Vec::new();
		if stats.events > 0 {
			out.push(tr!("perf.reason_input"));
		}
		if stats.animated {
			out.push(tr!("perf.reason_animation"));
		}
		if stats.ticked {
			out.push(tr!("perf.reason_tick"));
		}
		if stats.wakes > 0 {
			out.push(tr!("perf.reason_wake"));
		}
		if out.is_empty() {
			out.push(tr!("perf.reason_other"));
		}
		out.join(", ")
	}
}

/// The nearest-rank `p`th percentile (0–100) of `sorted` (ascending); 0
/// for none.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
	if sorted.is_empty() {
		return 0.0;
	}
	#[expect(
		clippy::cast_precision_loss,
		clippy::cast_possible_truncation,
		clippy::cast_sign_loss,
		reason = "frame counts stay far below 2^53; the rank is a small positive integer"
	)]
	let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
	sorted[rank.clamp(1, sorted.len()) - 1]
}

/// Median, 95th percentile and maximum of some ms values.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Stat {
	/// 50th percentile.
	pub p50: f64,
	/// 95th percentile.
	pub p95: f64,
	/// Largest.
	pub max: f64,
}

impl Stat {
	/// The stat of `values` (sorted in place).
	pub fn of(values: &mut [f64]) -> Self {
		values.sort_by(f64::total_cmp);
		Self {
			p50: percentile(values, 50.0),
			p95: percentile(values, 95.0),
			max: values.last().copied().unwrap_or(0.0),
		}
	}
}

/// What a stopped recording found.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Summary {
	/// Frames recorded.
	pub frames:    usize,
	/// Ms from the first frame to the last.
	pub span:      f64,
	/// Frames per second over the span.
	pub fps:       f64,
	/// Each frame's [`cost`].
	pub total:     Stat,
	/// Per [`Phase`], in [`Phase::ALL`] order.
	pub phases:    [Stat; 7],
	/// Indices of the costliest frames, costliest first (at most 10).
	pub worst:     Vec<usize>,
	/// Why frames ran.
	pub why:       Why,
	/// Elements restyled, all frames.
	pub restyled:  u64,
	/// Boxes laid out, all frames.
	pub laid_out:  u64,
	/// Frames over [`BUDGET`].
	pub dropped:   usize,
	/// The recording hit its cap and stopped keeping frames.
	pub truncated: bool,
}

impl Summary {
	/// Summarizes `frames` (in arrival order).
	pub fn of(frames: &[FrameStats], truncated: bool) -> Self {
		let mut out = Self { frames: frames.len(), truncated, ..Self::default() };
		let (Some(first), Some(last)) = (frames.first(), frames.last()) else {
			return out;
		};
		out.span = last.at - first.at;
		if out.span > 0.0 {
			out.fps = float(frames.len() - 1) * 1000.0 / out.span;
		}
		let mut values = Vec::with_capacity(frames.len());
		for (i, phase) in Phase::ALL.iter().enumerate() {
			values.clear();
			values.extend(frames.iter().map(|f| phase.of(f)));
			out.phases[i] = Stat::of(&mut values);
		}
		let costs: Vec<f64> = frames.iter().map(cost).collect();
		values.clear();
		values.extend_from_slice(&costs);
		out.total = Stat::of(&mut values);
		let mut order: Vec<usize> = (0..frames.len()).collect();
		order.sort_by(|a, b| costs[*b].total_cmp(&costs[*a]).then(a.cmp(b)));
		order.truncate(WORST);
		out.worst = order;
		for frame in frames {
			out.why.add(frame);
			out.restyled += u64::from(frame.restyled);
			out.laid_out += u64::from(frame.laid_out);
		}
		out.dropped = costs.iter().filter(|c| **c > BUDGET).count();
		out
	}
}

/// A performance-monitor series.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Metric {
	/// Frames in the last second.
	Fps,
	/// Mean main-thread CPU ms per frame over the last second.
	Cpu,
	/// Elements restyled in the last second.
	Restyles,
	/// Boxes laid out in the last second.
	Layouts,
	/// Live DOM nodes.
	Nodes,
	/// Elements with running animations.
	Animations,
}

impl Metric {
	/// Every series, in strip order.
	pub const ALL: [Self; 6] =
		[Self::Fps, Self::Cpu, Self::Restyles, Self::Layouts, Self::Nodes, Self::Animations];

	/// The series' label.
	pub fn label(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::Fps => tr!("perf.frame_rate"),
			Self::Cpu => tr!("perf.cpu_per_frame"),
			Self::Restyles => tr!("perf.restyles_s"),
			Self::Layouts => tr!("perf.layouts_s"),
			Self::Nodes => tr!("perf.dom_nodes"),
			Self::Animations => tr!("perf.animating"),
		}
	}

	/// Its CSS key: the sparkline's color is `--pf-m-<key>`.
	pub const fn key(self) -> &'static str {
		match self {
			Self::Fps => "fps",
			Self::Cpu => "cpu",
			Self::Restyles => "restyles",
			Self::Layouts => "layouts",
			Self::Nodes => "nodes",
			Self::Animations => "animations",
		}
	}

	/// `value` as the strip shows it.
	pub fn format(self, value: f32) -> String {
		match self {
			Self::Fps => tr!("perf.value_fps", value = format!("{value:.0}")),
			Self::Cpu => tr!("perf.value_ms", value = format!("{value:.1}")),
			Self::Restyles | Self::Layouts | Self::Nodes | Self::Animations => {
				#[expect(
					clippy::cast_possible_truncation,
					clippy::cast_sign_loss,
					reason = "the series hold small non-negative counts"
				)]
				let n = value.max(0.0).round() as u64;
				count(n)
			},
		}
	}
}

/// `n` with thousands separators (`12,345`).
pub fn count(n: impl TryInto<u64>) -> String {
	let digits = n.try_into().unwrap_or(u64::MAX).to_string();
	let mut out = String::with_capacity(digits.len() + digits.len() / 3);
	for (i, c) in digits.chars().enumerate() {
		if i > 0 && (digits.len() - i).is_multiple_of(3) {
			out.push(',');
		}
		out.push(c);
	}
	out
}

/// A finished Perfetto trace.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Saved {
	/// The trace file.
	#[serde(with = "crate::native_path")]
	pub path:   PathBuf,
	/// Entries written.
	pub events: u64,
	/// Its size in bytes.
	pub bytes:  u64,
}

/// The Perfetto trace's state.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Trace {
	/// The file being written while a trace records.
	#[serde(with = "crate::native_path::optional")]
	pub recording: Option<PathBuf>,
	/// The last trace that finished.
	pub saved:     Option<Saved>,
	/// Why the last start or stop failed.
	pub error:     Option<String>,
}

/// What the Performance panel shows.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Model {
	/// Bumped on every republish.
	pub version:   u64,
	/// Frames in the last second.
	pub fps:       f64,
	/// Mean frame [`cost`] over the last second, in ms.
	pub frame_ms:  f64,
	/// Frames over [`BUDGET`] among [`Model::chart`]'s.
	pub dropped:   usize,
	/// The last [`CHART`] frames' [`phases`], oldest first.
	pub chart:     Vec<[f32; 7]>,
	/// Each [`Metric`]'s samples, oldest first (at most [`MONITOR`]).
	pub monitor:   [Vec<f32>; 6],
	/// Frames recorded so far while recording.
	pub recording: Option<usize>,
	/// The last recording's frames.
	pub recorded:  Vec<FrameStats>,
	/// Their summary.
	pub summary:   Option<Summary>,
	/// The Perfetto trace.
	pub trace:     Trace,
}

/// What the Performance panel asks of the agent.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum Request {
	/// Starts (`true`) or stops a recording.
	Record(bool),
	/// Forgets the frames, the monitor's samples and the recording.
	Clear,
	/// Starts (`true`) or stops a Perfetto trace.
	Trace(bool),
}

/// The agent's Performance state for one inspected document.
#[derive(Debug, Default)]
pub struct State {
	/// The last [`RING`] frames.
	ring:      VecDeque<FrameStats>,
	/// Frames arrived since the last publish.
	fresh:     bool,
	/// The frames of the recording under way.
	recording: Option<Vec<FrameStats>>,
	/// The recording hit [`RECORD_CAP`].
	truncated: bool,
	/// When the live parts were last published.
	last:      f64,
	/// When the monitor last sampled (`None` until it has).
	sampled:   Option<f64>,
	/// Each [`Metric`]'s samples.
	monitor:   [VecDeque<f32>; 6],
	/// The panel showed at the last publish.
	shown:     bool,
	/// The stopped Perfetto trace, until its writer has finished the file.
	stopping:  Option<Stopping>,
}

/// Applies `request`.
pub(crate) fn serve(state: &mut State, cx: &mut Cx<'_>, model: &mut Model, request: Request) {
	match request {
		Request::Record(true) => {
			state.recording = Some(Vec::new());
			state.truncated = false;
			model.recording = Some(0);
			model.recorded.clear();
			model.summary = None;
		},
		Request::Record(false) => {
			let Some(frames) = state.recording.take() else {
				return;
			};
			model.recording = None;
			model.summary = Some(Summary::of(&frames, state.truncated));
			model.recorded = frames;
		},
		Request::Clear => {
			state.ring.clear();
			state.monitor.iter_mut().for_each(VecDeque::clear);
			state.sampled = None;
			if let Some(frames) = &mut state.recording {
				frames.clear();
			}
			model.recorded.clear();
			model.summary = None;
			live(state, cx, model);
		},
		Request::Trace(on) => trace(state, model, on),
	}
	cx.bump(&mut model.version);
}

/// Starts or stops the Perfetto trace; a stopped one shows once its writer
/// has finished the file ([`finish_trace`]).
fn trace(state: &mut State, model: &mut Model, on: bool) {
	let trace = &mut model.trace;
	trace.error = None;
	if on {
		match profile::start(None) {
			Ok(path) => trace.recording = Some(path),
			Err(why) => trace.error = Some(why),
		}
	} else {
		trace.recording = None;
		match profile::stop() {
			Some(stopping) => {
				trace.saved = None;
				state.stopping = Some(stopping);
			},
			None => trace.error = Some(tr!("perf.no_trace_is_recording").into_owned()),
		}
	}
}

/// Shows the stopped trace once its writer has finished the file; whether
/// it did since the last call.
fn finish_trace(state: &mut State, model: &mut Model) -> bool {
	if !state.stopping.as_ref().is_some_and(Stopping::done) {
		return false;
	}
	match state.stopping.take().and_then(Stopping::wait) {
		Some(done) => {
			model.trace.saved =
				Some(Saved { path: done.path, events: done.events, bytes: done.bytes });
		},
		None => model.trace.error = Some(tr!("perf.the_trace_was_not_finished").into_owned()),
	}
	true
}

/// Brings `model` up to date while the panel shows: the monitor every
/// [`SAMPLE`] ms, the live parts at most every [`EVERY`] ms while frames
/// arrive.
pub(crate) fn publish(state: &mut State, cx: &mut Cx<'_>, model: &mut Model) {
	if cx.view.tab != Tab::Performance {
		state.shown = false;
		return;
	}
	let opened = !state.shown;
	state.shown = true;
	let mut changed = finish_trace(state, model);
	let recording = profile::recording();
	if recording != model.trace.recording {
		model.trace.recording = recording;
		changed = true;
	}
	let due = state.sampled.is_none_or(|at| cx.now - at >= SAMPLE);
	if due {
		state.sampled = Some(cx.now);
		sample(state, cx);
		changed = true;
	}
	cx.again(SAMPLE - state.sampled.map_or_default(|at| cx.now - at));
	if opened || (state.fresh && cx.due(&mut state.last, EVERY)) {
		state.last = cx.now;
		changed = true;
	}
	if changed {
		live(state, cx, model);
		cx.bump(&mut model.version);
	}
}

/// Rebuilds the model's live parts from the ring and the monitor.
fn live(state: &mut State, cx: &Cx<'_>, model: &mut Model) {
	state.fresh = false;
	let second = last_second(&state.ring, cx.now);
	model.fps = float(second.len());
	model.frame_ms = if second.is_empty() {
		0.0
	} else {
		second.iter().map(cost).sum::<f64>() / float(second.len())
	};
	model.chart.clear();
	let skip = state.ring.len().saturating_sub(CHART);
	model.chart.extend(state.ring.iter().skip(skip).map(phases));
	model.dropped = state
		.ring
		.iter()
		.skip(skip)
		.filter(|f| cost(f) > BUDGET)
		.count();
	for (series, samples) in model.monitor.iter_mut().zip(&state.monitor) {
		series.clear();
		series.extend(samples.iter().copied());
	}
	model.recording = state.recording.as_ref().map(Vec::len);
}

/// The ring's frames from the last second before `now`.
fn last_second(ring: &VecDeque<FrameStats>, now: f64) -> Vec<FrameStats> {
	ring
		.iter()
		.rev()
		.take_while(|f| f.at > now - 1000.0)
		.copied()
		.collect()
}

/// `n` as a float (counts stay far below 2⁵³).
#[expect(clippy::cast_precision_loss, reason = "counts stay far below 2^53")]
pub const fn float(n: usize) -> f64 {
	n as f64
}

/// Appends one sample to every monitor series.
#[expect(
	clippy::cast_possible_truncation,
	clippy::cast_precision_loss,
	reason = "monitor values need no f64 precision"
)]
fn sample(state: &mut State, cx: &mut Cx<'_>) {
	let second = last_second(&state.ring, cx.now);
	let cpu = if second.is_empty() {
		0.0
	} else {
		second.iter().map(|f| f.thread).sum::<f64>() / float(second.len())
	};
	let restyles: u64 = second.iter().map(|f| u64::from(f.restyled)).sum();
	let layouts: u64 = second.iter().map(|f| u64::from(f.laid_out)).sum();
	let doc = cx.doc();
	let values = [
		second.len() as f32,
		cpu as f32,
		restyles as f32,
		layouts as f32,
		doc.nodes.len() as f32,
		doc.anim().running().len() as f32,
	];
	for (series, value) in state.monitor.iter_mut().zip(values) {
		if series.len() == MONITOR {
			series.pop_front();
		}
		series.push_back(value);
	}
}

/// Records one frame of the inspected window.
pub(crate) fn frame(state: &mut State, stats: &FrameStats) {
	if state.ring.len() == RING {
		state.ring.pop_front();
	}
	state.ring.push_back(*stats);
	state.fresh = true;
	if let Some(frames) = &mut state.recording {
		if frames.len() < RECORD_CAP {
			frames.push(*stats);
		} else {
			state.truncated = true;
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{BUDGET, Phase, Request, Stat, Summary, percentile};
	use crate::{FrameStats, Request as Top, testing::Pair};

	/// A frame at `at` ms whose phases add up to `ms` (all in paint).
	fn frame(at: f64, ms: f64) -> FrameStats {
		FrameStats { at, paint: ms, ..FrameStats::default() }
	}

	#[test]
	fn percentiles_use_the_nearest_rank() {
		let sorted: Vec<f64> = (1..=20).map(f64::from).collect();
		assert_eq!(percentile(&sorted, 50.0), 10.0);
		assert_eq!(percentile(&sorted, 95.0), 19.0);
		assert_eq!(percentile(&sorted, 100.0), 20.0);
		assert_eq!(percentile(&sorted, 0.0), 1.0, "the lowest rank is the first value");
		assert_eq!(percentile(&[], 50.0), 0.0);
		let mut values = vec![3.0, 1.0, 2.0];
		assert_eq!(Stat::of(&mut values), Stat { p50: 2.0, p95: 3.0, max: 3.0 });
	}

	#[test]
	fn tick_excludes_the_style_and_layout_it_contains() {
		let stats = FrameStats {
			tick: 2.0,
			update: 6.0,
			style: 3.0,
			layout: 4.0,
			gpu: Some(1.5),
			..FrameStats::default()
		};
		assert_eq!(Phase::Tick.of(&stats), 1.0);
		assert_eq!(Phase::Gpu.of(&stats), 1.5);
		assert_eq!(super::cost(&stats), 9.5);
	}

	#[test]
	fn a_summary_ranks_the_worst_frames_and_counts_drops_and_causes() {
		let mut frames: Vec<FrameStats> = (0..10)
			.map(|i| frame(f64::from(i) * 10.0, f64::from(i)))
			.collect();
		frames[3].paint = 40.0;
		frames[7].paint = 20.0;
		frames[2].events = 2;
		frames[2].animated = true;
		frames[5].restyled = 7;
		frames[6].laid_out = 4;
		let s = Summary::of(&frames, false);
		assert_eq!(s.frames, 10);
		assert_eq!(s.span, 90.0);
		assert_eq!(s.fps, 100.0, "9 intervals in 90 ms");
		assert_eq!(&s.worst[..3], &[3, 7, 9]);
		assert_eq!(s.dropped, 2, "40 and 20 ms are over {BUDGET:.1}");
		assert_eq!(s.total.max, 40.0);
		let paint = Phase::ALL.iter().position(|p| *p == Phase::Paint).unwrap();
		assert_eq!(s.phases[paint].p50, 5.0, "the 5th of 10 sorted");
		assert_eq!(s.why.input, 1);
		assert_eq!(s.why.animation, 1);
		assert_eq!(s.why.other, 9);
		assert_eq!((s.restyled, s.laid_out), (7, 4));
		assert_eq!(Summary::of(&[], false), Summary::default());
	}

	#[test]
	fn a_recording_keeps_the_frames_between_start_and_stop() {
		let mut p = Pair::default();
		p.front.show(crate::Tab::Performance);
		p.inspector.frame(&frame(1.0, 2.0));
		p.send(Top::Perf(Request::Record(true)));
		p.settle();
		assert_eq!(p.front.model().perf.recording, Some(0));
		for i in 0..5 {
			p.inspector.frame(&frame(f64::from(i) * 16.0, 30.0));
		}
		p.send(Top::Perf(Request::Record(false)));
		p.settle();
		let model = p.front.model();
		assert_eq!(model.perf.recording, None);
		assert_eq!(model.perf.recorded.len(), 5, "frames before the start are left out");
		let summary = model.perf.summary.as_ref().expect("a summary");
		assert_eq!(summary.dropped, 5);
		assert!(!model.perf.chart.is_empty(), "the live chart shows the ring");
	}
}
