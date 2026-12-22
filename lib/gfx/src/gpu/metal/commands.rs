//! Metal command encoding, immediate or deferred to the window courier.

use std::{fmt, ops::Range, ptr::NonNull, sync::Arc};

use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_metal::{
	MTLBlitCommandEncoder, MTLBuffer, MTLClearColor, MTLCommandBuffer, MTLCommandEncoder,
	MTLCounterDontSample, MTLCullMode, MTLIndexType, MTLLoadAction, MTLOrigin,
	MTLRenderCommandEncoder, MTLRenderPassColorAttachmentDescriptor,
	MTLRenderPassDepthAttachmentDescriptor, MTLRenderPassDescriptor,
	MTLRenderPassSampleBufferAttachmentDescriptor, MTLSamplerState, MTLScissorRect, MTLSize,
	MTLStoreAction, MTLViewport, MTLWinding,
};
use parking_lot::Mutex;
use smallvec::SmallVec;
use aiden_color::PremulRgba;
use aiden_math::Rect;

use super::{
	Metal, Obj,
	device::Shared,
	done::Done,
	pipeline::{FRAGMENT, MAX_BUFFERS, Pipeline, Placed, SizedArrays, Table, VERTEX, vertex_slot},
	resources::{Bindings, Bound, Buffer, Texture},
	stopwatch::Stamped,
	stream::Slab,
};
use crate::gpu::{
	backend::{self, Commands as _},
	types::{Load, MAX_DYNAMIC, MAX_GROUPS, PassDesc, Stamp, Store, TextureCopy},
};

/// Textures of a stage's argument table the encoder state tracks.
const TEXTURES: usize = 31;
/// Samplers of a stage's argument table.
const SAMPLERS: usize = 16;

/// Records passes and copies into one Metal command buffer.
pub struct Commands {
	shared:   Arc<Shared>,
	buffer:   Option<Obj<ProtocolObject<dyn MTLCommandBuffer>>>,
	render:   Option<Obj<ProtocolObject<dyn MTLRenderCommandEncoder>>>,
	blit:     Option<Obj<ProtocolObject<dyn MTLBlitCommandEncoder>>>,
	/// Exclusively checked out for the render passes in this recorder.
	pass:     Option<PassSetup>,
	/// What the buffer's completion settles.
	done:     Done,
	/// Window passes saved for the courier to encode.
	deferred: Option<Recorded>,
	/// The draw state of the pass being encoded.
	state:    Box<State>,
	/// The stamps of the pass being encoded while it has drawn nothing,
	/// which Apple GPUs would not sample: ending it writes them with a blit
	/// pass ([`Stamped::blank`]).
	blank:    Option<Stamped>,
}

impl fmt::Debug for Commands {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("Commands")
			.field("buffer", &self.buffer)
			.field("in_pass", &self.render.is_some())
			.field("deferred", &self.deferred.is_some())
			.finish_non_exhaustive()
	}
}

/// One idle descriptor per queue, with no attachment resources held.
#[derive(Default)]
pub(super) struct PassPool(Mutex<Option<PassSetup>>);

impl PassPool {
	/// Checks out a descriptor without holding the pool lock during encoding.
	fn take(&self) -> PassSetup {
		let setup = self.0.lock().take();
		setup.unwrap_or_else(PassSetup::new)
	}

	/// Returns a descriptor for another recorder, without its textures.
	fn give(&self, mut setup: PassSetup) {
		setup.textures(None, None, None);
		let mut idle = self.0.lock();
		if idle.is_none() {
			*idle = Some(setup);
		}
	}
}

/// The reusable configuration of a native render pass. Metal snapshots it
/// when it opens an encoder; only this recorder edits it between passes.
struct PassSetup {
	raw:      Obj<MTLRenderPassDescriptor>,
	color:    Obj<MTLRenderPassColorAttachmentDescriptor>,
	depth:    Option<Obj<MTLRenderPassDepthAttachmentDescriptor>>,
	samples:  Option<Obj<MTLRenderPassSampleBufferAttachmentDescriptor>>,
	/// Addresses of the color, resolve and depth textures held by `raw`.
	textures: [usize; 3],
	load:     Option<MTLLoadAction>,
	store:    Option<MTLStoreAction>,
	/// The last clear color, compared bitwise before converting to Metal's f64.
	clear:    Option<[u32; 4]>,
}

impl PassSetup {
	/// The descriptor and its always-present color attachment.
	fn new() -> Self {
		let raw = Obj(MTLRenderPassDescriptor::new());
		// SAFETY: attachment 0 exists on every device.
		let color = Obj(unsafe { raw.colorAttachments().objectAtIndexedSubscript(0) });
		Self {
			raw,
			color,
			depth: None,
			samples: None,
			textures: [0; 3],
			load: None,
			store: None,
			clear: None,
		}
	}

	/// Changes only the attachments whose textures differ. The descriptor
	/// retains them, so their addresses cannot be reused while cached here.
	fn textures(
		&mut self,
		color: Option<&Texture>,
		resolve: Option<&Texture>,
		depth: Option<&Texture>,
	) {
		let next = [color, resolve, depth].map(|texture| texture.map_or(0, Texture::addr));
		if self.textures[0] != next[0] {
			self.color.setTexture(color.map(Texture::raw));
		}
		if self.textures[1] != next[1] {
			self.color.setResolveTexture(resolve.map(Texture::raw));
		}
		if self.textures[2] != next[2] {
			let attachment = self.depth.get_or_insert_with(|| {
				let depth = Obj(self.raw.depthAttachment());
				depth.setLoadAction(MTLLoadAction::Clear);
				depth.setClearDepth(1.0);
				depth.setStoreAction(MTLStoreAction::DontCare);
				depth
			});
			attachment.setTexture(depth.map(Texture::raw));
		}
		self.textures = next;
	}

