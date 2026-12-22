//! Pulls live PCM on the browser window's Web Audio callback.

use std::{
	cell::{Cell, RefCell},
	collections::BTreeMap,
	rc::Rc,
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
};

use js_sys::Promise;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{
	AudioBuffer, AudioContext, AudioContextOptions, AudioProcessingEvent, ScriptProcessorNode,
	Window,
};

use super::{AudioError, Fill};

const BUFFER_FRAMES: usize = 1024;

thread_local! {
	static NEXT_ID: Cell<u64> = const { Cell::new(0) };
	static OUTPUTS: RefCell<BTreeMap<u64, Playback>> = const { RefCell::new(BTreeMap::new()) };
	static AUDIO_REJECTION: Closure<dyn FnMut(JsValue)> = Closure::new(|err: JsValue| {
		tracing::debug!(?err, "Web Audio context operation rejected");
	});
}

/// The Send token for playback owned and used by the browser window thread.
#[derive(Debug)]
pub(super) struct Output {
	id:       u64,
	finished: Arc<AtomicBool>,
}

impl Output {
	/// Starts a window-owned Web Audio graph or silent timer.
	pub(super) fn start(
		sample_rate: u32,
		channels: u16,
		silent: bool,
		fill: Fill,
	) -> Result<Self, AudioError> {
		let finished = Arc::new(AtomicBool::new(false));
		let playback = if silent {
			Playback::Silent {
				_timer: Timer::start(sample_rate, channels, fill, Arc::clone(&finished))?,
			}
		} else {
			Playback::Audio {
				_graph: Graph::start(sample_rate, channels, fill, Arc::clone(&finished))?,
			}
		};
		let id = NEXT_ID.with(|next| {
			let id = next.get();
			next.set(id + 1);
			id
		});
		OUTPUTS.with_borrow_mut(|outputs| outputs.insert(id, playback));
		Ok(Self { id, finished })
	}

	/// Whether the last scheduled period has played.
	pub(super) fn finished(&self) -> bool {
		self.finished.load(Ordering::Acquire)
	}
}

impl Drop for Output {
	fn drop(&mut self) {
		let playback = OUTPUTS.with_borrow_mut(|outputs| outputs.remove(&self.id));
		drop(playback);
	}
}

enum Playback {
	Audio { _graph: Graph },
	Silent { _timer: Timer },
}

struct Timer {
	window:    Window,
	interval:  i32,
	_callback: Closure<dyn FnMut()>,
}

impl Timer {
	fn start(
		sample_rate: u32,
		channels: u16,
		fill: Fill,
		finished: Arc<AtomicBool>,
	) -> Result<Self, AudioError> {
		let window = web_sys::window()
			.ok_or_else(|| AudioError::Unsupported("live audio needs a browser window".into()))?;
		let mut samples = vec![0.0; (sample_rate as usize / 100).max(1) * usize::from(channels)];
		let mut fill = Some(fill);
		let interval = Rc::new(Cell::new(0));
		let callback = {
			let interval = Rc::clone(&interval);
			let window = window.clone();
			Closure::<dyn FnMut()>::own_aborting(move || {
				if let Some(pull) = &mut fill {
					if !pull(&mut samples) {
						fill = None;
					}
				} else {
					// One period has elapsed since the last call to the fill.
					finished.store(true, Ordering::Release);
					window.clear_interval_with_handle(interval.get());
				}
			})
		};
		let handle = window
			.set_interval_with_callback_and_timeout_and_arguments_0(
				callback.as_ref().unchecked_ref(),
				10,
			)
			.map_err(|err| backend_error("start silent timer", err))?;
		interval.set(handle);
		Ok(Self { window, interval: handle, _callback: callback })
	}
}

impl Drop for Timer {
	fn drop(&mut self) {
		self.window.clear_interval_with_handle(self.interval);
	}
}

struct Context(AudioContext);

impl Drop for Context {
	fn drop(&mut self) {
		if let Ok(promise) = self.0.close() {
			handle_rejection(&promise);
		}
	}
}

struct Graph {
	processor: ScriptProcessorNode,
	callback:  Closure<dyn FnMut(AudioProcessingEvent)>,
	context:   Context,
}

