//! Recording ([`Commands`]): a `GPUCommandEncoder` written as the front
//! records, its passes begun from descriptors made once per device
//! ([`Forms`]), and submission, which finishes the encoders and appends the
//! stopwatches' readback.

use std::{ops::Range, rc::Rc};

use js_sys::Array;
use aiden_color::PremulRgba;
use aiden_math::Rect;
use wasm_bindgen::JsValue;

use super::{
	Kept, Shared, WebGpu, gpu_error,
	sys::{Dict, GpuCommandEncoder, GpuRenderPassEncoder},
	watch::{self, Stopwatch},
};
use crate::gpu::{
	backend,
	types::{Error, Load, PassDesc, Store, TextureCopy},
};

/// The descriptors of passes and copies, made once and refilled for each.
///
/// `beginRenderPass` and `copyTextureToTexture` read them as they are
/// called, so one set serves every recorder of the device.
pub(super) struct Forms {
	pass:       Dict,
	color:      Dict,
	clear:      Dict,
	depth:      Dict,
	stamps:     Dict,
	src:        Dict,
	src_origin: Dict,
	dst:        Dict,
	dst_origin: Dict,
	extent:     Dict,
}

impl Forms {
	/// The descriptors, with what never changes filled in.
	pub(super) fn new() -> Self {
		let forms = Self {
			pass:       Dict::new(),
			color:      Dict::new(),
			clear:      Dict::new(),
			depth:      Dict::new(),
			stamps:     Dict::new(),
			src:        Dict::new(),
			src_origin: Dict::new(),
			dst:        Dict::new(),
			dst_origin: Dict::new(),
			extent:     Dict::new(),
		};
		let attachments = Array::new();
		attachments.push(&forms.color);
		forms.pass.set_color_attachments(&attachments);
		forms.color.set_clear_value(&forms.clear);
		// The depth attachment is cleared to 1 and never kept.
		forms.depth.set_depth_clear_value(1.0);
		forms.depth.set_depth_load_op("clear");
		forms.depth.set_depth_store_op("discard");
		for (copy, origin) in [(&forms.src, &forms.src_origin), (&forms.dst, &forms.dst_origin)] {
			copy.set_mip_level(0);
			origin.set_z(0);
			copy.set_origin(origin);
		}
		forms
	}
}

/// A recorder: a command encoder.
///
/// It keeps what its commands name from being destroyed until they are
/// submitted.
#[derive(Debug)]
pub struct Commands {
	shared:  Rc<Shared>,
	encoder: GpuCommandEncoder,
	pass:    Option<GpuRenderPassEncoder>,
	keep:    Vec<Kept>,
	/// The stopwatch laps its passes stamp.
	stamps:  Vec<(Stopwatch, u32)>,
}

impl Commands {
	/// A recorder on `shared`'s device.
	pub(super) fn new(shared: &Rc<Shared>) -> Result<Self, Error> {
		Ok(Self {
			shared:  Rc::clone(shared),
			encoder: shared.device.create_command_encoder().map_err(gpu_error)?,
			pass:    None,
			keep:    Vec::new(),
			stamps:  Vec::new(),
		})
	}
}

impl backend::Commands<WebGpu> for Commands {
	fn begin_pass(&mut self, desc: &PassDesc<'_, WebGpu>) {
		let forms = &self.shared.forms;
		let words = &self.shared.words;
		forms.color.set_view(&desc.color.0.target);
		self.keep.push(Kept::Texture(desc.color.clone()));
		if let Some(resolve) = desc.resolve {
			forms.color.set_resolve_target(&resolve.0.target);
			self.keep.push(Kept::Texture(resolve.clone()));
		} else {
			forms.color.set_resolve_target(&JsValue::UNDEFINED);
		}
		match desc.load {
			Load::Clear(PremulRgba([r, g, b, a])) => {
				forms.clear.set_r(f64::from(r));
				forms.clear.set_g(f64::from(g));
				forms.clear.set_b(f64::from(b));
				forms.clear.set_a(f64::from(a));
				forms.color.set_load_op(&words.clear);
			},
			Load::Load => forms.color.set_load_op(&words.load),
		}
		forms.color.set_store_op(match desc.store {
			Store::Store => &words.store,
			Store::Discard => &words.discard,
		});
		if let Some(depth) = desc.depth {
			forms.depth.set_view(&depth.0.target);
			forms.pass.set_depth_stencil_attachment(&forms.depth);
			self.keep.push(Kept::Texture(depth.clone()));
		} else {
			forms.pass.set_depth_stencil_attachment(&JsValue::UNDEFINED);
		}
		if let Some(stamp) = desc
			.stamp
			.filter(|stamp| (stamp.begin || stamp.end) && stamp.lap < stamp.watch.laps())
		{
			let first = stamp.lap * 2;
			forms.stamps.set_query_set(stamp.watch.query_set());
			if stamp.begin {
				forms.stamps.set_beginning_of_pass_write_index(first);
			} else {
				forms
					.stamps
					.unset_beginning_of_pass_write_index(&JsValue::UNDEFINED);
			}
			if stamp.end {
				forms.stamps.set_end_of_pass_write_index(first + 1);
			} else {
				forms
					.stamps
					.unset_end_of_pass_write_index(&JsValue::UNDEFINED);
			}
			forms.pass.set_timestamp_writes(&forms.stamps);
			self.stamps.push((stamp.watch.clone(), stamp.lap));
		} else {
			forms.pass.set_timestamp_writes(&JsValue::UNDEFINED);
		}
		if cfg!(debug_assertions) {
			forms.pass.set_label(desc.label);
		}
		let pass = self.encoder.begin_render_pass(&forms.pass);
		// WebGPU has no render area: the scissor starts over it instead.
		if let Some([x, y, width, height]) = desc.area {
			pass.set_scissor_rect(x, y, width, height);
		}
		self.pass = Some(pass);
	}