	/// Opens an encoder with these attachments and actions.
	fn begin(
		&mut self,
		buffer: &ProtocolObject<dyn MTLCommandBuffer>,
		desc: &PassDesc<'_, Metal>,
	) -> Option<Retained<ProtocolObject<dyn MTLRenderCommandEncoder>>> {
		self.textures(Some(desc.color), desc.resolve, desc.depth);
		let load = match desc.load {
			Load::Clear(PremulRgba(rgba)) => {
				let bits = rgba.map(f32::to_bits);
				if self.clear != Some(bits) {
					let [red, green, blue, alpha] = rgba.map(f64::from);
					self
						.color
						.setClearColor(MTLClearColor { red, green, blue, alpha });
					self.clear = Some(bits);
				}
				MTLLoadAction::Clear
			},
			Load::Load => MTLLoadAction::Load,
		};
		if self.load != Some(load) {
			self.color.setLoadAction(load);
			self.load = Some(load);
		}
		let store = store_action(desc.store, desc.resolve.is_some());
		if self.store != Some(store) {
			self.color.setStoreAction(store);
			self.store = Some(store);
		}

		let samples = if let Some(stamp) = desc.stamp {
			let samples = self.samples.get_or_insert_with(|| {
				// SAFETY: attachment 0 exists wherever counters are sampled.
				let samples = Obj(unsafe {
					self
						.raw
						.sampleBufferAttachments()
						.objectAtIndexedSubscript(0)
				});
				// SAFETY: these two boundaries never sample.
				unsafe {
					samples.setEndOfVertexSampleIndex(MTLCounterDontSample);
					samples.setStartOfFragmentSampleIndex(MTLCounterDontSample);
				}
				samples
			});
			// SAFETY: the indices are inside the stopwatch's buffer (two per lap).
			unsafe {
				samples.setSampleBuffer(Some(stamp.watch.samples()));
				let index = 2 * stamp.lap as usize;
				samples.setStartOfVertexSampleIndex(if stamp.begin {
					index
				} else {
					MTLCounterDontSample
				});
				samples.setEndOfFragmentSampleIndex(if stamp.end {
					index + 1
				} else {
					MTLCounterDontSample
				});
			}
			Some(samples)
		} else {
			None
		};
		let render = buffer.renderCommandEncoderWithDescriptor(&self.raw);
		if let Some(samples) = samples {
			samples.setSampleBuffer(None);
			// SAFETY: neither stage should sample without a sample buffer.
			unsafe {
				samples.setStartOfVertexSampleIndex(MTLCounterDontSample);
				samples.setEndOfFragmentSampleIndex(MTLCounterDontSample);
			}
		}
		render
	}
}

/// Commands with owned resources, but no Metal encoders yet. Pass and copy
/// descriptors live off the main list so the frequent draw and bind ops
/// do not pay for their size.
#[derive(Default)]
struct Recorded {
	labels: String,
	ops:    Vec<Op>,
	passes: Vec<RecordedPass>,
	copies: Vec<RecordedCopy>,
	/// Stream buffers as of each bind; indices into `Commands::done.held`.
	slabs:  Vec<usize>,
}

enum Op {
	BeginPass(usize),
	EndPass,
	Viewport(Rect),
	Scissor([u32; 4]),
	Pipeline(Pipeline),
	Bind(u32, Bindings, [u32; MAX_DYNAMIC], usize),
	Vertices(u32, Buffer, u64),
	Indices(Buffer, u64),
	Draw(Range<u32>, Range<u32>),
	DrawIndexed(Range<u32>, i32, Range<u32>),
	Copy(usize),
}

struct RecordedPass {
	label:   Range<usize>,
	color:   Texture,
	resolve: Option<Texture>,
	depth:   Option<Texture>,
	load:    Load,
	store:   Store,
	area:    Option<[u32; 4]>,
	stamp:   Option<Stamped>,
}

struct RecordedCopy {
	src:       Texture,
	src_at:    [u32; 2],
	dst:       Texture,
	dst_at:    [u32; 2],
	size:      [u32; 2],
	layers:    u32,
	dst_layer: u32,
}

/// Most idle recordings a device keeps for the next window frames.
const IDLE_RECORDINGS: usize = 16;
/// Most bytes of capacity an idle recording keeps: an unusually large
/// frame's storage is let go.
const RECORDING_KEEP: usize = 512 << 10;

/// Window recordings' storage, emptied after encoding and handed to the next
/// window recorder so a frame's lists grow once, not every frame.
#[derive(Default)]
pub(super) struct RecordingPool(Mutex<Vec<Recorded>>);

impl RecordingPool {
	/// An empty recording, with the capacity of an earlier frame's when one
	/// is idle.
	fn take(&self) -> Recorded {
		self.0.lock().pop().unwrap_or_default()
	}

	/// Empties `recorded` (letting go of the resources its calls held) and
	/// keeps its storage unless it is unusually large or enough are idle.
	fn give(&self, mut recorded: Recorded) {
		let bytes = recorded.bytes();
		if bytes == 0 || bytes > RECORDING_KEEP {
			return;
		}
		recorded.clear();
		let mut idle = self.0.lock();
		if idle.len() < IDLE_RECORDINGS {
			idle.push(recorded);
		}
	}
}

impl Recorded {
	/// Bytes of capacity its lists hold.
	const fn bytes(&self) -> usize {
		self.labels.capacity()
			+ self.ops.capacity() * size_of::<Op>()
			+ self.passes.capacity() * size_of::<RecordedPass>()
			+ self.copies.capacity() * size_of::<RecordedCopy>()
			+ self.slabs.capacity() * size_of::<usize>()
	}

	/// Forgets every call, keeping the capacity.
	fn clear(&mut self) {
		self.labels.clear();
		self.ops.clear();
		self.passes.clear();
		self.copies.clear();
		self.slabs.clear();
	}

