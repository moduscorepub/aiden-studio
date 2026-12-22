//! A recorder: a compact list of what to do, replayed on the device's
//! thread at submission (GL's context belongs to that one thread).

use std::{ops::Range, sync::Arc};

use aiden_math::Rect;

use super::{
	Gl,
	resources::{BufferInner, GlBindings, GlBuffer, GlPipeline, GlTexture, TextureInner},
	watch::Watch,
};
use crate::gpu::{
	backend::Commands,
	types::{Load, MAX_DYNAMIC, PassDesc, Store, TextureCopy},
};

/// A pass boundary's timestamp: the stopwatch and its lap.
pub type Stamp = (Arc<Watch>, u32);

/// How a pass begins and ends.
#[derive(Debug)]
pub struct Begin {
	/// The color attachment.
	pub color:   Arc<TextureInner>,
	/// What a multisampled color resolves into.
	pub resolve: Option<Arc<TextureInner>>,
	/// The depth attachment.
	pub depth:   Option<Arc<TextureInner>>,
	/// What the color holds as the pass begins.
	pub load:    Load,
	/// Whether the color's own texels are kept.
	pub store:   Store,
	/// The texels the pass touches (`None`: all).
	pub area:    Option<[u32; 4]>,
	/// The stamp of its beginning.
	pub opening: Option<Stamp>,
	/// The stamp of its end.
	pub closing: Option<Stamp>,
}

/// A texel copy.
#[derive(Debug)]
pub struct Texels {
	/// The source.
	pub src:       Arc<TextureInner>,
	/// Its top-left texel read.
	pub src_at:    [u32; 2],
	/// The destination.
	pub dst:       Arc<TextureInner>,
	/// Its top-left texel written.
	pub dst_at:    [u32; 2],
	/// Width and height.
	pub size:      [u32; 2],
	/// Layers, from 0.
	pub layers:    u32,
	/// The destination layer the first one lands in.
	pub dst_layer: u32,
}

/// One recorded command.
#[derive(Debug)]
pub enum Op {
	/// Begins a pass.
	Begin(Box<Begin>),
	/// Ends it.
	End,
	/// Maps clip space onto a rectangle.
	Viewport(Rect),
	/// Limits draws to a rectangle.
	Scissor([u32; 4]),
	/// Draws with a pipeline.
	Pipeline(GlPipeline),
	/// Binds a group.
	Bind {
		/// The group index.
		group:    u8,
		/// Its resources.
		bindings: GlBindings,
		/// The dynamic offsets.
		offsets:  [u32; MAX_DYNAMIC],
	},
	/// Reads a vertex slot from a buffer.
	Vertices {
		/// The slot.
		slot:   u8,
		/// The buffer.
		buffer: Arc<BufferInner>,
		/// Byte offset.
		offset: u64,
	},
	/// Reads indices from a buffer.
	Indices {
		/// The buffer.
		buffer: Arc<BufferInner>,
		/// Byte offset.
		offset: u64,
	},
	/// Draws.
	Draw {
		/// Vertices.
		vertices:  Range<u32>,
		/// Instances.
		instances: Range<u32>,
	},
	/// Draws indexed.
	DrawIndexed {
		/// Indices.
		indices:     Range<u32>,
		/// Added to each index.
		base_vertex: i32,
		/// Instances.
		instances:   Range<u32>,
	},
	/// Copies texels.
	Copy(Box<Texels>),
}

/// A recorder.
#[derive(Debug, Default)]
pub struct GlCommands {
	/// What it recorded.
	pub ops:    Vec<Op>,
	/// The laps its passes stamp, once per stamp.
	pub stamps: Vec<(Arc<Watch>, u32)>,
}

impl Commands<Gl> for GlCommands {
	fn begin_pass(&mut self, desc: &PassDesc<'_, Gl>) {
		let (mut opening, mut closing) = (None, None);
		if let Some(stamp) = &desc.stamp {
			let lap = (Arc::clone(&stamp.watch.0), stamp.lap);
			if stamp.begin {
				self.stamps.push(lap.clone());
				opening = Some(lap.clone());
			}
			if stamp.end {
				self.stamps.push(lap.clone());
				closing = Some(lap);
			}
		}
		self.ops.push(Op::Begin(Box::new(Begin {
			color: Arc::clone(&desc.color.0),
			resolve: desc.resolve.map(|t| Arc::clone(&t.0)),
			depth: desc.depth.map(|t| Arc::clone(&t.0)),
			load: desc.load,
			store: desc.store,
			area: desc.area,
			opening,
			closing,
		})));
	}

	fn end_pass(&mut self) {
		self.ops.push(Op::End);
	}

	fn viewport(&mut self, rect: Rect) {
		self.ops.push(Op::Viewport(rect));
	}

	fn scissor(&mut self, rect: [u32; 4]) {
		self.ops.push(Op::Scissor(rect));
	}

	fn pipeline(&mut self, pipeline: &GlPipeline) {
		self.ops.push(Op::Pipeline(pipeline.clone()));
	}

	fn bind(&mut self, group: u32, bindings: &GlBindings, offsets: &[u32]) {
		let mut dynamic = [0; MAX_DYNAMIC];
		for (slot, offset) in dynamic.iter_mut().zip(offsets) {
			*slot = *offset;
		}
		self.ops.push(Op::Bind {
			group:    group as u8,
			bindings: bindings.clone(),
			offsets:  dynamic,
		});
	}

	fn vertices(&mut self, slot: u32, buffer: &GlBuffer, offset: u64) {
		self
			.ops
			.push(Op::Vertices { slot: slot as u8, buffer: Arc::clone(&buffer.0), offset });
	}

	fn indices(&mut self, buffer: &GlBuffer, offset: u64) {
		self
			.ops
			.push(Op::Indices { buffer: Arc::clone(&buffer.0), offset });
	}

	fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
		self.ops.push(Op::Draw { vertices, instances });
	}

	fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
		self
			.ops
			.push(Op::DrawIndexed { indices, base_vertex, instances });
	}

	fn copy(&mut self, copy: &TextureCopy<'_, Gl>) {
		let texture = |t: &GlTexture| Arc::clone(&t.0);
		self.ops.push(Op::Copy(Box::new(Texels {
			src:       texture(copy.src),
			src_at:    copy.src_at,
			dst:       texture(copy.dst),
			dst_at:    copy.dst_at,
			size:      copy.size,
			layers:    copy.layers,
			dst_layer: copy.dst_layer,
		})));
	}
}