impl Graph {
	fn start(
		sample_rate: u32,
		channels: u16,
		fill: Fill,
		finished: Arc<AtomicBool>,
	) -> Result<Self, AudioError> {
		let options = AudioContextOptions::new();
		options.set_sample_rate(sample_rate as f32);
		let context = AudioContext::new_with_context_options(&options)
			.or_else(|_| AudioContext::new())
			.map(Context)
			.map_err(|err| backend_error("create context", err))?;
		let processor = context
			.0
			.create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(
				BUFFER_FRAMES as u32,
				0,
				u32::from(channels),
			)
			.map_err(|err| backend_error("create processor", err))?;
		let device_rate = f64::from(context.0.sample_rate());
		let step = f64::from(sample_rate) / device_rate;
		let period = BUFFER_FRAMES as f64 / device_rate;
		let mut source = Some((Render::new(usize::from(channels), step), fill));
		let mut end_time = f64::INFINITY;
		let clock = context.0.clone();
		let callback = Closure::<dyn FnMut(AudioProcessingEvent)>::own_aborting(
			move |event: AudioProcessingEvent| {
				if let Some((render, fill)) = &mut source {
					match event
						.output_buffer()
						.and_then(|buffer| render.write(&buffer, fill))
					{
						Ok(true) => {},
						Ok(false) => {
							end_time = event.playback_time() + period;
							source = None;
						},
						Err(err) => {
							tracing::warn!(?err, "Web Audio output stopped");
							source = None;
						},
					}
				} else if clock.current_time() >= end_time {
					// An untouched output buffer is silence. Check the context
					// clock, since callbacks can run ahead of their playback time.
					finished.store(true, Ordering::Release);
					end_time = f64::INFINITY;
				}
			},
		);
		let graph = Self { processor, callback, context };
		graph
			.processor
			.set_onaudioprocess(Some(graph.callback.as_ref().unchecked_ref()));
		graph
			.processor
			.connect_with_audio_node(&graph.context.0.destination())
			.map_err(|err| backend_error("connect processor", err))?;
		let resumed = graph
			.context
			.0
			.resume()
			.map_err(|err| backend_error("resume", err))?;
		handle_rejection(&resumed);
		Ok(graph)
	}
}

impl Drop for Graph {
	fn drop(&mut self) {
		self.processor.set_onaudioprocess(None);
		let _ = self.processor.disconnect();
	}
}

struct Render {
	channels: usize,
	step:     f64,
	phase:    f64,
	input:    Vec<f32>,
	planar:   Vec<f32>,
	eof:      bool,
}

impl Render {
	fn new(channels: usize, step: f64) -> Self {
		let input = if step == 1.0 {
			vec![0.0; BUFFER_FRAMES * channels]
		} else {
			let frames = (BUFFER_FRAMES as f64 * step).ceil() as usize + 2;
			Vec::with_capacity(frames * channels)
		};
		let planar = if channels == 1 && step == 1.0 {
			Vec::new()
		} else {
			vec![0.0; BUFFER_FRAMES]
		};
		Self { channels, step, phase: 0.0, input, planar, eof: false }
	}

	fn write(&mut self, out: &AudioBuffer, fill: &mut Fill) -> Result<bool, JsValue> {
		if self.step == 1.0 {
			let more = fill(&mut self.input);
			if self.channels == 1 {
				out.copy_to_channel(&self.input, 0)?;
			} else {
				for channel in 0..self.channels {
					for (sample, frame) in self
						.planar
						.iter_mut()
						.zip(self.input.chunks_exact(self.channels))
					{
						*sample = frame[channel];
					}
					out.copy_to_channel(&self.planar, channel as i32)?;
				}
			}
			return Ok(more);
		}

		// Retain the fractional cursor and interpolation lookahead across
		// callbacks at the browser's actual rate, even after the last fill.
		let end = self.phase + BUFFER_FRAMES as f64 * self.step;
		let last = self.phase + (BUFFER_FRAMES - 1) as f64 * self.step;
		let consumed = end as usize;
		let needed = (last as usize + 2).max(consumed) * self.channels;
		let mut available = self.input.len();
		if needed > available {
			self.input.resize(needed, 0.0);
			if !self.eof {
				self.eof = !fill(&mut self.input[available..]);
				available = needed;
			}
		}
		for channel in 0..self.channels {
			for (frame, sample) in self.planar.iter_mut().enumerate() {
				let pos = self.phase + frame as f64 * self.step;
				let whole = pos as usize;
				let idx = whole * self.channels + channel;
				let a = self.input[idx];
				let b = self.input[idx + self.channels];
				*sample = a + (b - a) * (pos - whole as f64) as f32;
			}
			out.copy_to_channel(&self.planar, channel as i32)?;
		}
		let consumed_samples = consumed * self.channels;
		if consumed_samples < available {
			self.input.copy_within(consumed_samples..available, 0);
		}
		self
			.input
			.truncate(available.saturating_sub(consumed_samples));
		self.phase = end - consumed as f64;
		Ok(!self.eof || !self.input.is_empty())
	}
}

fn handle_rejection(promise: &Promise) {
	AUDIO_REJECTION.with(|callback| {
		let _ = promise.catch(callback);
	});
}

fn backend_error(action: &str, error: JsValue) -> AudioError {
	AudioError::Failed(format!("Web Audio could not {action}: {error:?}"))
}