	/// Encodes the saved calls with the resources captured when recorded,
	/// leaving the ops list empty with its capacity.
	fn encode(&mut self, commands: &mut Commands) {
		let Self { labels, ops, passes, copies, slabs } = self;
		for op in ops.drain(..) {
			match op {
				Op::BeginPass(i) => {
					let pass = &passes[i];
					commands.begin_pass(&PassDesc {
						label:   &labels[pass.label.clone()],
						color:   &pass.color,
						resolve: pass.resolve.as_ref(),
						depth:   pass.depth.as_ref(),
						load:    pass.load,
						store:   pass.store,
						area:    pass.area,
						stamp:   pass.stamp.as_ref().map(|stamp| Stamp {
							watch: &stamp.watch,
							lap:   stamp.lap,
							begin: stamp.begin,
							end:   stamp.end,
						}),
					});
				},
				Op::EndPass => commands.end_pass(),
				Op::Viewport(viewport) => commands.viewport(viewport),
				Op::Scissor(scissor) => commands.scissor(scissor),
				Op::Pipeline(pipeline) => commands.pipeline(&pipeline),
				Op::Bind(group, bindings, offsets, at) => {
					commands.bind_now(group, &bindings, &offsets, Some(&slabs[at..]));
				},
				Op::Vertices(slot, buffer, offset) => commands.vertices(slot, &buffer, offset),
				Op::Indices(buffer, offset) => commands.indices(&buffer, offset),
				Op::Draw(vertices, instances) => commands.draw(vertices, instances),
				Op::DrawIndexed(indices, base, instances) => {
					commands.draw_indexed(indices, base, instances);
				},
				Op::Copy(i) => {
					let copy = &copies[i];
					commands.copy_now(&TextureCopy {
						src:       &copy.src,
						src_at:    copy.src_at,
						dst:       &copy.dst,
						dst_at:    copy.dst_at,
						size:      copy.size,
						layers:    copy.layers,
						dst_layer: copy.dst_layer,
					});
				},
			}
		}
	}
}

type SizeWords = SmallVec<[u32; 8]>;

/// Per-stage sizes bytes still present in the encoder's argument table.
struct Sizes {
	/// Whether a draw must check the sizes required by its pipeline.
	dirty:  bool,
	/// The bindings that supply the byte lengths for each group.
	groups: [Option<Bindings>; MAX_GROUPS],
	last:   [Option<(u8, SizeWords)>; 2],
}

impl Sizes {
	const EMPTY: Self =
		Self { dirty: false, groups: [const { None }; MAX_GROUPS], last: [None, None] };

	fn pipeline(
		&mut self,
		previous: Option<&[Option<SizedArrays>; 2]>,
		next: &[Option<SizedArrays>; 2],
	) {
		if !self.dirty {
			self.dirty = [VERTEX, FRAGMENT].into_iter().any(|stage| {
				next[stage].is_some() && previous.is_none_or(|old| old[stage] != next[stage])
			});
		}
	}

	fn bind(&mut self, group: u32, bindings: &Bindings, used_groups: u8) {
		let Some(set) = self.groups.get_mut(group as usize) else {
			return;
		};
		// The slices point into the shared Arc, so equality here is identity,
		// not a comparison of entries. Dynamic offsets do not change sizes.
		if set
			.as_ref()
			.is_some_and(|set| std::ptr::eq(set.entries(), bindings.entries()))
		{
			return;
		}
		// Keep even an unused group for a later pipeline with the same layout.
		*set = Some(bindings.clone());
		self.dirty |= used_groups & (1 << group) != 0;
	}

	fn overwrite(&mut self, stage: usize, slot: usize) {
		let last = &mut self.last[stage];
		if last
			.as_ref()
			.is_some_and(|(at, _)| usize::from(*at) == slot)
		{
			*last = None;
			self.dirty = true;
		}
	}

	fn upload(&mut self, stage: usize, slot: u8, values: SizeWords) -> Option<&[u32]> {
		let last = &mut self.last[stage];
		if last
			.as_ref()
			.is_some_and(|(at, words)| *at == slot && *words == values)
		{
			return None;
		}
		Some(last.insert((slot, values)).1.as_slice())
	}
}

/// What a pass has set, so a bind sets only what changed.
struct State {
	pipeline:  Option<Pipeline>,
	cull:      MTLCullMode,
	arguments: Arguments,
	/// The index buffer and the offset of index 0.
	index:     Option<(Buffer, u64)>,
}

impl State {
	const EMPTY: Self = Self {
		pipeline:  None,
		cull:      MTLCullMode::None,
		arguments: Arguments::EMPTY,
		index:     None,
	};
}

/// The cached arguments of the two shader stages.
struct Arguments {
	sizes:    Sizes,
	/// Per stage and buffer slot: the buffer's address and the offset set.
	buffers:  [[(usize, usize); MAX_BUFFERS as usize]; 2],
	/// Per stage and texture slot: the texture's address.
	textures: [[usize; TEXTURES]; 2],
	/// Per stage and sampler slot: the sampler's address.
	samplers: [[usize; SAMPLERS]; 2],
}

impl Arguments {
	const EMPTY: Self = Self {
		sizes:    Sizes::EMPTY,
		buffers:  [[(0, 0); MAX_BUFFERS as usize]; 2],
		textures: [[0; TEXTURES]; 2],
		samplers: [[0; SAMPLERS]; 2],
	};

	/// Sets `buffer` at `offset` in slot `slot` of `stage`'s table, unless
	/// it is there: only the offset when the buffer is.
	fn buffer(
		&mut self,
		render: &ProtocolObject<dyn MTLRenderCommandEncoder>,
		stage: usize,
		slot: usize,
		buffer: &ProtocolObject<dyn MTLBuffer>,
		offset: usize,
	) {
		let addr = std::ptr::from_ref(buffer).cast::<()>() as usize;
		let set = &mut self.buffers[stage][slot];
		if *set == (addr, offset) {
			return;
		}
		// SAFETY: the slot is inside the table, and the front keeps offsets
		// inside their buffers. The encoder retains the buffer, so an
		// address in the table is not reused by another buffer this pass.
		unsafe {
			match (stage, set.0 == addr) {
				(VERTEX, true) => render.setVertexBufferOffset_atIndex(offset, slot),
				(VERTEX, false) => render.setVertexBuffer_offset_atIndex(Some(buffer), offset, slot),
				(_, true) => render.setFragmentBufferOffset_atIndex(offset, slot),
				(_, false) => render.setFragmentBuffer_offset_atIndex(Some(buffer), offset, slot),
			}
		}
		*set = (addr, offset);
		self.sizes.overwrite(stage, slot);
	}

	/// Sets `texture` in slot `slot` of `stage`'s table, unless it is there.
	fn texture(
		&mut self,
		render: &ProtocolObject<dyn MTLRenderCommandEncoder>,
		stage: usize,
		slot: usize,
		texture: &Texture,
	) {
		let set = &mut self.textures[stage][slot];
		if *set == texture.addr() {
			return;
		}
		*set = texture.addr();
		// SAFETY: the slot is inside the table; the encoder retains the
		// texture.
		unsafe {
			if stage == VERTEX {
				render.setVertexTexture_atIndex(Some(texture.raw()), slot);
			} else {
				render.setFragmentTexture_atIndex(Some(texture.raw()), slot);
			}
		}
	}