	fn end_pass(&mut self) {
		if let Some(pass) = self.pass.take() {
			pass.end();
		}
	}

	fn viewport(&mut self, rect: Rect) {
		if let Some(pass) = &self.pass {
			pass.set_viewport(rect.x, rect.y, rect.w, rect.h, 0.0, 1.0);
		}
	}

	fn scissor(&mut self, [x, y, width, height]: [u32; 4]) {
		if let Some(pass) = &self.pass {
			pass.set_scissor_rect(x, y, width, height);
		}
	}

	fn pipeline(&mut self, pipeline: &super::Pipeline) {
		if let Some(pass) = &self.pass {
			pass.set_pipeline(&pipeline.0);
		}
	}

	fn bind(&mut self, group: u32, bindings: &super::Bindings, offsets: &[u32]) {
		let Some(pass) = &self.pass else {
			return;
		};
		if offsets.is_empty() {
			pass.set_bind_group(group, &bindings.0.raw);
		} else {
			// The offsets are already in wasm memory: the browser reads them
			// there, through the device's one view of it.
			let start = offsets.as_ptr() as usize / size_of::<u32>();
			self.shared.words(|memory| {
				pass.set_bind_group_with_offsets(
					group,
					&bindings.0.raw,
					memory,
					start as f64,
					offsets.len() as u32,
				);
			});
		}
		self.keep.push(Kept::Bindings(bindings.clone()));
	}

	fn vertices(&mut self, slot: u32, buffer: &super::Buffer, offset: u64) {
		if let Some(pass) = &self.pass {
			pass.set_vertex_buffer(slot, &buffer.0.raw, offset as f64);
			self.keep.push(Kept::Buffer(buffer.clone()));
		}
	}

	fn indices(&mut self, buffer: &super::Buffer, offset: u64) {
		if let Some(pass) = &self.pass {
			pass.set_index_buffer(&buffer.0.raw, &self.shared.words.uint32, offset as f64);
			self.keep.push(Kept::Buffer(buffer.clone()));
		}
	}

	fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
		if let Some(pass) = &self.pass {
			pass.draw(vertices.len() as u32, instances.len() as u32, vertices.start, instances.start);
		}
	}

	fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
		if let Some(pass) = &self.pass {
			pass.draw_indexed(
				indices.len() as u32,
				instances.len() as u32,
				indices.start,
				base_vertex,
				instances.start,
			);
		}
	}

	fn copy(&mut self, copy: &TextureCopy<'_, WebGpu>) {
		let forms = &self.shared.forms;
		forms.src.set_texture(&copy.src.0.raw);
		forms.src_origin.set_x(copy.src_at[0]);
		forms.src_origin.set_y(copy.src_at[1]);
		forms.dst.set_texture(&copy.dst.0.raw);
		forms.dst_origin.set_x(copy.dst_at[0]);
		forms.dst_origin.set_y(copy.dst_at[1]);
		forms.dst_origin.set_z(copy.dst_layer);
		forms.extent.set_width(copy.size[0]);
		forms.extent.set_height(copy.size[1]);
		forms.extent.set_depth_or_array_layers(copy.layers);
		self
			.encoder
			.copy_texture_to_texture(&forms.src, &forms.dst, &forms.extent);
		self.keep.push(Kept::Texture(copy.src.clone()));
		self.keep.push(Kept::Texture(copy.dst.clone()));
	}
}

/// Submits `commands` in order on `shared`'s queue.
///
/// The readback of the stopwatch laps they stamped follows them;
/// `submission` is the array the command buffers go through, emptied again
/// after.
pub(super) fn submit(
	shared: &Shared,
	submission: &Array,
	commands: impl IntoIterator<Item = Commands>,
) -> Result<(), Error> {
	// Held until the queue took them: what they name is destroyed only then.
	let mut held = Vec::new();
	let mut stamps: Vec<(Stopwatch, u32)> = Vec::new();
	for mut recorder in commands {
		if let Some(pass) = recorder.pass.take() {
			pass.end();
		}
		submission.push(&recorder.encoder.finish());
		for (watch, lap) in recorder.stamps.drain(..) {
			if !stamps
				.iter()
				.any(|(seen, seen_lap)| seen.same(&watch) && *seen_lap == lap)
			{
				stamps.push((watch, lap));
			}
		}
		held.push(recorder.keep);
	}
	let readbacks = if stamps.is_empty() {
		Vec::new()
	} else {
		match shared.device.create_command_encoder() {
			Ok(encoder) => {
				let readbacks = watch::record(shared, &encoder, &stamps);
				submission.push(&encoder.finish());
				readbacks
			},
			Err(error) => {
				shared.faults.raise(gpu_error(error));
				Vec::new()
			},
		}
	};
	let submitted = shared.queue.submit(submission);
	submission.set_length(0);
	drop(held);
	match submitted {
		Ok(()) => {
			for readback in readbacks {
				readback.start();
			}
			Ok(())
		},
		Err(error) => {
			for readback in readbacks {
				readback.fail();
			}
			Err(gpu_error(error))
		},
	}
}