	/// Sets `sampler` in slot `slot` of `stage`'s table, unless it is there.
	fn sampler(
		&mut self,
		render: &ProtocolObject<dyn MTLRenderCommandEncoder>,
		stage: usize,
		slot: usize,
		sampler: &ProtocolObject<dyn MTLSamplerState>,
	) {
		let addr = std::ptr::from_ref(sampler).cast::<()>() as usize;
		let set = &mut self.samplers[stage][slot];
		if *set == addr {
			return;
		}
		*set = addr;
		// SAFETY: the slot is inside the table; the encoder retains the
		// sampler.
		unsafe {
			if stage == VERTEX {
				render.setVertexSamplerState_atIndex(Some(sampler), slot);
			} else {
				render.setFragmentSamplerState_atIndex(Some(sampler), slot);
			}
		}
	}

	/// Sets each stage's sizes buffer: the bytes bound for each
	/// runtime-sized array its function reads.
	fn sizes(&mut self, render: &ProtocolObject<dyn MTLRenderCommandEncoder>, pipeline: &Pipeline) {
		if !std::mem::take(&mut self.sizes.dirty) {
			return;
		}
		for (stage, arrays) in pipeline.piped().sized.iter().enumerate() {
			let Some(SizedArrays { slot, entries }) = arrays else {
				continue;
			};
			let values = entries
				.iter()
				.map(|&(group, entry)| {
					self.sizes.groups[usize::from(group)]
						.as_ref()
						.and_then(|bindings| bindings.entries().get(usize::from(entry)))
						.map_or(0, |bound| bound.size().min(u64::from(u32::MAX)) as u32)
				})
				.collect();
			let Some(sizes) = self.sizes.upload(stage, *slot, values) else {
				continue;
			};
			let bytes = NonNull::from(sizes).cast();
			let len = size_of_val(sizes);
			let slot = usize::from(*slot);
			// SAFETY: `len` bytes at `bytes`, which Metal copies, into a slot
			// inside the table (well under the 4 KiB `setBytes` takes).
			unsafe {
				if stage == VERTEX {
					render.setVertexBytes_length_atIndex(bytes, len, slot);
				} else {
					render.setFragmentBytes_length_atIndex(bytes, len, slot);
				}
			}
			// This slot holds bytes rather than the buffer previously bound.
			self.buffers[stage][slot] = (0, 0);
		}
	}
}

impl Commands {
	/// An empty recorder.
	pub(super) fn new(shared: Arc<Shared>) -> Self {
		Self {
			shared,
			buffer: None,
			render: None,
			blit: None,
			pass: None,
			done: Done::default(),
			deferred: None,
			state: Box::new(State::EMPTY),
			blank: None,
		}
	}

	/// Saves calls without opening an encoder on the caller's thread.
	pub(super) fn recorded(shared: Arc<Shared>) -> Self {
		let recorded = shared.recordings.take();
		let mut commands = Self::new(shared);
		commands.deferred = Some(recorded);
		commands
	}

	/// Encodes a window recording on the submitting thread and hands its
	/// storage back to the device's pool.
	fn encode_recording(&mut self) {
		let Some(mut recorded) = self.deferred.take() else {
			return;
		};
		if !recorded.ops.is_empty() {
			let _span = tracing::trace_span!("metal_encode_recording").entered();
			recorded.encode(self);
		}
		self.shared.recordings.give(recorded);
	}

	/// Its command buffer, made now if it has none; `None` (raised) when
	/// Metal makes none.
	fn buffer<'a>(
		shared: &Shared,
		slot: &'a mut Option<Obj<ProtocolObject<dyn MTLCommandBuffer>>>,
	) -> Option<&'a ProtocolObject<dyn MTLCommandBuffer>> {
		if slot.is_none() {
			match shared.command_buffer() {
				Ok(buffer) => *slot = Some(buffer),
				Err(error) => shared.faults.raise(error),
			}
		}
		slot.as_deref()
	}

	/// Ends the blit encoder, if one is open.
	fn end_blit(&mut self) {
		if let Some(blit) = self.blit.take() {
			blit.endEncoding();
		}
	}

	/// Whether this recorder already has native or deferred work.
	pub(super) fn has_work(&self) -> bool {
		self.buffer.is_some() || self.deferred.as_ref().is_some_and(|r| !r.ops.is_empty())
	}

	/// Whether this recorder can start encoding after a pending upload blit.
	pub(super) fn can_prepend_uploads(&self, shared: &Arc<Shared>) -> bool {
		self.deferred.is_some() && Arc::ptr_eq(&self.shared, shared)
	}

	/// Continues in the upload buffer once its blit encoder has ended.
	pub(super) fn prepend_uploads(
		&mut self,
		buffer: Obj<ProtocolObject<dyn MTLCommandBuffer>>,
		staged: Vec<Arc<Slab>>,
	) {
		debug_assert!(self.deferred.is_some() && self.buffer.is_none());
		self.buffer = Some(buffer);
		self.done.staged = staged;
	}

	/// Appends a deferred recorder's calls into this recorder's command
	/// buffer so one frame's uploads, worker passes, root passes and present
	/// submit in a single Metal command buffer. Call only when
	/// `next.can_prepend_uploads(&self.shared)` holds.
	pub(super) fn append_deferred(&mut self, mut next: Self) {
		debug_assert!(next.can_prepend_uploads(&self.shared));
		self.encode_recording();
		self.end_pass_encoder();
		self.end_blit();
		let Some(mut recorded) = next.deferred.take() else {
			return;
		};
		let next_held = std::mem::take(&mut next.done.held);
		let remap: SmallVec<[usize; 8]> = next_held
			.into_iter()
			.map(|slab| self.done.hold(&slab))
			.collect();
		for slab in &mut recorded.slabs {
			*slab = remap[*slab];
		}
		self
			.done
			.staged
			.extend(std::mem::take(&mut next.done.staged));
		self
			.done
			.stamps
			.extend(std::mem::take(&mut next.done.stamps));
		if !recorded.ops.is_empty() {
			let _span = tracing::trace_span!("metal_encode_recording").entered();
			recorded.encode(self);
		}
		self.shared.recordings.give(recorded);
	}

	/// Its command buffer with all encoders closed, or none for no work.
	pub(super) fn finish(mut self) -> Option<(Obj<ProtocolObject<dyn MTLCommandBuffer>>, Done)> {
		self.encode_recording();
		self.end_pass_encoder();
		self.end_blit();
		let buffer = self.buffer.take()?;
		Some((buffer, std::mem::take(&mut self.done)))
	}

	/// Ends the render encoder, if one is open, and forgets its state; the
	/// stamps of a pass that drew nothing are written after it.
	fn end_pass_encoder(&mut self) {
		let Some(render) = self.render.take() else {
			return;
		};
		render.endEncoding();
		*self.state = State::EMPTY;
		if let Some(stamp) = self.blank.take()
			&& let Some(buffer) = &self.buffer
		{
			stamp.blank(buffer);
		}
	}
}

impl Drop for Commands {
	fn drop(&mut self) {
		// Metal requires encoders ended before their command buffer goes;
		// one never submitted needs no stamps.
		self.blank = None;
		self.end_pass_encoder();
		self.end_blit();
		if let Some(setup) = self.pass.take() {
			self.shared.pass_setups.give(setup);
		}
		// A window recording never submitted: its storage still serves.
		if let Some(recorded) = self.deferred.take() {
			self.shared.recordings.give(recorded);
		}
		// Unsubmitted (`finish` takes a submitted one).
		if self.buffer.is_some() {
			self.shared.release_command_buffer();
		}
	}
}

/// The store action of a color attachment kept or discarded, resolved or
/// not.
const fn store_action(store: Store, resolve: bool) -> MTLStoreAction {
	match (store, resolve) {
		(Store::Store, false) => MTLStoreAction::Store,
		(Store::Store, true) => MTLStoreAction::StoreAndMultisampleResolve,
		(Store::Discard, false) => MTLStoreAction::DontCare,
		(Store::Discard, true) => MTLStoreAction::MultisampleResolve,
	}
}

impl backend::Commands<Metal> for Commands {
	fn begin_pass(&mut self, desc: &PassDesc<'_, Metal>) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::BeginPass(recorded.passes.len()));
			let start = recorded.labels.len();
			recorded.labels.push_str(desc.label);
			recorded.passes.push(RecordedPass {
				label:   start..recorded.labels.len(),
				color:   desc.color.clone(),
				resolve: desc.resolve.cloned(),
				depth:   desc.depth.cloned(),
				load:    desc.load,
				store:   desc.store,
				area:    desc.area,
				stamp:   desc.stamp.map(|stamp| Stamped {
					watch: stamp.watch.clone(),
					lap:   stamp.lap,
					begin: stamp.begin,
					end:   stamp.end,
				}),
			});
			return;
		}
		self.end_blit();
		if let Some(stamp) = desc.stamp {
			self.done.stamps.push(Stamped {
				watch: stamp.watch.clone(),
				lap:   stamp.lap,
				begin: stamp.begin,
				end:   stamp.end,
			});
		}
		let Some(buffer) = Self::buffer(&self.shared, &mut self.buffer) else {
			return;
		};
		let setup = self
			.pass
			.get_or_insert_with(|| self.shared.pass_setups.take());
		let Some(render) = setup.begin(buffer, desc) else {
			setup.textures(None, None, None);
			self
				.shared
				.faults
				.raise(crate::gpu::types::Error::Gpu(aiden_i18n::tr!(
					"error.pass_metal_made_no_render_encoder",
					detail = desc.label.to_string()
				)));
			return;
		};
		if let Some(label) = super::label(desc.label) {
			render.setLabel(Some(&label));
		}
		if let Some([x, y, width, height]) = desc.area {
			render.setScissorRect(MTLScissorRect {
				x:      x as usize,
				y:      y as usize,
				width:  width as usize,
				height: height as usize,
			});
		}
		// `self.state` is already `State::EMPTY` (initialized empty and reset in
		// `end_pass_encoder`).
		self.render = Some(Obj(render));
		self.blank = desc.stamp.map(|stamp| Stamped {
			watch: stamp.watch.clone(),
			lap:   stamp.lap,
			begin: stamp.begin,
			end:   stamp.end,
		});
	}

	fn end_pass(&mut self) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::EndPass);
		} else {
			self.end_pass_encoder();
		}
	}

	fn viewport(&mut self, viewport: Rect) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Viewport(viewport));
			return;
		}
		let (x, y, width, height) = (viewport.x, viewport.y, viewport.w, viewport.h);
		if let Some(render) = &self.render {
			render.setViewport(MTLViewport {
				originX: f64::from(x),
				originY: f64::from(y),
				width:   f64::from(width),
				height:  f64::from(height),
				znear:   0.0,
				zfar:    1.0,
			});
		}
	}

	fn scissor(&mut self, scissor: [u32; 4]) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Scissor(scissor));
			return;
		}
		let [x, y, width, height] = scissor;
		if let Some(render) = &self.render {
			render.setScissorRect(MTLScissorRect {
				x:      x as usize,
				y:      y as usize,
				width:  width as usize,
				height: height as usize,
			});
		}
	}

	fn pipeline(&mut self, pipeline: &Pipeline) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Pipeline(pipeline.clone()));
			return;
		}
		let Some(render) = &self.render else {
			return;
		};
		if self
			.state
			.pipeline
			.as_ref()
			.is_some_and(|set| set.same(pipeline))
		{
			return;
		}
		let piped = pipeline.piped();
		let previous = self.state.pipeline.as_ref().map(Pipeline::piped);
		if previous.is_none() {
			render.setFrontFacingWinding(MTLWinding::CounterClockwise);
		}
		render.setRenderPipelineState(&piped.state);
		if self.state.cull != piped.cull {
			render.setCullMode(piped.cull);
			self.state.cull = piped.cull;
		}
		// The front admits only pipelines matching this pass's depth attachment.
		if let Some(depth) = piped.depth.as_deref()
			&& !previous
				.and_then(|old| old.depth.as_deref())
				.is_some_and(|old| std::ptr::eq(old, depth))
		{
			render.setDepthStencilState(Some(depth));
		}
		self
			.state
			.arguments
			.sizes
			.pipeline(previous.map(|old| &old.sized), &piped.sized);
		self.state.pipeline = Some(pipeline.clone());
	}

	fn bind(&mut self, group: u32, bindings: &Bindings, offsets: &[u32]) {
		if let Some(recorded) = &mut self.deferred {
			let start = recorded.slabs.len();
			// A stream can advance before submission. Hold its current slab
			// now, exactly as the eager bind does, through completion.
			for entry in bindings.entries() {
				if let Bound::Stream { stream, .. } = entry {
					recorded.slabs.push(stream.hold(&mut self.done));
				}
			}
			let mut fixed = [0; MAX_DYNAMIC];
			for (slot, &offset) in fixed.iter_mut().zip(offsets) {
				*slot = offset;
			}
			recorded
				.ops
				.push(Op::Bind(group, bindings.clone(), fixed, start));
		} else {
			self.bind_now(group, bindings, offsets, None);
		}
	}

	fn vertices(&mut self, slot: u32, buffer: &Buffer, offset: u64) {
		if let Some(recorded) = &mut self.deferred {
			recorded
				.ops
				.push(Op::Vertices(slot, buffer.clone(), offset));
			return;
		}
		if let Some(render) = self.render.as_deref() {
			self.state.arguments.buffer(
				render,
				VERTEX,
				vertex_slot(slot),
				buffer.raw(),
				offset as usize,
			);
		}
	}

	fn indices(&mut self, buffer: &Buffer, offset: u64) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Indices(buffer.clone(), offset));
			return;
		}
		if self.render.is_some() {
			self.state.index = Some((buffer.clone(), offset));
		}
	}

	fn draw(&mut self, vertices: Range<u32>, instances: Range<u32>) {
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Draw(vertices, instances));
			return;
		}
		let Some(render) = &self.render else {
			return;
		};
		let Some(pipeline) = &self.state.pipeline else {
			return;
		};
		let primitive = pipeline.piped().primitive;
		self.state.arguments.sizes(render, pipeline);
		self.blank = None;
		let (start, count) = (vertices.start as usize, vertices.len());
		let (base, instance_count) = (instances.start as usize, instances.len());
		// SAFETY: the front draws only with complete state: a pipeline, every
		// group and vertex buffer it reads, within their buffers.
		unsafe {
			if base == 0 {
				render.drawPrimitives_vertexStart_vertexCount_instanceCount(
					primitive,
					start,
					count,
					instance_count,
				);
			} else {
				render.drawPrimitives_vertexStart_vertexCount_instanceCount_baseInstance(
					primitive,
					start,
					count,
					instance_count,
					base,
				);
			}
		}
	}

	fn draw_indexed(&mut self, indices: Range<u32>, base_vertex: i32, instances: Range<u32>) {
		if let Some(recorded) = &mut self.deferred {
			recorded
				.ops
				.push(Op::DrawIndexed(indices, base_vertex, instances));
			return;
		}
		let (Some(render), Some(pipeline), Some((buffer, offset))) =
			(&self.render, &self.state.pipeline, &self.state.index)
		else {
			return;
		};
		let primitive = pipeline.piped().primitive;
		self.state.arguments.sizes(render, pipeline);
		self.blank = None;
		let first = *offset as usize + indices.start as usize * size_of::<u32>();
		// SAFETY: as for `draw`; the indices lie inside the index buffer.
		unsafe {
			render
				.drawIndexedPrimitives_indexCount_indexType_indexBuffer_indexBufferOffset_instanceCount_baseVertex_baseInstance(
					primitive,
					indices.len(),
					MTLIndexType::UInt32,
					buffer.raw(),
					first,
					instances.len(),
					base_vertex as isize,
					instances.start as usize,
				);
		}
	}

	fn copy(&mut self, copy: &TextureCopy<'_, Metal>) {
		let layers = copy.dst_layer..copy.dst_layer + copy.layers;
		if !copy.src.holds(copy.src_at, copy.size, 0..copy.layers, 0)
			|| !copy.dst.holds(copy.dst_at, copy.size, layers, 0)
			|| copy.src.format() != copy.dst.format()
		{
			self.shared.faults.raise(crate::gpu::types::Error::Gpu(
				"a texture copy past a texture or between formats".to_owned(),
			));
			return;
		}
		if let Some(recorded) = &mut self.deferred {
			recorded.ops.push(Op::Copy(recorded.copies.len()));
			recorded.copies.push(RecordedCopy {
				src:       copy.src.clone(),
				src_at:    copy.src_at,
				dst:       copy.dst.clone(),
				dst_at:    copy.dst_at,
				size:      copy.size,
				layers:    copy.layers,
				dst_layer: copy.dst_layer,
			});
		} else {
			self.copy_now(copy);
		}
	}
}

impl Commands {
	/// Binds live stream slabs for eager encoding or the snapshots from
	/// each bind when replaying.
	fn bind_now(
		&mut self,
		group: u32,
		bindings: &Bindings,
		offsets: &[u32],
		slabs: Option<&[usize]>,
	) {
		let mut slabs = slabs.map(<[usize]>::iter);
		let Self { render, state, done, .. } = self;
		let Some(render) = render.as_deref() else {
			return;
		};
		let Some(pipeline) = &state.pipeline else {
			return;
		};
		let piped = pipeline.piped();
		let arguments = &mut state.arguments;
		let Some(entries) = piped.slots.groups.get(group as usize) else {
			return;
		};
		let mut dynamic = offsets.iter();
		for (placed, bound) in entries.iter().zip(bindings.entries()) {
			let &Placed { table, dynamic: is_dynamic, at, .. } = placed;
			let extra = if is_dynamic {
				dynamic.next().map_or(0, |&offset| u64::from(offset))
			} else {
				0
			};
			let snapshot = if matches!(bound, Bound::Stream { .. }) {
				slabs.as_mut().map(|slabs| *slabs.next().unwrap())
			} else {
				None
			};
			match (table, bound) {
				(Table::Buffer, Bound::Buffer { buffer, offset, .. }) => {
					for (stage, slot) in at.iter().enumerate() {
						if let Some(slot) = slot {
							let offset = (offset + extra) as usize;
							arguments.buffer(render, stage, usize::from(*slot), buffer.raw(), offset);
						}
					}
				},
				(Table::Buffer, Bound::Stream { stream, offset, .. }) => {
					let index = snapshot.unwrap_or_else(|| stream.hold(done));
					let slab = &done.held[index];
					for (stage, slot) in at.iter().enumerate() {
						if let Some(slot) = slot {
							let offset = (offset + extra) as usize;
							arguments.buffer(render, stage, usize::from(*slot), slab, offset);
						}
					}
				},
				(Table::Texture, Bound::Texture(texture)) => {
					for (stage, slot) in at.iter().enumerate() {
						if let Some(slot) = slot {
							arguments.texture(render, stage, usize::from(*slot), texture);
						}
					}
				},
				(Table::Sampler, Bound::Sampler(sampler)) => {
					for (stage, slot) in at.iter().enumerate() {
						if let Some(slot) = slot {
							arguments.sampler(render, stage, usize::from(*slot), sampler.raw());
						}
					}
				},
				_ => {},
			}
		}
		arguments.sizes.bind(group, bindings, piped.sized_groups);
	}

	/// Encodes a validated texture copy.
	fn copy_now(&mut self, copy: &TextureCopy<'_, Metal>) {
		if self.blit.is_none() {
			let Some(buffer) = Self::buffer(&self.shared, &mut self.buffer) else {
				return;
			};
			let Some(blit) = buffer.blitCommandEncoder() else {
				self.shared.faults.raise(crate::gpu::types::Error::Gpu(
					aiden_i18n::tr!("error.metal_made_no_blit_encoder").into_owned(),
				));
				return;
			};
			self.blit = Some(Obj(blit));
		}
		let Some(blit) = &self.blit else {
			return;
		};
		let [width, height] = copy.size;
		let size = MTLSize { width: width as usize, height: height as usize, depth: 1 };
		let origin = |[x, y]: [u32; 2]| MTLOrigin { x: x as usize, y: y as usize, z: 0 };
		for layer in 0..copy.layers as usize {
			// SAFETY: both regions and the layers lie inside their textures, of
			// one format (checked above).
			unsafe {
				blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
					copy.src.raw(),
					layer,
					0,
					origin(copy.src_at),
					size,
					copy.dst.raw(),
					copy.dst_layer as usize + layer,
					0,
					origin(copy.dst_at),
				);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use std::sync::Arc;

	use objc2::rc::autoreleasepool;
	use objc2_metal::{MTLCreateSystemDefaultDevice, MTLStoreAction};
	use smallvec::smallvec;

	use super::{
		Bindings, FRAGMENT, RECORDING_KEEP, Recorded, RecordingPool, SizedArrays, Sizes, VERTEX,
		store_action,
	};
	use crate::gpu::{
		backend::{Commands as _, Device as _},
		faults::Faults,
		metal::Device,
		types::{Format, Load, PassDesc, Store, TextureDesc, Uses},
	};

	/// When multiple deferred recorders hold distinct stream slabs, fusing
	/// them into one command buffer must remap each recorder's slab indices
	/// rather than reading from the earlier recorder's slab.
	#[test]
	fn fused_deferred_recordings_preserve_each_recorders_stream_slabs() {
		autoreleasepool(|_| {
			use crate::gpu::{
				backend::Stream as _,
				types::{
					Bind, BufferUses, Cull, Entry, EntryKind, LayoutDesc, PipelineDesc, Source, Stages,
					Topology,
				},
			};
			let raw = MTLCreateSystemDefaultDevice().expect("a Metal device");
			let device = Device::open(&raw, Arc::new(Faults::default())).unwrap();
			let target = device
				.texture(&TextureDesc::new(
					"target",
					Format::Rgba8,
					[2, 1],
					Uses::TARGET | Uses::COPY_SRC,
				))
				.unwrap();
			let wgsl = "
				@group(0) @binding(0) var<uniform> color: vec4<f32>;
				@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
					var p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
					return vec4(p[i], 0.0, 1.0);
				}
				@fragment fn fs() -> @location(0) vec4<f32> { return color; }
			";
			let shader = device.shader("solid", wgsl).unwrap();
			let layout = device
				.layout(&LayoutDesc {
					label:  "solid",
					groups: &[&[Entry {
						binding: 0,
						stages:  Stages::Fragment,
						kind:    EntryKind::Uniform { size: 16, dynamic: false },
					}]],
				})
				.unwrap();
			let pipeline = device
				.pipeline(&PipelineDesc {
					label:             "solid",
					layout:            &layout,
					shader:            &shader,
					vertex:            "vs",
					fragment:          "fs",
					constants:         &[],
					buffers:           &[],
					topology:          Topology::Triangles,
					cull:              Cull::None,
					format:            Format::Rgba8,
					blend:             None,
					depth:             None,
					samples:           1,
					alpha_to_coverage: false,
				})
				.unwrap();
			let mut stream_a = device.stream("a", 16, BufferUses::UNIFORM).unwrap();
			stream_a
				.write(16, |dst| dst.copy_from_slice(bytemuck::cast_slice(&[1.0_f32, 0.0, 0.0, 1.0])))
				.unwrap();
			let bind_a = device
				.bindings(&layout, 0, &[Bind::Buffer {
					source: Source::Stream(&stream_a),
					offset: 0,
					size:   16,
				}])
				.unwrap();
			let mut stream_b = device.stream("b", 16, BufferUses::UNIFORM).unwrap();
			stream_b
				.write(16, |dst| dst.copy_from_slice(bytemuck::cast_slice(&[0.0_f32, 1.0, 0.0, 1.0])))
				.unwrap();
			let bind_b = device
				.bindings(&layout, 0, &[Bind::Buffer {
					source: Source::Stream(&stream_b),
					offset: 0,
					size:   16,
				}])
				.unwrap();
			let mut a = device.recorded_commands();
			a.begin_pass(&PassDesc::new("a", &target, Load::Load));
			a.viewport(crate::Rect::new(0.0, 0.0, 2.0, 1.0));
			a.scissor([0, 0, 1, 1]);
			a.pipeline(&pipeline);
			a.bind(0, &bind_a, &[]);
			a.draw(0..3, 0..1);
			a.end_pass();
			let mut b = device.recorded_commands();
			b.begin_pass(&PassDesc::new("b", &target, Load::Load));
			b.viewport(crate::Rect::new(0.0, 0.0, 2.0, 1.0));
			b.scissor([1, 0, 1, 1]);
			b.pipeline(&pipeline);
			b.bind(0, &bind_b, &[]);
			b.draw(0..3, 0..1);
			b.end_pass();
			let before = crate::gpu::metal::committed_command_buffers();
			device.submit([a, b], None).unwrap();
			assert_eq!(crate::gpu::metal::committed_command_buffers() - before, 1);
			let texels = device.read_texture(&target, [0, 0, 2, 1]).unwrap();
			assert_eq!(texels, [255, 0, 0, 255, 0, 255, 0, 255]);
		});
	}

	#[test]
	fn a_submitted_window_recording_hands_its_storage_to_the_next() {
		autoreleasepool(|_| {
			let raw = MTLCreateSystemDefaultDevice().expect("a Metal device");
			let device = Device::open(&raw, Arc::new(Faults::default())).unwrap();
			let target = device
				.texture(&TextureDesc::new("target", Format::Rgba8, [4, 4], Uses::TARGET))
				.unwrap();
			let mut commands = device.recorded_commands();
			for _ in 0..64 {
				commands.begin_pass(&PassDesc::new("pass", &target, Load::Load));
				commands.viewport(crate::Rect::new(0.0, 0.0, 4.0, 4.0));
				commands.end_pass();
			}
			device.submit([commands], None).unwrap();
			let next = device.recorded_commands();
			let recorded = next.deferred.as_ref().expect("a window recorder");
			assert!(recorded.ops.is_empty() && recorded.ops.capacity() >= 64 * 3);
			assert!(recorded.passes.is_empty() && recorded.passes.capacity() >= 64);
			assert!(recorded.labels.is_empty() && recorded.labels.capacity() >= 64 * 4);
			drop(next);
			device.wait();
		});
	}

	#[test]
	fn the_pool_lets_go_of_empty_and_oversized_recordings() {
		let pool = RecordingPool::default();
		pool.give(Recorded::default());
		assert!(pool.0.lock().is_empty(), "nothing to keep");
		let mut huge = Recorded::default();
		huge.labels.reserve(RECORDING_KEEP + 1);
		pool.give(huge);
		assert!(pool.0.lock().is_empty(), "an unusually large frame's storage goes");
		let mut usual = Recorded::default();
		usual.labels.push_str("pass");
		usual.slabs.push(3);
		pool.give(usual);
		let kept = pool.take();
		assert!(kept.labels.is_empty() && kept.slabs.is_empty() && kept.labels.capacity() >= 4);
	}

	fn sized(slot: u8, entries: &[(u8, u8)]) -> [Option<SizedArrays>; 2] {
		[Some(SizedArrays { slot, entries: entries.into() }), None]
	}

	#[test]
	fn a_buffer_invalidates_sizes_only_in_its_stage_and_slot() {
		let mut sizes = Sizes::EMPTY;
		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_some());
		assert!(sizes.upload(FRAGMENT, 3, smallvec![64]).is_some());

		sizes.overwrite(VERTEX, 4);
		assert!(!sizes.dirty);
		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_none());

		sizes.overwrite(VERTEX, 3);
		assert!(sizes.dirty);
		assert!(sizes.upload(FRAGMENT, 3, smallvec![64]).is_none());
		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_some());
	}

	#[test]
	fn a_pipeline_switch_rechecks_a_different_array_list_or_slot() {
		let mut sizes = Sizes::EMPTY;
		let first = sized(3, &[(0, 0)]);
		let expanded = sized(3, &[(0, 0), (0, 1)]);
		let moved = sized(4, &[(0, 0), (0, 1)]);

		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_some());
		sizes.pipeline(Some(&first), &expanded);
		assert!(std::mem::take(&mut sizes.dirty));
		assert!(sizes.upload(VERTEX, 3, smallvec![64, 128]).is_some());

		sizes.pipeline(Some(&expanded), &moved);
		assert!(std::mem::take(&mut sizes.dirty));
		assert!(sizes.upload(VERTEX, 4, smallvec![64, 128]).is_some());
	}

	#[test]
	fn a_pipeline_switch_reuses_identical_slot_and_bytes() {
		let mut sizes = Sizes::EMPTY;
		let first = sized(3, &[(0, 0)]);
		let same = sized(3, &[(0, 0)]);
		let another_array = sized(3, &[(0, 1)]);

		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_some());
		sizes.pipeline(Some(&first), &same);
		assert!(!sizes.dirty);
		sizes.pipeline(Some(&same), &another_array);
		assert!(sizes.dirty);
		assert!(sizes.upload(VERTEX, 3, smallvec![64]).is_none());
	}

	#[test]
	fn rebinding_the_same_group_with_a_dynamic_offset_preserves_sizes() {
		let mut sizes = Sizes::EMPTY;
		let bindings = Bindings::new(&[]);
		let same = bindings.clone();
		let used = SizedArrays::groups(&sized(3, &[(0, 1)]));

		sizes.bind(0, &bindings, used);
		assert!(std::mem::take(&mut sizes.dirty));
		sizes.bind(0, &same, used);
		assert!(!sizes.dirty);

		sizes.pipeline(None, &sized(3, &[(0, 1)]));
		sizes.bind(0, &same, used);
		assert!(sizes.dirty);
	}

	#[test]
	fn a_texture_only_group_does_not_dirty_sizes() {
		let mut sizes = Sizes::EMPTY;
		let bindings = Bindings::new(&[]);
		let pipeline = sized(3, &[(0, 0)]);
		let used = SizedArrays::groups(&pipeline);

		sizes.bind(1, &bindings, used);
		assert!(!sizes.dirty);
		sizes.pipeline(None, &pipeline);
		sizes.bind(1, &Bindings::new(&[]), used);
		assert!(sizes.dirty);
	}

	#[test]
	fn a_resolve_stores_what_the_pass_keeps() {
		assert_eq!(store_action(Store::Store, false), MTLStoreAction::Store);
		assert_eq!(store_action(Store::Discard, false), MTLStoreAction::DontCare);
		assert_eq!(store_action(Store::Store, true), MTLStoreAction::StoreAndMultisampleResolve);
		assert_eq!(store_action(Store::Discard, true), MTLStoreAction::MultisampleResolve);
	}
}
